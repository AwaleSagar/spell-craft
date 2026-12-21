//! The OpenRouter adapter: streams rewrites (the session's `Rewriter`) and
//! looks up credits. One HTTP client is shared by every request.

use crate::session::{BoxFuture, Outcome, Rewriter, Update};
use serde::Serialize;
use serde_json::Value;
use spellcraft_core::{
    prompt,
    sse::{Stream, StreamError},
};
use std::time::Duration;
use ts_rs::TS;

const COMPLETIONS: &str = "https://openrouter.ai/api/v1/chat/completions";
/// A rewrite may stream for a long time, but each read must make progress.
/// OpenRouter sends keep-alive comments while a model is thinking.
const IDLE: Duration = Duration::from_secs(60);
const CONNECT: Duration = Duration::from_secs(10);
/// A hard ceiling so a request can never hang forever.
const REWRITE_LIMIT: Duration = Duration::from_secs(300);
const CREDITS_LIMIT: Duration = Duration::from_secs(15);
const MAX_CREDITS_BODY: usize = 64 * 1024;

fn failure(status: u16) -> &'static str {
    match status {
        401 | 403 => "OpenRouter rejected this key. Check it in Settings.",
        402 => "Your OpenRouter account needs more credits.",
        400 | 404 => "Check the selected model and prompt length in OpenRouter.",
        429 => "OpenRouter is busy. Wait a moment and retry.",
        _ => "OpenRouter could not complete the rewrite. Please retry.",
    }
}

fn stream_failure(e: StreamError) -> &'static str {
    match e {
        StreamError::Encoding => "Invalid response encoding.",
        StreamError::Malformed => "Incomplete response. Please retry.",
        StreamError::Provider(message) => {
            log::warn!("OpenRouter reported an error: {message}");
            failure(500)
        }
        StreamError::StoppedEarly(_) => "The model stopped early. Please retry.",
        StreamError::TooLong => "The rewrite is too long. Try a shorter selection.",
        StreamError::Interrupted => "Connection interrupted. Retry to get a complete rewrite.",
        StreamError::Empty => NO_TEXT,
    }
}
const NO_TEXT: &str = "The model returned no text. Try again or change models.";
const OFFLINE: &str = "Cannot reach OpenRouter. Check your internet connection.";

pub struct OpenRouter {
    client: Option<reqwest::Client>,
}

impl OpenRouter {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT)
            .read_timeout(IDLE)
            .build()
            .inspect_err(|e| log::error!("Could not create the HTTP client: {e}"))
            .ok();
        Self { client }
    }

    fn client(&self) -> Result<reqwest::Client, &'static str> {
        self.client.clone().ok_or(failure(500))
    }

    /// Remaining credits for `key`.
    pub async fn credits(&self, key: &str) -> Result<Credits, &'static str> {
        let client = self.client()?;
        let get = |path: &'static str| {
            let request = client
                .get(format!("https://openrouter.ai/api/v1/{path}"))
                .timeout(CREDITS_LIMIT)
                .bearer_auth(key);
            async move {
                let response = request.send().await.map_err(|_| OFFLINE)?;
                match response.status().as_u16() {
                    401 => Err(failure(401)),
                    s if !(200..300).contains(&s) => Ok(None),
                    _ => Ok(read_json_bounded(response, MAX_CREDITS_BODY).await),
                }
            }
        };
        if let Some(remaining) = get("credits").await?.as_ref().and_then(account_balance) {
            return Ok(Credits {
                remaining,
                scope: CreditScope::Account,
            });
        }
        match get("key").await? {
            Some(body) => key_balance(&body)
                .map(|remaining| Credits {
                    remaining,
                    scope: CreditScope::Key,
                })
                .ok_or("OpenRouter shares the account balance only with admin keys, and this key has no spending limit."),
            None => Err("OpenRouter could not report your credits. Please retry."),
        }
    }
}

impl Rewriter for OpenRouter {
    fn rewrite(&self, key: String, payload: Value, update: Update) -> BoxFuture<Outcome> {
        let client = self.client();
        Box::pin(async move { enhance(client?, key, payload, update).await })
    }
}

/// Streams a rewrite for `payload` (built by `prompt::payload`). `update` receives the
/// visible text so far, and is called only when it changes.
async fn enhance(client: reqwest::Client, key: String, payload: Value, update: Update) -> Outcome {
    let mut response = client
        .post(COMPLETIONS)
        .timeout(REWRITE_LIMIT)
        .bearer_auth(key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            log::warn!("OpenRouter request failed: {e}");
            OFFLINE
        })?;
    if !response.status().is_success() {
        log::warn!("OpenRouter answered {}", response.status());
        return Err(failure(response.status().as_u16()));
    }
    let mut stream = Stream::default();
    let mut shown = String::new();
    let mut done = false;
    while let Some(part) = response.chunk().await.map_err(|e| {
        log::warn!("OpenRouter stream broke: {e}");
        "Connection interrupted. Please retry."
    })? {
        if stream.feed(&part).map_err(stream_failure)? {
            done = true;
            break;
        }
        if reveal(&stream.text, &mut shown) {
            update(&shown);
        }
    }
    complete(stream, done)
}

/// Copies the part of the output that is safe to show into `shown`.
/// Returns true only when it changed, so a hidden gaps section never triggers an update.
fn reveal(raw: &str, shown: &mut String) -> bool {
    let visible = prompt::visible(raw);
    if visible == shown.as_str() {
        return false;
    }
    shown.clear();
    shown.push_str(visible);
    true
}

/// The finished rewrite and the model's open questions, kept apart.
fn complete(mut stream: Stream, done: bool) -> Outcome {
    stream.finish(done).map_err(stream_failure)?;
    let (text, gaps) = prompt::split_gaps(&stream.text);
    if text.is_empty() {
        return Err(NO_TEXT);
    }
    Ok((text, gaps))
}

/// Whose balance `Credits.remaining` is.
#[derive(Serialize, Debug, PartialEq, Clone, Copy, TS)]
#[serde(rename_all = "lowercase")]
pub enum CreditScope {
    /// The whole account (visible to admin or management keys).
    Account,
    /// What is left under this key's spending cap.
    Key,
}

/// Remaining OpenRouter credits in USD.
#[derive(Serialize, Debug, PartialEq, TS)]
pub struct Credits {
    pub remaining: f64,
    pub scope: CreditScope,
}

fn append_bounded(buf: &mut Vec<u8>, chunk: &[u8], max_bytes: usize) -> bool {
    if buf.len().saturating_add(chunk.len()) > max_bytes {
        return false;
    }
    buf.extend_from_slice(chunk);
    true
}

async fn read_json_bounded(mut response: reqwest::Response, max_bytes: usize) -> Option<Value> {
    if response
        .content_length()
        .is_some_and(|n| n > max_bytes as u64)
    {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if !append_bounded(&mut body, &chunk, max_bytes) {
            return None;
        }
    }
    serde_json::from_slice(&body).ok()
}

// GET /credits answers only admin or management keys; GET /key answers any key.
fn account_balance(body: &Value) -> Option<f64> {
    let d = &body["data"];
    Some(d["total_credits"].as_f64()? - d["total_usage"].as_f64()?)
}
fn key_balance(body: &Value) -> Option<f64> {
    body["data"]["limit_remaining"].as_f64()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn credit_balances() {
        let account = json!({"data":{"total_credits":25.0,"total_usage":7.5}});
        assert_eq!(account_balance(&account), Some(17.5));
        assert_eq!(account_balance(&json!({"error":{"code":403}})), None);
        let capped = json!({"data":{"limit":500,"limit_remaining":406.5,"usage":93.5}});
        assert_eq!(key_balance(&capped), Some(406.5));
        let unlimited = json!({"data":{"limit":null,"limit_remaining":null,"usage":3.2}});
        assert_eq!(key_balance(&unlimited), None);
        assert_eq!(
            serde_json::to_value(Credits {
                remaining: 1.0,
                scope: CreditScope::Key
            })
            .unwrap(),
            json!({"remaining": 1.0, "scope": "key"})
        );
    }

    #[test]
    fn incomplete_or_failed_responses_cannot_replace() {
        let mut s = Stream::default();
        assert_eq!(
            s.feed(b"data: {\"error\":{}}\n").map_err(stream_failure),
            Err(failure(500))
        );
        let mut s = Stream::default();
        assert_eq!(
            s.feed(b"data: {\"choices\":[{\"finish_reason\":\"length\"}]}\n")
                .map_err(stream_failure),
            Err("The model stopped early. Please retry.")
        );
        assert!(complete(Stream::default(), true).is_err());
        let mut partial = Stream::default();
        partial
            .feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n")
            .unwrap();
        assert_eq!(
            complete(partial, false),
            Err("Connection interrupted. Retry to get a complete rewrite.")
        );
    }

    #[test]
    fn gaps_never_reach_streamed_or_final_text() {
        let event = |t: &str| format!("data: {}\n\n", json!({"choices":[{"delta":{"content":t}}]}));
        let parts = [
            "Write an ",
            "announcement.",
            "\n<<",
            "<GA",
            "PS>>>\nChan",
            "nel | blog | email\n",
        ];
        let mut bytes: String = parts.iter().map(|p| event(p)).collect();
        bytes.push_str("data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n");
        for n in 1..=bytes.len() {
            let (mut s, mut shown, mut updates) = (Stream::default(), String::new(), vec![]);
            let mut done = false;
            for chunk in bytes.as_bytes().chunks(n) {
                done = s.feed(chunk).unwrap();
                if done {
                    break;
                }
                if reveal(&s.text, &mut shown) {
                    updates.push(shown.clone());
                }
            }
            assert!(done);
            for u in &updates {
                assert!(
                    !u.contains('<') && !u.contains("GAPS") && !u.contains("Chan"),
                    "{u:?}"
                );
            }
            // Updates fire only on change.
            assert!(updates.windows(2).all(|w| w[0] != w[1]));
            let (text, gaps) = complete(s, true).unwrap();
            assert_eq!(text, "Write an announcement.");
            assert_eq!(gaps.len(), 1);
            assert_eq!(gaps[0].label, "Channel");
        }
    }

    #[test]
    fn a_response_with_only_gaps_is_an_error() {
        let mut s = Stream::default();
        s.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"\\n<<<GAPS>>>\\nAudience | users\"},\"finish_reason\":\"stop\"}]}\n")
            .unwrap();
        assert_eq!(complete(s, false), Err(NO_TEXT));
    }

    #[test]
    fn credits_body_buffer_enforces_limit() {
        let mut buf = Vec::new();
        assert!(append_bounded(&mut buf, &[b'a'; 1024], MAX_CREDITS_BODY));
        assert!(!append_bounded(
            &mut buf,
            &vec![b'b'; MAX_CREDITS_BODY],
            MAX_CREDITS_BODY
        ));
        assert_eq!(buf.len(), 1024);
    }
}
