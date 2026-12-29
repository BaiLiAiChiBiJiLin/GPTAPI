use super::{catalog::valid_id, input::valid_image, send, Entry, Events};
use crate::{error, ApiResult, Meter};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::collections::HashSet;

const DISCONNECT: (&str, &str) = ("interrupted", "上游流意外中断，已保留收到的内容");
const INVALID: (&str, &str) = ("failed", "无法解析上游事件");
const MAX_FRAME: usize = 4 * 1024 * 1024;
const MAX_IMAGE: usize = 32 * 1024 * 1024;

type Outcome<T> = Result<T, (&'static str, &'static str)>;

// Parse complete SSE records as bytes. UTF-8, CRLF, comments, JSON and even
// field names may straddle an arbitrary number of HTTP chunks.
#[derive(Default)]
struct Decoder {
    line: Vec<u8>,
    data: Vec<u8>,
    after_cr: bool,
}

impl Decoder {
    fn push(&mut self, byte: u8) -> Outcome<Option<Value>> {
        let after_cr = std::mem::replace(&mut self.after_cr, byte == b'\r');
        if byte == b'\n' && after_cr {
            return Ok(None);
        }
        if !matches!(byte, b'\n' | b'\r') {
            if self.line.len() + self.data.len() >= MAX_FRAME {
                return Err(INVALID);
            }
            self.line.push(byte);
            return Ok(None);
        }
        if self.line.is_empty() {
            if self.data.is_empty() {
                return Ok(None);
            }
            let data = std::mem::take(&mut self.data);
            if data == b"[DONE]" {
                return Err(DISCONNECT);
            }
            return serde_json::from_slice(&data).map(Some).map_err(|_| INVALID);
        }
        if let Some(part) = self.line.strip_prefix(b"data:") {
            if !self.data.is_empty() {
                self.data.push(b'\n');
            }
            self.data
                .extend_from_slice(part.strip_prefix(b" ").unwrap_or(part));
        }
        self.line.clear();
        Ok(None)
    }
}

fn remember_model(meter: &mut Meter, response: &Value, entry: &Entry) {
    // Never persist arbitrary provider text in the model column. An empty
    // marker fails the price check and leaves the requested model on record.
    if let Some(model) = response.get("model") {
        let id = model.as_str().filter(|s| entry.matches_model(s));
        meter.actual_model = Some(id.unwrap_or_default().into());
    }
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn add_call(id: &Value, calls: &mut HashSet<String>, meter: &mut Meter) -> bool {
    let Some(id) = id.as_str().filter(|s| valid_id(s)) else {
        return false;
    };
    if calls.len() >= super::input::MAX_SEARCH_CALLS as usize && !calls.contains(id) {
        return false;
    }
    calls.insert(id.to_owned());
    meter.searches = calls.len() as i64;
    true
}

fn final_text(response: &Value) -> (String, Vec<Value>) {
    let mut text = String::new();
    let mut offset = 0;
    let mut sources = vec![];
    for item in list(&response["output"]).filter(|v| v["type"] == "message") {
        for part in list(&item["content"]) {
            let visible = match part["type"].as_str() {
                Some("output_text") => part["text"].as_str(),
                Some("refusal") => part["refusal"].as_str(),
                _ => None,
            };
            let Some(body) = visible else {
                continue;
            };
            let length = body.chars().count() as u64;
            for a in list(&part["annotations"]).filter(|a| a["type"] == "url_citation") {
                let Some(raw) = a["url"].as_str().filter(|s| s.len() <= 4096) else {
                    continue;
                };
                let Ok(url) = url::Url::parse(raw) else {
                    continue;
                };
                if !matches!(url.scheme(), "https" | "http")
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    continue;
                }
                let title = a["title"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| url.host_str().unwrap_or(raw));
                let index = |field: &str| {
                    a[field]
                        .as_u64()
                        .filter(|p| *p <= length)
                        .map(|p| p + offset)
                };
                sources.push(json!({
                    "url":url.as_str(), "title":title,
                    "start":index("start_index"), "end":index("end_index")
                }));
            }
            text.push_str(body);
            offset += length;
        }
    }
    (text, sources)
}

pub(super) async fn chat(
    mut upstream: reqwest::Response,
    entry: &Entry,
    events: &Events,
    meter: &mut Meter,
    search_micros: u32,
) -> Outcome<Value> {
    let mut decoder = Decoder::default();
    let mut calls = HashSet::new();
    let mut known_calls = true;
    let mut sent_text = false;
    while let Some(chunk) = upstream.chunk().await.map_err(|_| DISCONNECT)? {
        for byte in chunk {
            let Some(event) = decoder.push(byte)? else {
                continue;
            };
            let response = &event["response"];
            match event["type"].as_str() {
                Some("response.created") => remember_model(meter, response, entry),
                Some("response.output_text.delta" | "response.refusal.delta") => {
                    let text = event["delta"].as_str().ok_or(INVALID)?;
                    if !send(events, json!({"type":"delta","text":text})).await {
                        return Err(DISCONNECT);
                    }
                    sent_text |= !text.is_empty();
                }
                Some("response.web_search_call.completed") => {
                    known_calls &= add_call(&event["item_id"], &mut calls, meter);
                }
                Some("response.output_item.done") if event["item"]["type"] == "web_search_call" => {
                    known_calls &= event["item"]["status"] == "completed"
                        && add_call(&event["item"]["id"], &mut calls, meter);
                }
                Some(kind @ ("response.completed" | "response.incomplete" | "response.failed")) => {
                    remember_model(meter, response, entry);
                    for item in
                        list(&response["output"]).filter(|item| item["type"] == "web_search_call")
                    {
                        known_calls &= item["status"] == "completed"
                            && add_call(&item["id"], &mut calls, meter);
                    }
                    entry.settle(&response["usage"], meter, search_micros);
                    if !known_calls
                        || response
                            .get("service_tier")
                            .is_some_and(|tier| tier != "default")
                    {
                        // An unidentified tool call or a different actual
                        // processing tier cannot be priced from this catalog.
                        meter.cost_micros = None;
                    }
                    if kind == "response.incomplete" {
                        if response["incomplete_details"]["reason"] == "max_output_tokens" {
                            return Err(("interrupted", "推理和回答已达到输出上限，已用 Token 可能计费。请降低推理强度或缩短问题"));
                        }
                        return Err(("interrupted", "回答未完成，可能已达输出上限或触发内容限制"));
                    }
                    if kind == "response.failed" {
                        return Err(("failed", "OpenAI 未能完成回答，请检查模型和项目权限"));
                    }
                    let (text, sources) = final_text(response);
                    if !sent_text {
                        if text.is_empty() {
                            return Err(("failed", "上游没有返回文字内容"));
                        }
                        if !send(events, json!({"type":"delta","text":text})).await {
                            return Err(DISCONNECT);
                        }
                    }
                    let model = meter
                        .actual_model
                        .as_ref()
                        .filter(|id| !id.is_empty())
                        .unwrap_or(&entry.model.id);
                    return Ok(
                        json!({"type":"done","model":model,"sources":sources,"searches":meter.searches}),
                    );
                }
                Some("error") => return Err(("failed", "OpenAI 流返回错误，请检查模型和项目权限")),
                _ => {}
            }
        }
    }
    Err(DISCONNECT)
}

pub(super) async fn image(
    mut upstream: reqwest::Response,
    entry: &Entry,
    meter: &mut Meter,
) -> ApiResult<Value> {
    let mut bytes = vec![];
    while let Some(chunk) = upstream
        .chunk()
        .await
        .map_err(|_| error(504, "接收图片时连接中断"))?
    {
        if bytes.len() + chunk.len() > MAX_IMAGE {
            return Err(error(502, "上游图片过大"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let bad = || error(502, "OpenAI 没有返回有效的 PNG 图片");
    let response: Value = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    remember_model(meter, &response, entry);
    entry.settle(&response["usage"], meter, 0);
    let data = response["data"][0]["b64_json"].as_str().ok_or_else(bad)?;
    if !valid_image("image/png", &STANDARD.decode(data).map_err(|_| bad())?) {
        return Err(bad());
    }
    meter.images = 1;
    let model = meter
        .actual_model
        .as_ref()
        .filter(|id| !id.is_empty())
        .unwrap_or(&entry.model.id);
    Ok(json!({"model":model,"data":data,"mime":"image/png"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytewise_data_fields_endings_and_incomplete_terminal() {
        let mut decoder = Decoder::default();
        let input = ": heart beat\r\nevent: response.created\r\ndata: {\"type\":\r\ndata: \"中文\"}\r\n\r\ndata: 1\r\rdata: 2\n\n";
        let records: Vec<Value> = input
            .bytes()
            .filter_map(|b| decoder.push(b).unwrap())
            .collect();
        assert_eq!(records, vec![json!({"type":"中文"}), json!(1), json!(2)]);
        let err = b"data: [DONE]\n\n"
            .iter()
            .try_for_each(|b| decoder.push(*b).map(|_| ()));
        assert_eq!(err, Err(DISCONNECT));
    }

    #[test]
    fn annotations_from_later_parts_use_character_positions() {
        let response = json!({"output":[{"type":"message","content":[
            {"type":"output_text","text":"开头🌊"},
            {"type":"output_text","text":"第二段","annotations":[
                {"type":"url_citation","title":"文档","url":"https://example.org/","start_index":1,"end_index":3},
                {"type":"url_citation","title":"非法","url":"file:///tmp/a"},
                {"type":"url_citation","title":"非法","url":"https://user@example.org/"}
            ]}
        ]}]});
        let (text, sources) = final_text(&response);
        assert_eq!(text, "开头🌊第二段");
        assert_eq!(
            sources,
            vec![json!({"title":"文档","url":"https://example.org/","start":4,"end":6})]
        );
    }
}
