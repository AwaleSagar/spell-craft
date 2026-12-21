//! Reads an OpenRouter chat-completions stream (server-sent events).
//!
//! The rules, shared by the app and the eval harness so both judge a response
//! the same way:
//! - error events fail;
//! - a finish reason other than "stop" fails;
//! - the stream must end with `[DONE]` or a "stop" finish reason;
//! - the text must not be empty.

use serde_json::Value;

/// Why a stream did not produce a complete response.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamError {
    /// A line was not valid UTF-8.
    Encoding,
    /// A `data:` line was not a JSON event.
    Malformed,
    /// The provider reported an error; carries its message, if any.
    Provider(String),
    /// The model stopped for a reason other than "stop"; carries the reason.
    StoppedEarly(String),
    /// The response grew past the size limits.
    TooLong,
    /// The stream ended before `[DONE]` or a "stop" finish reason.
    Interrupted,
    /// The stream finished without any text.
    Empty,
}

/// Responses larger than this are rejected rather than buffered without bound.
pub const MAX_PENDING: usize = 1024 * 1024;
pub const MAX_TEXT: usize = 128 * 1024;

/// Accumulates a response from network chunks of any size.
#[derive(Default, Debug)]
pub struct Stream {
    pending: Vec<u8>,
    stopped: bool,
    /// The text received so far.
    pub text: String,
    /// The cost OpenRouter reported, if any.
    pub cost: Option<f64>,
    /// The upstream provider OpenRouter routed to, if reported.
    pub provider: Option<String>,
}

impl Stream {
    /// Feeds raw bytes. A chunk may split a UTF-8 character or hold several
    /// events. Returns true once `[DONE]` arrives.
    pub fn feed(&mut self, chunk: &[u8]) -> Result<bool, StreamError> {
        self.pending.extend_from_slice(chunk);
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            if self.line(&line)? {
                return Ok(true);
            }
        }
        if self.pending.len() > MAX_PENDING || self.text.len() > MAX_TEXT {
            return Err(StreamError::TooLong);
        }
        Ok(false)
    }

    fn line(&mut self, line: &[u8]) -> Result<bool, StreamError> {
        let line = std::str::from_utf8(line).map_err(|_| StreamError::Encoding)?;
        let Some(data) = line.trim_end().strip_prefix("data:") else {
            return Ok(false);
        };
        let data = data.trim();
        if data == "[DONE]" {
            return Ok(true);
        }
        let event: Value = serde_json::from_str(data).map_err(|_| StreamError::Malformed)?;
        if let Some(cost) = event["usage"]["cost"].as_f64() {
            self.cost = Some(cost);
        }
        if self.provider.is_none() {
            self.provider = event["provider"].as_str().map(str::to_owned);
        }
        let choice = &event["choices"][0];
        for error in [&event["error"], &choice["error"]] {
            if !error.is_null() {
                let message = error["message"].as_str().unwrap_or("unknown");
                return Err(StreamError::Provider(message.into()));
            }
        }
        if let Some(text) = choice["delta"]["content"].as_str() {
            self.text.push_str(text);
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            if reason != "stop" {
                return Err(StreamError::StoppedEarly(reason.into()));
            }
            self.stopped = true;
        }
        Ok(false)
    }

    /// Checks that the response is complete once the connection ends.
    /// `done` says whether `[DONE]` arrived. A last line without a newline is
    /// still read.
    pub fn finish(&mut self, done: bool) -> Result<(), StreamError> {
        let mut done = done;
        if !done && !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            done = self.line(&line)?;
        }
        if !done && !self.stopped {
            return Err(StreamError::Interrupted);
        }
        if self.text.trim().is_empty() {
            return Err(StreamError::Empty);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &str) -> (Stream, Result<(), StreamError>) {
        let mut s = Stream::default();
        let mut done = false;
        for chunk in bytes.as_bytes().chunks(7) {
            match s.feed(chunk) {
                Ok(true) => {
                    done = true;
                    break;
                }
                Ok(false) => (),
                Err(e) => return (s, Err(e)),
            }
        }
        let result = s.finish(done);
        (s, result)
    }

    #[test]
    fn arbitrary_chunk_boundaries() {
        let bytes = ": hello\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"✨\"}}]}\r\n\ndata: {\"choices\":[{\"delta\":{\"content\":\" fix\"}}]}\n\ndata: [DONE]\n";
        for n in 1..=bytes.len() {
            let mut s = Stream::default();
            assert!(bytes
                .as_bytes()
                .chunks(n)
                .any(|chunk| s.feed(chunk).unwrap()));
            s.finish(true).unwrap();
            assert_eq!(s.text, "✨ fix");
        }
    }

    #[test]
    fn collects_cost_and_provider() {
        let (s, r) = read(": OPENROUTER PROCESSING\n\ndata: {\"provider\":\"Host\",\"choices\":[{\"delta\":{\"content\":\"Fix \"}}]}\r\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"it.\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"cost\":0.00002}}\n\ndata: [DONE]\n");
        r.unwrap();
        assert_eq!(s.text, "Fix it.");
        assert_eq!(s.cost, Some(0.00002));
        assert_eq!(s.provider.as_deref(), Some("Host"));
    }

    #[test]
    fn incomplete_or_failed_responses_fail() {
        let stopped =
            "data: {\"choices\":[{\"delta\":{\"content\":\"a\"},\"finish_reason\":\"length\"}]}\n";
        assert_eq!(
            read(stopped).1,
            Err(StreamError::StoppedEarly("length".into()))
        );
        let cut = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n";
        assert_eq!(read(cut).1, Err(StreamError::Interrupted));
        assert_eq!(read("data: [DONE]\n").1, Err(StreamError::Empty));
        let (s, r) = read("data: {\"usage\":{\"cost\":0.1},\"error\":{\"message\":\"boom\"}}\n");
        assert_eq!(r, Err(StreamError::Provider("boom".into())));
        assert_eq!(s.cost, Some(0.1));
        let (_, r) = read("data: {\"choices\":[{\"error\":{}}]}\n");
        assert_eq!(r, Err(StreamError::Provider("unknown".into())));
        assert_eq!(read("data: {not json\n").1, Err(StreamError::Malformed));
        let mut s = Stream::default();
        assert_eq!(s.feed(&[b'd', 0xff, b'\n']), Err(StreamError::Encoding));
    }

    #[test]
    fn a_stop_reason_completes_without_done_even_without_a_final_newline() {
        let (s, r) = read(
            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}",
        );
        r.unwrap();
        assert_eq!(s.text, "ok");
    }

    #[test]
    fn oversized_responses_are_rejected() {
        let mut s = Stream::default();
        assert_eq!(
            s.feed(&vec![b'x'; MAX_PENDING + 1]),
            Err(StreamError::TooLong)
        );
    }
}
