//! The only network code. Everything else talks to a `Backend`, so it can be tested offline.

use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};

pub const MODELS_URL: &str = "https://openrouter.ai/api/v1/models";
const COMPLETIONS_URL: &str = "https://openrouter.ai/api/v1/chat/completions";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Completion {
    pub text: String,
    /// `usage.cost` in USD, when the provider reported it.
    pub cost: Option<f64>,
    pub latency_ms: u64,
    /// Time until the first visible text arrived (streamed calls only).
    pub first_token_ms: Option<u64>,
    /// The upstream host OpenRouter chose, when reported.
    pub provider: Option<String>,
}

/// A failed call. `cost` is set when the provider still reported a charge.
#[derive(Debug, Clone, PartialEq)]
pub struct CallError {
    pub message: String,
    pub cost: Option<f64>,
}

impl CallError {
    pub fn new(message: impl Into<String>) -> Self {
        CallError { message: message.into(), cost: None }
    }
}

pub trait Backend: Sync {
    /// Sends one chat-completions body. Streams when `body["stream"]` is true.
    fn complete(&self, body: &Value) -> Result<Completion, CallError>;
}

pub struct OpenRouter {
    client: reqwest::blocking::Client,
    key: String,
}

impl OpenRouter {
    pub fn new(key: String) -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(OpenRouter { client, key })
    }
}

impl Backend for OpenRouter {
    fn complete(&self, body: &Value) -> Result<Completion, CallError> {
        let start = Instant::now();
        let response = self
            .client
            .post(COMPLETIONS_URL)
            .bearer_auth(&self.key)
            .header("X-Title", "Spellcraft evals")
            .json(body)
            .send()
            .map_err(|e| CallError::new(format!("request failed: {}", without_url(&e))))?;
        let status = response.status();
        if !status.is_success() {
            let detail = response.text().unwrap_or_default();
            let detail: String = detail.chars().take(300).collect();
            return Err(CallError::new(format!("HTTP {}: {}", status.as_u16(), detail.trim())));
        }
        if body["stream"] == true {
            parse_stream(BufReader::new(response), start)
        } else {
            let text = response.text().map_err(|e| CallError::new(format!("read failed: {}", without_url(&e))))?;
            let mut c = parse_json(&text)?;
            c.latency_ms = start.elapsed().as_millis() as u64;
            Ok(c)
        }
    }
}

fn without_url(e: &reqwest::Error) -> String {
    let mut s = e.to_string();
    if let Some(url) = e.url() {
        s = s.replace(url.as_str(), "OpenRouter");
    }
    s
}

/// Public model list (no key) for prices. None on any failure.
pub fn fetch_models() -> Option<Value> {
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(20)).build().ok()?;
    client.get(MODELS_URL).send().ok()?.error_for_status().ok()?.json().ok()
}

fn cost_of(event: &Value) -> Option<f64> {
    event["usage"]["cost"].as_f64()
}

/// Reads an OpenRouter SSE stream with the same rules as the app's router:
/// error events fail, a finish reason other than "stop" fails, the stream must
/// end with [DONE] or a "stop" finish reason, and the text must not be empty.
pub fn parse_stream(reader: impl BufRead, start: Instant) -> Result<Completion, CallError> {
    let mut c = Completion::default();
    let mut stopped = false;
    let mut done = false;
    let fail = |c: &Completion, message: String| CallError { message, cost: c.cost };
    for line in reader.split(b'\n') {
        let line = line.map_err(|e| fail(&c, format!("connection interrupted: {e}")))?;
        let line = String::from_utf8(line).map_err(|_| fail(&c, "invalid response encoding".into()))?;
        let Some(data) = line.trim_end_matches('\r').strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            done = true;
            break;
        }
        let event: Value = serde_json::from_str(data).map_err(|_| fail(&c, "incomplete response event".into()))?;
        if let Some(cost) = cost_of(&event) {
            c.cost = Some(cost);
        }
        if c.provider.is_none() {
            c.provider = event["provider"].as_str().map(str::to_owned);
        }
        if !event["error"].is_null() || !event["choices"][0]["error"].is_null() {
            let e = if event["error"].is_null() { &event["choices"][0]["error"] } else { &event["error"] };
            return Err(fail(&c, format!("provider error: {}", e["message"].as_str().unwrap_or("unknown"))));
        }
        let choice = &event["choices"][0];
        if let Some(text) = choice["delta"]["content"].as_str() {
            if !text.is_empty() && c.first_token_ms.is_none() {
                c.first_token_ms = Some(start.elapsed().as_millis() as u64);
            }
            c.text.push_str(text);
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            if reason != "stop" {
                return Err(fail(&c, format!("the model stopped early ({reason})")));
            }
            stopped = true;
        }
    }
    c.latency_ms = start.elapsed().as_millis() as u64;
    if !done && !stopped {
        return Err(fail(&c, "connection interrupted before the rewrite finished".into()));
    }
    if c.text.trim().is_empty() {
        return Err(fail(&c, "the model returned no text".into()));
    }
    Ok(c)
}

/// Reads a non-streamed chat-completions response.
pub fn parse_json(body: &str) -> Result<Completion, CallError> {
    let v: Value = serde_json::from_str(body).map_err(|_| CallError::new("response is not JSON"))?;
    let cost = cost_of(&v);
    if !v["error"].is_null() {
        return Err(CallError { message: format!("provider error: {}", v["error"]["message"].as_str().unwrap_or("unknown")), cost });
    }
    let text = v["choices"][0]["message"]["content"].as_str().unwrap_or("").to_owned();
    if text.trim().is_empty() {
        return Err(CallError { message: "empty reply".into(), cost });
    }
    Ok(Completion { text, cost, latency_ms: 0, first_token_ms: None, provider: v["provider"].as_str().map(str::to_owned) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(s: &str) -> Result<Completion, CallError> {
        parse_stream(s.as_bytes(), Instant::now())
    }

    #[test]
    fn streams_collect_text_cost_and_provider() {
        let s = ": OPENROUTER PROCESSING\n\ndata: {\"provider\":\"Host\",\"choices\":[{\"delta\":{\"content\":\"Fix \"}}]}\r\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"it.\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"cost\":0.00002}}\n\ndata: [DONE]\n";
        let c = stream(s).unwrap();
        assert_eq!(c.text, "Fix it.");
        assert_eq!(c.cost, Some(0.00002));
        assert_eq!(c.provider.as_deref(), Some("Host"));
        assert!(c.first_token_ms.is_some());
    }

    #[test]
    fn stream_failures_match_the_app() {
        assert!(stream("data: {\"choices\":[{\"delta\":{\"content\":\"a\"},\"finish_reason\":\"length\"}]}\n").unwrap_err().message.contains("length"));
        assert!(stream("data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n").unwrap_err().message.contains("interrupted"));
        assert!(stream("data: [DONE]\n").unwrap_err().message.contains("no text"));
        let e = stream("data: {\"usage\":{\"cost\":0.1},\"error\":{\"message\":\"boom\"}}\n").unwrap_err();
        assert_eq!((e.message.as_str(), e.cost), ("provider error: boom", Some(0.1)));
        // Ends with a stop reason but no [DONE]: still complete.
        assert_eq!(stream("data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n").unwrap().text, "ok");
    }

    #[test]
    fn json_replies_are_parsed() {
        let c = parse_json(r#"{"choices":[{"message":{"content":"{\"score\":2}"}}],"usage":{"cost":0.003}}"#).unwrap();
        assert_eq!((c.text.as_str(), c.cost), ("{\"score\":2}", Some(0.003)));
        assert_eq!(parse_json(r#"{"choices":[{"message":{"content":""}}],"usage":{"cost":0.001}}"#).unwrap_err().cost, Some(0.001));
        assert!(parse_json("nope").is_err());
    }
}
