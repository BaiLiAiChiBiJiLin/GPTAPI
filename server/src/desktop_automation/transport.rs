use super::{Outcome, INVALID};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde_json::{json, Value};
use std::time::Duration;
const TRANSPORT: &str = "本机 MCP 服务没有返回可确认的结果。请检查服务状态，避免重复调用。";
const VERSION: &str = "2025-11-25";
const SESSION: &str = "MCP-Session-Id";
const MAX_BODY: usize = 512 * 1024;

pub(super) struct Connection {
    client: Client,
    endpoint: String,
    version: Option<String>,
    session: Option<String>,
    pub(super) server: Value,
    next: u32,
}
impl Connection {
    pub(super) fn new(endpoint: &str) -> Result<Self, String> {
        let client = Client::builder()
            .http1_only()
            .no_proxy()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(24))
            .build()
            .map_err(|_| TRANSPORT)?;
        Ok(Self {
            client,
            endpoint: endpoint.to_owned(),
            version: None,
            session: None,
            server: Value::Null,
            next: 0,
        })
    }
    fn headers(&self, mut request: RequestBuilder) -> RequestBuilder {
        if let Some(s) = &self.session {
            request = request.header(SESSION, s)
        }
        if let Some(v) = &self.version {
            request = request.header("MCP-Protocol-Version", v)
        }
        request.header("Accept", "application/json, text/event-stream")
    }
    async fn send(&self, body: Value) -> Result<Response, String> {
        self.headers(self.client.post(&self.endpoint))
            .json(&body)
            .send()
            .await
            .map_err(|_| TRANSPORT.into())
    }
    pub(super) async fn initialize(&mut self) -> Result<(), String> {
        let init = self
            .rpc(
                "initialize",
                json!({
                    "protocolVersion": VERSION, "capabilities":{},
                    "clientInfo":{"name":"GPT-API","version":env!("CARGO_PKG_VERSION")}
                }),
            )
            .await?;
        let version = init["protocolVersion"].as_str().ok_or(INVALID)?;
        if !matches!(version, VERSION | "2025-06-18" | "2025-03-26")
            || !init["capabilities"]["tools"].is_object()
            || !init["serverInfo"]["name"].is_string()
            || !init["serverInfo"]["version"].is_string()
        {
            return Err("此 MCP 服务未提供受支持的协议或工具能力。".into());
        }
        self.server = init["serverInfo"].clone();
        self.version = Some(version.into());
        let res = self
            .send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await?;
        if res.status() != StatusCode::ACCEPTED {
            return Err(INVALID.into());
        }
        Ok(())
    }
    pub(super) async fn close(&self) {
        if self.session.is_some() && self.version.is_some() {
            let request = self
                .headers(self.client.delete(&self.endpoint))
                .timeout(Duration::from_secs(1));
            let _ = request.send().await;
        }
    }
    pub(super) async fn rpc(&mut self, method: &str, params: Value) -> Outcome {
        self.next += 1;
        let mut res = self
            .send(json!({"jsonrpc":"2.0","id":self.next,"method":method,"params":params}))
            .await?;
        if res.status() != StatusCode::OK {
            return Err(TRANSPORT.into());
        }
        if let Some(s) = res.headers().get(SESSION) {
            let id = s.to_str().map_err(|_| INVALID)?;
            if id.is_empty() || id.len() > 1024 || !id.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(INVALID.into());
            }
            if method == "initialize" {
                self.session = Some(id.to_string())
            } else if self.session.as_deref() != Some(id) {
                return Err(INVALID.into());
            }
        }
        let kind = res
            .headers()
            .get("content-type")
            .and_then(|x| x.to_str().ok())
            .and_then(|v| v.split(';').next())
            .ok_or(INVALID)?
            .trim()
            .to_ascii_lowercase();
        if !matches!(kind.as_str(), "application/json" | "text/event-stream") {
            return Err(INVALID.into());
        }
        let mut reader = Events::default();
        let mut total = 0;
        while let Some(chunk) = res.chunk().await.map_err(|_| TRANSPORT)? {
            total += chunk.len();
            if total > MAX_BODY {
                return Err("MCP 返回超过 512 KiB，已停止接收。".into());
            }
            if kind == "text/event-stream" {
                if let Some(value) = reader.push(&chunk, self.next)? {
                    return Ok(value);
                }
            } else {
                reader.data.extend_from_slice(&chunk);
            }
        }
        if kind == "text/event-stream" {
            return Err(TRANSPORT.into());
        }
        decode(&reader.data, self.next)?.ok_or_else(|| INVALID.into())
    }
}

// Server requests, including sampling and elicitation, are never executed.
fn decode(bytes: &[u8], id: u32) -> Result<Option<Value>, String> {
    let mut obj: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if obj["jsonrpc"] != "2.0" {
        return Err(INVALID.into());
    }
    if obj.get("method").is_some() {
        if obj.get("id").is_none()
            && obj["method"]
                .as_str()
                .is_some_and(|s| s.starts_with("notifications/"))
        {
            return Ok(None);
        }
        return Err(INVALID.into());
    }
    if obj["id"] != id {
        return Err(INVALID.into());
    }
    if obj.get("error").is_some() {
        return Err("MCP 服务报告了错误，请检查工具或参数。".into());
    }
    if !obj["result"].is_object() {
        return Err(INVALID.into());
    }
    Ok(Some(obj["result"].take()))
}

#[derive(Default)]
struct Events {
    line: Vec<u8>,
    data: Vec<u8>,
    cr: bool,
}
impl Events {
    // Parse incrementally. Do not wait for an SSE endpoint to hang up.
    fn push(&mut self, chunk: &[u8], id: u32) -> Result<Option<Value>, String> {
        for byte in chunk.iter().copied() {
            let previous = self.cr;
            self.cr = byte == b'\r';
            if previous && byte == b'\n' {
                continue;
            }
            if !self.cr && byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            if self.line.is_empty() {
                if !self.data.is_empty() {
                    let response = decode(&self.data, id)?;
                    self.data.clear();
                    if response.is_some() {
                        return Ok(response);
                    }
                }
            } else if let Some(bytes) = self.line.strip_prefix(b"data:") {
                if !self.data.is_empty() {
                    self.data.push(b'\n')
                }
                self.data
                    .extend_from_slice(bytes.strip_prefix(b" ").unwrap_or(bytes));
            }
            self.line.clear();
        }
        Ok(None)
    }
}
