//! User-approved, loopback-only MCP client for the Windows team workspace.
//! A fresh connection, grant and confirmation are required for each invocation.
#[cfg(test)]
mod tests;
mod transport;

use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use transport::Connection;

type Outcome = Result<Value, String>;
const INVALID: &str = "MCP 数据格式不受支持，请检查本机服务和参数。";
const CHANGED: &str = "工具或服务信息已经改变。请重新读取清单，核对后再调用。";
const MAX_TOOLSET: usize = 100;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Discover {
        endpoint: String,
    },
    Call {
        endpoint: String,
        name: String,
        fingerprint: String,
        arguments: Value,
    },
}

fn validate_endpoint(endpoint: &str) -> Result<(), String> {
    const BAD: &str = "仅支持 http://127.0.0.1:端口/mcp，端口范围 1024 到 65535。";
    let port = endpoint
        .trim_end_matches('/')
        .strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.strip_suffix("/mcp"))
        .and_then(|p| p.parse::<u16>().ok())
        .ok_or(BAD)?;
    let url = format!("http://127.0.0.1:{port}/mcp");
    if port < 1024 || endpoint != url && endpoint != format!("{url}/") {
        return Err(BAD.into());
    }
    Ok(())
}

fn tool_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn hidden(c: char) -> bool {
    matches!(c, '\0'|'\u{061C}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
}

// Do not let a user accidentally forward a chat credential or credentials
// pasted as arguments to an unrelated local service.
fn sensitive(v: &Value, depth: usize) -> bool {
    if depth > 12 {
        return true;
    }
    match v {
        Value::Object(o) => o.iter().any(|(k, x)| {
            let name = k.to_ascii_lowercase().replace(['_', '-'], "");
            matches!(
                name.as_str(),
                "authorization"
                    | "cookie"
                    | "token"
                    | "accesstoken"
                    | "refreshtoken"
                    | "password"
                    | "apikey"
                    | "secret"
                    | "privatekey"
                    | "proto"
                    | "constructor"
                    | "prototype"
            ) || sensitive(x, depth + 1)
        }),
        Value::Array(a) => a.iter().any(|x| sensitive(x, depth + 1)),
        Value::String(s) => {
            let lower = s.to_ascii_lowercase();
            lower
                .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
                .any(|part| part.starts_with("sk-"))
                || s.to_ascii_lowercase().contains("bearer ")
                || s.contains("PRIVATE KEY-----")
        }
        _ => false,
    }
}

impl Action {
    pub(crate) fn permissions(&self) -> Vec<&'static str> {
        match self {
            Self::Discover { .. } => vec!["terminal"],
            // External tools are not confined to one capability by their labels.
            Self::Call { .. } => vec![
                "browser",
                "desktop",
                "screenshot",
                "files",
                "terminal",
                "install",
                "delete",
            ],
        }
    }
    fn endpoint(&self) -> &str {
        match self {
            Self::Discover { endpoint } | Self::Call { endpoint, .. } => endpoint,
        }
    }
    pub(crate) fn describe(&self) -> Result<String, String> {
        validate_endpoint(self.endpoint())?;
        match self {
            Self::Discover { endpoint } => Ok(format!(
                "读取本机 MCP 服务的工具列表\n{endpoint}\n仅连接已核实来源的服务。本次不调用工具。"
            )),
            Self::Call {
                endpoint,
                name,
                fingerprint,
                arguments,
            } => {
                let args = arguments.to_string();
                if !tool_name(name)
                    || fingerprint.len() != 64
                    || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
                    || !arguments.is_object()
                    || args.len() > 1200
                    || args.chars().any(hidden)
                    || sensitive(arguments, 0)
                {
                    return Err("MCP 参数无效、过长或含敏感字段，请移除密钥和凭据后重试。".into());
                }
                Ok(format!("调用本机 MCP 工具「{name}」\n{endpoint}\n\n参数\n{args}\n\n第三方工具在独立服务中运行，可能修改文件、联网或产生费用。仅允许你信任的服务。"))
            }
        }
    }
}

async fn discover(c: &mut Connection) -> Result<Vec<Value>, String> {
    let mut cursor = Value::Null;
    let mut tools = Vec::new();
    for _ in 0..8 {
        let params = if cursor.is_null() {
            json!({})
        } else {
            json!({"cursor":cursor})
        };
        let page = c.rpc("tools/list", params).await?;
        let items = page["tools"].as_array().ok_or(INVALID)?;
        if tools.len() + items.len() > MAX_TOOLSET {
            return Err("工具超过 100 个，请在 MCP 服务端缩小列表。".into());
        }
        for item in items {
            let name = item["name"].as_str().ok_or(INVALID)?;
            let schema = &item["inputSchema"];
            if !tool_name(name)
                || schema["type"] != "object"
                || schema.to_string().len() > 16_384
                || tools.iter().any(|t: &Value| t["name"] == name)
            {
                return Err(INVALID.into());
            }
            let declared = serde_json::to_vec(&(&c.server, item)).map_err(|_| INVALID)?;
            let fingerprint = hex::encode(Sha256::digest(declared));
            let desc: String = item["description"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .filter(|c| !hidden(*c) && !c.is_control())
                .take(400)
                .collect();
            tools.push(
                json!({"name":name,"description":desc,"schema":schema,"fingerprint":fingerprint}),
            );
        }
        if page["nextCursor"].is_null() {
            return Ok(tools);
        }
        let next = page["nextCursor"].as_str().ok_or(INVALID)?;
        if next.is_empty() || next.len() > 1024 || cursor == next {
            return Err(INVALID.into());
        }
        cursor = Value::String(next.into());
    }
    Err("MCP 工具清单超过八页，请缩小列表。".into())
}

fn tool_output(result: &Value) -> Outcome {
    let mut parts: Vec<String> = Vec::new();
    if let Some(blocks) = result["content"].as_array() {
        for item in blocks {
            if item["type"] == "text" {
                parts.push(item["text"].as_str().ok_or(INVALID)?.to_owned())
            } else {
                parts.push("【已跳过非文本内容】".into())
            }
        }
    } else if result["structuredContent"].is_null() {
        return Err(INVALID.into());
    }
    if let Some(o) = result["structuredContent"].as_object() {
        parts.push(serde_json::to_string_pretty(o).map_err(|_| INVALID)?)
    }
    let raw = parts.join("\n");
    let mut chars = raw.chars().filter(|c| !hidden(*c));
    let mut text = chars.by_ref().take(16_384).collect::<String>();
    if chars.next().is_some() {
        text.push_str("\n【内容已截断】")
    }
    Ok(json!({"text":text,"failed":result["isError"].as_bool().unwrap_or(false)}))
}

async fn execute(c: &mut Connection, a: &Action) -> Outcome {
    c.initialize().await?;
    let tools = discover(c).await?;
    match a {
        Action::Discover { .. } => {
            if serde_json::to_vec(&tools).map_err(|_| INVALID)?.len() > 140 * 1024 {
                return Err("工具清单过大，请在 MCP 服务端缩小列表。".into());
            }
            Ok(json!({"tools":tools}))
        }
        Action::Call {
            name,
            fingerprint,
            arguments,
            ..
        } => {
            let tool = tools
                .iter()
                .find(|t| t["name"] == *name && t["fingerprint"] == *fingerprint)
                .ok_or(CHANGED)?;
            let schema = &tool["schema"];
            if schema["required"].as_array().is_some_and(|required| {
                required
                    .iter()
                    .any(|item| item.as_str().is_none_or(|k| arguments.get(k).is_none()))
            }) {
                return Err("缺少工具要求的参数。".into());
            }
            let result = c
                .rpc("tools/call", json!({"name":name,"arguments":arguments}))
                .await?;
            tool_output(&result)
        }
    }
}

async fn request(a: &Action, cancelled: &AtomicBool) -> Outcome {
    a.describe()?;
    if cancelled.load(Ordering::Acquire) {
        return Err("操作已停止。".into());
    }
    let mut connection = Connection::new(a.endpoint())?;
    let result = tokio::select! {
        value=tokio::time::timeout(Duration::from_secs(40),execute(&mut connection,a))=>
            value.unwrap_or_else(|_|Err("MCP 超时，结果未确认。请先核对工具状态。".into())),
        ()=async {while !cancelled.load(Ordering::Acquire) {tokio::time::sleep(Duration::from_millis(60)).await}}=>
            Err("已停止等待，服务可能已执行本次操作。".into()),
    };
    connection.close().await;
    result
}

pub(crate) fn perform(action: &Action, cancelled: &AtomicBool) -> Outcome {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "无法启动 MCP 客户端。")?
        .block_on(request(action, cancelled))
}
