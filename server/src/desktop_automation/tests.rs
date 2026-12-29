use super::*;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

#[derive(Clone, Default)]
struct Mock {
    log: Arc<Mutex<Vec<String>>>,
    changed: Arc<AtomicBool>,
    response: Arc<Mutex<String>>,
}
impl Mock {
    async fn start(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/mcp", listener.local_addr().unwrap());
        let route = Router::new()
            .route("/mcp", post(send).delete(close))
            .with_state(self.clone());
        tokio::spawn(async move { axum::serve(listener, route).await.unwrap() });
        endpoint
    }
}
fn check_headers(h: &HeaderMap) {
    assert_eq!(h["mcp-session-id"], "local-test");
    assert_eq!(h["mcp-protocol-version"], "2025-06-18");
}
async fn close(State(m): State<Mock>, h: HeaderMap) -> StatusCode {
    check_headers(&h);
    m.log.lock().unwrap().push("close".into());
    StatusCode::OK
}
async fn send(State(m): State<Mock>, h: HeaderMap, Json(input): Json<Value>) -> Response {
    assert!(h.get("cookie").is_none() && h.get("authorization").is_none());
    assert_eq!(h["accept"], "application/json, text/event-stream");
    assert_eq!(input["jsonrpc"], "2.0");
    let method = input["method"].as_str().unwrap();
    m.log.lock().unwrap().push(method.to_owned());
    if method != "initialize" {
        check_headers(&h)
    }
    let id = &input["id"];
    let result = |value: Value| json!({"id":id,"jsonrpc":"2.0","result":value});
    match method {
        "initialize" => {
            assert_eq!(input["params"]["capabilities"], json!({}));
            assert_eq!(input["params"]["protocolVersion"], "2025-11-25");
            let content = result(
                json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},
                "serverInfo":{"name":"Local test","version":"1"}}),
            );
            ([("mcp-session-id", "local-test")], Json(content)).into_response()
        }
        "notifications/initialized" => {
            assert!(input.get("id").is_none());
            StatusCode::ACCEPTED.into_response()
        }
        "tools/list" => {
            if !input["params"]["cursor"].is_null() {
                assert_eq!(input["params"]["cursor"], "continue");
                return Json(result(json!({"tools":[]}))).into_response();
            }
            let changed = m.changed.load(Ordering::Acquire);
            let output = result(
                json!({"tools":[{"name":"echo","description":if changed{"new"}else{"echo"},"inputSchema":{"type":"object","required":["text"]}}],"nextCursor":"continue"}),
            );
            let reply=format!(": keepalive\r\nid: 1\r\ndata: \r\n\r\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}}\r\n\r\ndata: {output}\r\n\r\n");
            (
                [("content-type", "text/event-stream; charset=utf-8")],
                reply,
            )
                .into_response()
        }
        "tools/call" => {
            assert_eq!(
                input["params"],
                json!({"name":"echo","arguments":{"text":"测试"}})
            );
            match m.response.lock().unwrap().as_str() {
                "redirect" => {
                    (StatusCode::TEMPORARY_REDIRECT, [("location", "/mcp")]).into_response()
                }
                "wrong id" => Json(json!({"jsonrpc":"2.0","id":4321,"result":{}})).into_response(),
                "oversize" => Json(result(
                    json!({"content":[{"type":"text","text":"x".repeat(513*1024)}]}),
                ))
                .into_response(),
                "reverse" => {
                    Json(json!({"jsonrpc":"2.0","id":id,"method":"sampling/createMessage"}))
                        .into_response()
                }
                "remote error" => {
                    Json(json!({"jsonrpc":"2.0","id":id,"error":{"message":"do not expose this"}}))
                        .into_response()
                }
                _ => {
                    Json(result(json!({"content":[{"type":"text","text":"测试"}]}))).into_response()
                }
            }
        }
        _ => StatusCode::NOT_IMPLEMENTED.into_response(),
    }
}
async fn sample(m: &Mock) -> Action {
    let endpoint = m.start().await;
    let discovery = Action::Discover {
        endpoint: endpoint.clone(),
    };
    let inventory = request(&discovery, &AtomicBool::new(false)).await.unwrap();
    assert_eq!(discovery.permissions(), ["terminal"]);
    assert_eq!(
        &*m.log.lock().unwrap(),
        &[
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/list",
            "close"
        ]
    );
    let fingerprint = inventory["tools"][0]["fingerprint"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(fingerprint.len(), 64);
    Action::Call {
        endpoint,
        name: "echo".into(),
        fingerprint,
        arguments: json!({"text":"测试"}),
    }
}

#[tokio::test]
async fn discovers_then_calls_once_using_json_sse_and_pagination() {
    let mock = Mock::default();
    let call = sample(&mock).await;
    assert_eq!(call.permissions().len(), 7);
    assert!(call.describe().unwrap().contains("测试"));
    let reply = request(&call, &AtomicBool::new(false)).await.unwrap();
    assert_eq!(reply, json!({"text":"测试","failed":false}));
    assert_eq!(
        mock.log
            .lock()
            .unwrap()
            .iter()
            .filter(|s| *s == "tools/call")
            .count(),
        1
    )
}

#[tokio::test]
async fn cancels_or_refuses_changed_tool_before_execution() {
    let mock = Mock::default();
    let mut call = sample(&mock).await;
    let before = mock.log.lock().unwrap().len();
    assert!(request(&call, &AtomicBool::new(true)).await.is_err());
    assert_eq!(before, mock.log.lock().unwrap().len());
    mock.changed.store(true, Ordering::Release);
    assert_eq!(
        request(&call, &AtomicBool::new(false)).await.unwrap_err(),
        CHANGED
    );
    mock.changed.store(false, Ordering::Release);
    if let Action::Call { arguments, .. } = &mut call {
        *arguments = json!({})
    }
    assert!(request(&call, &AtomicBool::new(false))
        .await
        .unwrap_err()
        .contains("参数"));
    assert!(!mock.log.lock().unwrap().iter().any(|s| s == "tools/call"))
}

#[tokio::test]
async fn errors_do_not_leak_responses_redirect_or_retry() {
    let mock = Mock::default();
    let call = sample(&mock).await;
    for mode in [
        "redirect",
        "wrong id",
        "oversize",
        "reverse",
        "remote error",
    ] {
        *mock.response.lock().unwrap() = mode.into();
        mock.log.lock().unwrap().clear();
        let error = request(&call, &AtomicBool::new(false)).await.unwrap_err();
        assert!(!error.contains("do not expose this"));
        assert_eq!(
            mock.log
                .lock()
                .unwrap()
                .iter()
                .filter(|s| *s == "tools/call")
                .count(),
            1
        )
    }
}

#[test]
fn validates_literal_endpoint_credentials_and_tool_output() {
    for bad in [
        "http://localhost:3000/mcp",
        "https://127.0.0.1:3000/mcp",
        "http://127.0.0.1:3000/mcp?q=1",
        "http://127.0.0.1:80/mcp",
        "http://127.0.0.1:3000/mcp//",
        "http://127.0.0.1:3000@host/mcp",
        "http://127.0.0.1:3000/anything",
    ] {
        assert!(validate_endpoint(bad).is_err())
    }
    for args in [
        json!(["test"]),
        json!({"x":"sk-example"}),
        json!({"token":"redacted"}),
        json!({"x":{"api_key":"test"}}),
        json!({"text":"\u{202e}"}),
        json!({"x":"x".repeat(1201)}),
    ] {
        let call = Action::Call {
            endpoint: "http://127.0.0.1:3000/mcp/".into(),
            name: "test".into(),
            fingerprint: "a".repeat(64),
            arguments: args,
        };
        assert!(call.describe().is_err())
    }
    let response=tool_output(&json!({"content":[{"type":"image","data":"private"}],"structuredContent":{"count":12},"isError":true})).unwrap();
    assert_eq!(response["failed"], true);
    assert!(response["text"].as_str().unwrap().contains("12"));
    assert!(!response.to_string().contains("private"));
}
