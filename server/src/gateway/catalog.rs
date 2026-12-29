use crate::{Meter, Model};
use anyhow::ensure;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    pub version: String,
    #[serde(default)]
    pub search_micros: u32,
    pub models: Vec<Entry>,
}

#[derive(Clone, Deserialize)]
pub(super) struct Entry {
    #[serde(flatten)]
    pub model: Model,
    #[serde(default)]
    rates: Rates,
}

// Integer milli-USD per million tokens. Conversion happens once at settlement.
// A missing rate is never interpreted as a free service. Platform accounts
// can still receive the result if this local catalog cannot price its usage.
#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rates {
    input: Option<u32>,
    cached: Option<u32>,
    output: Option<u32>,
    write: Option<u32>,
    image_input: Option<u32>,
    #[serde(default)]
    long: bool,
}

pub(super) fn valid_id(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(&c))
}

impl Catalog {
    pub fn load(json: &str) -> anyhow::Result<Self> {
        let catalog: Self = serde_json::from_str(json)?;
        ensure!(
            valid_id(&catalog.version) && !catalog.models.is_empty(),
            "请检查模型目录或价格版本"
        );
        let mut ids = HashSet::new();
        for entry in &catalog.models {
            let m = &entry.model;
            ensure!(
                valid_id(&m.id)
                    && ids.insert(&m.id)
                    && !m.label.trim().is_empty()
                    && matches!(m.kind.as_str(), "chat" | "image"),
                "模型标识重复或配置无效"
            );
            // Each list must be a strictly increasing subset. An old custom
            // catalog without this field continues to omit reasoning options.
            let mut levels = ["none", "low", "medium", "high", "xhigh", "max"].into_iter();
            ensure!(
                (m.kind == "chat" || m.reasoning_efforts.is_empty())
                    && m.reasoning_efforts
                        .iter()
                        .all(|e| levels.any(|level| level == e)),
                "推理强度仅适用于对话模型，须按从低到高排列且不重复"
            );
        }
        Ok(catalog)
    }
}

fn count(v: &Value) -> Option<i64> {
    v.as_i64().filter(|n| (0..=i32::MAX as i64).contains(n))
}

impl Entry {
    pub fn matches_model(&self, model: &str) -> bool {
        model == self.model.id
            || model
                .strip_prefix(&self.model.id)
                .and_then(|s| s.strip_prefix('-'))
                .is_some_and(|s| {
                    s.len() == 10 && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
                })
    }

    // Local budget estimates, not provider guarantees. Only inspect the
    // server-built payload. Never accept token counts or prices from callers.
    pub fn hold_micros(
        &self,
        body: &Value,
        serialized_bytes: usize,
        search_micros: u32,
    ) -> Option<i64> {
        match self.model.kind.as_str() {
            "image" => {
                if body["n"] != 1 || !body["prompt"].is_string() {
                    return None;
                }
                let square = match body["quality"].as_str()? {
                    "low" => 1_024,
                    "medium" => 4_096,
                    "high" => 8_192,
                    _ => return None,
                };
                let output = match body["size"].as_str()? {
                    "1024x1024" => square,
                    "1536x1024" | "1024x1536" => square * 3 / 2,
                    _ => return None,
                };
                self.quote_tokens(serialized_bytes as i128 + 1_024, output)
            }
            "chat" if body.get("tools").is_some() => {
                let tools = body["tools"].as_array()?;
                let calls = body["max_tool_calls"].as_u64()?;
                if !self.model.search
                    || tools.len() != 1
                    || tools[0]["type"] != "web_search"
                    || !(1..=u64::from(super::input::MAX_SEARCH_CALLS)).contains(&calls)
                    || search_micros == 0
                {
                    return None;
                }
                // Reserve both the fixed search fee and space for retrieved
                // text. Actual search content is already part of usage.
                let tokens = self.chat_hold(body, serialized_bytes, i128::from(calls) * 32_768)?;
                tokens.checked_add(i64::try_from(calls).ok()? * i64::from(search_micros))
            }
            "chat" => self.text_hold_micros(body, serialized_bytes),
            _ => None,
        }
    }

    pub fn text_hold_micros(&self, body: &Value, serialized_bytes: usize) -> Option<i64> {
        if self.model.kind != "chat" || body.get("tools").is_some() {
            return None;
        }
        self.chat_hold(body, serialized_bytes, 0)
    }

    fn chat_hold(&self, body: &Value, mut text_bytes: usize, mut extra: i128) -> Option<i64> {
        let messages = body["input"].as_array()?;
        for message in messages {
            let Some(parts) = message["content"].as_array() else {
                continue;
            };
            for part in parts {
                let (field, image) = match part["type"].as_str()? {
                    "input_text" => continue,
                    "input_image" if self.model.vision => ("image_url", true),
                    "input_file" if self.model.files => ("file_data", false),
                    _ => return None,
                };
                // Binary data is never billed here as base64 text. PDF pages
                // can expand considerably, so add a floor and a size allowance.
                let encoded = part[field].as_str()?.split_once(";base64,")?.1.len();
                text_bytes = text_bytes.checked_sub(encoded)?;
                extra += if image {
                    16_384
                } else {
                    let decoded = encoded.div_ceil(4) * 3;
                    (65_536 + 128 * decoded.div_ceil(1024) as i128).min(1_048_576)
                };
            }
        }
        let input = text_bytes as i128 + 1_024 + 64 * messages.len() as i128 + extra;
        self.quote_tokens(input, i128::from(body["max_output_tokens"].as_u64()?))
    }

    fn quote_tokens(&self, input: i128, output: i128) -> Option<i64> {
        let rates = &self.rates;
        let base = rates.input?;
        let output_rate = rates.output?;
        if output <= 0 || base == 0 || output_rate == 0 {
            return None;
        }
        let rate = base
            .max(rates.cached.unwrap_or(0))
            .max(rates.write.unwrap_or(0));
        let long = rates.long && input > 272_000;
        let inputs = input * i128::from(rate) * if long { 4 } else { 2 };
        let outputs = output * i128::from(output_rate) * if long { 3 } else { 2 };
        // Half milli-USD/Mtoken units. Round the hold up, never down.
        i64::try_from((inputs + outputs + 1999) / 2000).ok()
    }

    pub fn settle(&self, usage: &Value, meter: &mut Meter, search_micros: u32) {
        meter.input_tokens = count(&usage["input_tokens"]);
        meter.output_tokens = count(&usage["output_tokens"]);
        let details = &usage["input_tokens_details"];
        meter.cached_tokens = count(&details["cached_tokens"]);
        meter.cost_micros = self.cost(meter, details, search_micros);
        // Responses counts reasoning inside output_tokens, even when the
        // output cap interrupts generation before a visible answer.
        if let Some(reasoning) = usage["output_tokens_details"].get("reasoning_tokens") {
            if !count(reasoning)
                .zip(meter.output_tokens)
                .is_some_and(|(r, total)| r <= total)
            {
                meter.cost_micros = None;
            }
        }
        if let Some(total) = usage.get("total_tokens") {
            if total.as_i64()
                != meter
                    .input_tokens
                    .zip(meter.output_tokens)
                    .map(|(i, o)| i + o)
            {
                meter.cost_micros = None;
            }
        }
    }

    fn cost(&self, meter: &Meter, details: &Value, search_micros: u32) -> Option<i64> {
        let r = &self.rates;
        let input = i128::from(meter.input_tokens?);
        let output = i128::from(meter.output_tokens?);
        if details.get("cached_tokens").is_some() && meter.cached_tokens.is_none() {
            return None;
        }
        let cached = i128::from(meter.cached_tokens.unwrap_or(0));
        let optional_count = |field: &str| match details.get(field) {
            Some(v) => count(v).map(i128::from),
            None => Some(0),
        };
        let write = optional_count("cache_write_tokens")?;
        // Vision prompts consume regular input tokens. Only Images has a
        // distinct rate for image input and a different token breakdown.
        let image = if self.model.kind == "image" {
            let tokens = optional_count("image_tokens")?;
            if details.get("text_tokens").is_some()
                && optional_count("text_tokens")? + tokens != input
            {
                return None;
            }
            tokens
        } else {
            0
        };
        if self.model.kind == "chat" && meter.cached_tokens.is_none() {
            return None;
        }
        if meter
            .actual_model
            .as_deref()
            .is_some_and(|model| !self.matches_model(model))
        {
            return None;
        }
        let ordinary = input - cached - write - image;
        if ordinary < 0
            || (cached > 0 && r.cached.is_none())
            || (write > 0 && r.write.is_none())
            || (image > 0 && r.image_input.is_none())
            || (meter.searches > 0 && search_micros == 0)
        {
            return None;
        }
        let mut inputs = ordinary * i128::from(r.input.filter(|r| *r > 0)?)
            + cached * i128::from(r.cached.unwrap_or(0))
            + write * i128::from(r.write.unwrap_or(0))
            + image * i128::from(r.image_input.unwrap_or(0));
        let mut outputs = output * i128::from(r.output.filter(|r| *r > 0)?);
        if r.long && input > 272_000 {
            inputs *= 2;
            outputs = outputs * 3 / 2;
        }
        let tokens_micros = (inputs + outputs + 500) / 1000;
        i64::try_from(tokens_micros + i128::from(meter.searches) * i128::from(search_micros)).ok()
    }
}
