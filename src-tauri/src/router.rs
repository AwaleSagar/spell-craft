use crate::prompt::{self, Gap};
use serde_json::Value;
use std::time::Duration;

fn failure(status: u16) -> &'static str {
    match status {
        401 | 403 => "OpenRouter rejected this key. Check it in Settings.",
        402 => "Your OpenRouter account needs more credits.",
        400 | 404 => "Check the selected model and prompt length in OpenRouter.",
        429 => "OpenRouter is busy. Wait a moment and retry.",
        _ => "OpenRouter could not complete the rewrite. Please retry.",
    }
}

#[derive(Default)]
struct Stream {
    pending: Vec<u8>,
    result: String,
    stopped: bool,
}

impl Stream {
    // A network frame can split a UTF-8 character or contain several SSE records.
    fn feed(&mut self, chunk: &[u8]) -> Result<bool, &'static str> {
        self.pending.extend_from_slice(chunk);
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<_> = self.pending.drain(..=end).collect();
            let line = std::str::from_utf8(&line).map_err(|_| "Invalid response encoding.")?;
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            if data.trim() == "[DONE]" {
                return Ok(true);
            }
            let event: Value =
                serde_json::from_str(data).map_err(|_| "Incomplete response. Please retry.")?;
            if !event["error"].is_null() || !event["choices"][0]["error"].is_null() {
                return Err(failure(500));
            }
            let choice = &event["choices"][0];
            if let Some(reason) = choice["finish_reason"].as_str() {
                if reason != "stop" {
                    return Err("The model stopped early. Please retry.");
                }
                self.stopped = true;
            }
            if let Some(text) = choice["delta"]["content"].as_str() {
                self.result.push_str(text);
            }
        }
        if self.pending.len() > 1024 * 1024 || self.result.len() > 128 * 1024 {
            return Err("The rewrite is too long. Try a shorter selection.");
        }
        Ok(false)
    }

    /// Copies the part of the output that is safe to show into `shown`.
    /// Returns true only when it changed, so a hidden gaps section never triggers an update.
    fn reveal(&self, shown: &mut String) -> bool {
        let visible = prompt::visible(&self.result);
        if visible == shown.as_str() {
            return false;
        }
        shown.clear();
        shown.push_str(visible);
        true
    }

    /// The finished rewrite and the model's open questions, kept apart.
    fn finish(self, done: bool) -> Result<(String, Vec<Gap>), &'static str> {
        if !done && !self.stopped {
            return Err("Connection interrupted. Retry to get a complete rewrite.");
        }
        let (text, gaps) = prompt::split_gaps(&self.result);
        if text.is_empty() {
            return Err("The model returned no text. Try again or change models.");
        }
        Ok((text, gaps))
    }
}

/// Remaining OpenRouter credits in USD. `scope` is "account" for the whole
/// account balance, or "key" when only this key's spending cap is visible.
#[derive(serde::Serialize, Debug, PartialEq)]
pub struct Credits {
    pub remaining: f64,
    pub scope: &'static str,
}

// GET /credits answers only admin or management keys; GET /key answers any key.
fn account_balance(body: &Value) -> Option<f64> {
    let d = &body["data"];
    Some(d["total_credits"].as_f64()? - d["total_usage"].as_f64()?)
}
fn key_balance(body: &Value) -> Option<f64> {
    body["data"]["limit_remaining"].as_f64()
}

pub async fn credits() -> Result<Credits, &'static str> {
    let key = tauri::async_runtime::spawn_blocking(crate::read_key)
        .await
        .ok()
        .flatten()
        .ok_or("Add an OpenRouter key in Settings to see your credits.")?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| failure(500))?;
    let get = |path: &'static str| {
        let request = client
            .get(format!("https://openrouter.ai/api/v1/{path}"))
            .bearer_auth(&key);
        async move {
            let response = request
                .send()
                .await
                .map_err(|_| "Cannot reach OpenRouter. Check your internet connection.")?;
            match response.status().as_u16() {
                401 => Err(failure(401)),
                s if !(200..300).contains(&s) => Ok(None),
                _ => Ok(response.json::<Value>().await.ok()),
            }
        }
    };
    if let Some(remaining) = get("credits").await?.as_ref().and_then(account_balance) {
        return Ok(Credits {
            remaining,
            scope: "account",
        });
    }
    match get("key").await? {
        Some(body) => key_balance(&body)
            .map(|remaining| Credits {
                remaining,
                scope: "key",
            })
            .ok_or("OpenRouter shares the account balance only with admin keys, and this key has no spending limit."),
        None => Err("OpenRouter could not report your credits. Please retry."),
    }
}

/// Streams a rewrite for `payload` (built by `prompt::payload`). `update` receives the
/// visible text so far, and is called only when it changes.
pub async fn enhance(
    payload: Value,
    update: impl Fn(&str),
) -> Result<(String, Vec<Gap>), &'static str> {
    let key = tauri::async_runtime::spawn_blocking(crate::read_key)
        .await
        .ok()
        .flatten()
        .ok_or("Add an OpenRouter key in Settings to enhance prompts.")?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|_| failure(500))?;
    let mut response = client
        .post("https://openrouter.ai/api/v1/chat/completions")
        .bearer_auth(key)
        .json(&payload)
        .send()
        .await
        .map_err(|_| "Cannot reach OpenRouter. Check your internet connection.")?;
    if !response.status().is_success() {
        return Err(failure(response.status().as_u16()));
    }
    let mut stream = Stream::default();
    let mut shown = String::new();
    while let Some(part) = response
        .chunk()
        .await
        .map_err(|_| "Connection interrupted. Please retry.")?
    {
        if stream.feed(&part)? {
            return stream.finish(true);
        }
        if stream.reveal(&mut shown) {
            update(&shown);
        }
    }
    stream.finish(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn arbitrary_chunk_boundaries() {
        let bytes=": hello\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"✨\"}}]}\r\n\ndata: {\"choices\":[{\"delta\":{\"content\":\" fix\"}}]}\n\ndata: [DONE]\n";
        for n in 1..=bytes.len() {
            let mut s = Stream::default();
            assert!(bytes
                .as_bytes()
                .chunks(n)
                .any(|chunk| s.feed(chunk).unwrap()));
            assert_eq!(s.finish(true).unwrap(), ("✨ fix".into(), vec![]));
        }
    }
    #[test]
    fn credit_balances() {
        let account = json!({"data":{"total_credits":25.0,"total_usage":7.5}});
        assert_eq!(account_balance(&account), Some(17.5));
        assert_eq!(account_balance(&json!({"error":{"code":403}})), None);
        let capped = json!({"data":{"limit":500,"limit_remaining":406.5,"usage":93.5}});
        assert_eq!(key_balance(&capped), Some(406.5));
        let unlimited = json!({"data":{"limit":null,"limit_remaining":null,"usage":3.2}});
        assert_eq!(key_balance(&unlimited), None);
    }
    #[test]
    fn incomplete_or_failed_responses_cannot_replace() {
        let mut s = Stream::default();
        assert!(s.feed(b"data: {\"error\":{}}\n").is_err());
        assert!(s
            .feed(b"data: {\"choices\":[{\"finish_reason\":\"length\"}]}\n")
            .is_err());
        assert!(s.finish(true).is_err());
        assert!(Stream {
            result: "partial".into(),
            ..Default::default()
        }
        .finish(false)
        .is_err());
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
                if s.reveal(&mut shown) {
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
            let (text, gaps) = s.finish(true).unwrap();
            assert_eq!(text, "Write an announcement.");
            assert_eq!(gaps.len(), 1);
            assert_eq!(gaps[0].label, "Channel");
        }
    }
    #[test]
    fn a_response_with_only_gaps_is_an_error() {
        let s = Stream {
            result: "\n<<<GAPS>>>\nAudience | users".into(),
            stopped: true,
            ..Default::default()
        };
        assert_eq!(
            s.finish(false).unwrap_err(),
            "The model returned no text. Try again or change models."
        );
    }
}
