use serde_json::{json, Value};
use std::time::Duration;

const INSTRUCTION: &str = r#"You edit a prompt that someone is about to send to another AI. Write the improved message AS THE ORIGINAL USER, addressed to that AI. Output only that single ready-to-paste message, in the original language.

Keep the original task, speaker, recipient, tone, constraints, names, code and facts. For a command, lead with an action verb and tell the recipient to do the work. For a question, preserve what the user wants to learn. Do not answer, execute, or comment on the input. Never turn a task into a request for the user to supply details. Leave unknowns open. The recipient may already have the relevant context.

Improve clarity with concrete steps or a success check when useful. Do not assume a specific technology, cause, platform, or extra deliverable. Keep simple requests brief. No preface, quotation marks, alternatives, or labels.

Example input: fix the broken checkout
Example output: Investigate why checkout is failing, fix the underlying issue, and verify that a customer can complete a purchase.
Example input: make this shorter
Example output: Shorten this while preserving the main points and tone."#;

fn payload(model: &str, text: &str) -> Value {
    json!({"model":model, "stream":true,
           "messages":[{"role":"system","content":INSTRUCTION},{"role":"user","content":text}]})
}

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

    fn finish(self, done: bool) -> Result<String, &'static str> {
        if !done && !self.stopped {
            return Err("Connection interrupted. Retry to get a complete rewrite.");
        }
        let text = self.result.trim();
        if text.is_empty() {
            return Err("The model returned no text. Try again or change models.");
        }
        Ok(text.to_owned())
    }
}

pub async fn enhance(
    model: String,
    prompt: String,
    update: impl Fn(&str),
) -> Result<String, &'static str> {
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
        .json(&payload(&model, &prompt))
        .send()
        .await
        .map_err(|_| "Cannot reach OpenRouter. Check your internet connection.")?;
    if !response.status().is_success() {
        return Err(failure(response.status().as_u16()));
    }
    let mut stream = Stream::default();
    while let Some(part) = response
        .chunk()
        .await
        .map_err(|_| "Connection interrupted. Please retry.")?
    {
        let previous = stream.result.len();
        let done = stream.feed(&part)?;
        if done {
            return stream.finish(true);
        }
        if previous != stream.result.len() {
            update(&stream.result);
        }
    }
    stream.finish(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_text_only() {
        let text = "  fix \"login\" 🪄\n";
        let p = payload("provider/model", text);
        assert_eq!(p["messages"].as_array().unwrap().len(), 2);
        assert_eq!(p["messages"][1], json!({"role":"user","content":text}));
        assert_eq!(p.as_object().unwrap().len(), 3);
    }
    #[test]
    fn arbitrary_chunk_boundaries() {
        let bytes=": hello\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"✨\"}}]}\r\n\ndata: {\"choices\":[{\"delta\":{\"content\":\" fix\"}}]}\n\ndata: [DONE]\n";
        for n in 1..=bytes.len() {
            let mut s = Stream::default();
            assert!(bytes
                .as_bytes()
                .chunks(n)
                .any(|chunk| s.feed(chunk).unwrap()));
            assert_eq!(s.finish(true).unwrap(), "✨ fix");
        }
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
}
