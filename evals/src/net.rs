//! The only network code. Everything else talks to a `Backend`, so it can be tested offline.

use serde_json::Value;
use spellcraft_core::sse::{Stream, StreamError};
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
        CallError {
            message: message.into(),
            cost: None,
        }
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
            return Err(CallError::new(format!(
                "HTTP {}: {}",
                status.as_u16(),
                detail.trim()
            )));
        }
        if body["stream"] == true {
            parse_stream(BufReader::new(response), start)
        } else {
            let text = response
                .text()
                .map_err(|e| CallError::new(format!("read failed: {}", without_url(&e))))?;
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
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .ok()?;
    client
        .get(MODELS_URL)
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .ok()
}

fn cost_of(event: &Value) -> Option<f64> {
    event["usage"]["cost"].as_f64()
}

/// Reads an OpenRouter SSE stream with the app's own parser
/// (`spellcraft_core::sse`), so a response the app would reject fails here too.
pub fn parse_stream(reader: impl BufRead, start: Instant) -> Result<Completion, CallError> {
    let mut stream = Stream::default();
    let mut first_token_ms = None;
    let mut done = false;
    let fail = |s: &Stream, message: String| CallError {
        message,
        cost: s.cost,
    };
    for line in reader.split(b'\n') {
        let mut line = line.map_err(|e| fail(&stream, format!("connection interrupted: {e}")))?;
        line.push(b'\n');
        let finished = stream.feed(&line).map_err(|e| fail(&stream, describe(e)))?;
        if first_token_ms.is_none() && !stream.text.is_empty() {
            first_token_ms = Some(start.elapsed().as_millis() as u64);
        }
        if finished {
            done = true;
            break;
        }
    }
    let latency_ms = start.elapsed().as_millis() as u64;
    stream
        .finish(done)
        .map_err(|e| fail(&stream, describe(e)))?;
    Ok(Completion {
        text: stream.text,
        cost: stream.cost,
        latency_ms,
        first_token_ms,
        provider: stream.provider,
    })
}

fn describe(e: StreamError) -> String {
    match e {
        StreamError::Encoding => "invalid response encoding".into(),
        StreamError::Malformed => "incomplete response event".into(),
        StreamError::Provider(m) => format!("provider error: {m}"),
        StreamError::StoppedEarly(reason) => format!("the model stopped early ({reason})"),
        StreamError::TooLong => "response too long".into(),
        StreamError::Interrupted => "connection interrupted before the rewrite finished".into(),
        StreamError::Empty => "the model returned no text".into(),
    }
}

/// Reads a non-streamed chat-completions response.
pub fn parse_json(body: &str) -> Result<Completion, CallError> {
    let v: Value =
        serde_json::from_str(body).map_err(|_| CallError::new("response is not JSON"))?;
    let cost = cost_of(&v);
    if !v["error"].is_null() {
        return Err(CallError {
            message: format!(
                "provider error: {}",
                v["error"]["message"].as_str().unwrap_or("unknown")
            ),
            cost,
        });
    }
    let text = v["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    if text.trim().is_empty() {
        return Err(CallError {
            message: "empty reply".into(),
            cost,
        });
    }
    Ok(Completion {
        text,
        cost,
        latency_ms: 0,
        first_token_ms: None,
        provider: v["provider"].as_str().map(str::to_owned),
    })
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
        assert!(stream(
            "data: {\"choices\":[{\"delta\":{\"content\":\"a\"},\"finish_reason\":\"length\"}]}\n"
        )
        .unwrap_err()
        .message
        .contains("length"));
        assert!(
            stream("data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n")
                .unwrap_err()
                .message
                .contains("interrupted")
        );
        assert!(stream("data: [DONE]\n")
            .unwrap_err()
            .message
            .contains("no text"));
        let e = stream("data: {\"usage\":{\"cost\":0.1},\"error\":{\"message\":\"boom\"}}\n")
            .unwrap_err();
        assert_eq!(
            (e.message.as_str(), e.cost),
            ("provider error: boom", Some(0.1))
        );
        // Ends with a stop reason but no [DONE]: still complete.
        assert_eq!(stream("data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n").unwrap().text, "ok");
    }

    #[test]
    fn json_replies_are_parsed() {
        let c = parse_json(
            r#"{"choices":[{"message":{"content":"{\"score\":2}"}}],"usage":{"cost":0.003}}"#,
        )
        .unwrap();
        assert_eq!((c.text.as_str(), c.cost), ("{\"score\":2}", Some(0.003)));
        assert_eq!(
            parse_json(r#"{"choices":[{"message":{"content":""}}],"usage":{"cost":0.001}}"#)
                .unwrap_err()
                .cost,
            Some(0.001)
        );
        assert!(parse_json("nope").is_err());
    }
}
