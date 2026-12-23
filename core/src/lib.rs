//! Code the app and the eval harness must share exactly: the rewrite
//! instructions, verification, secret redaction, and OpenRouter stream rules.
pub mod change;
pub mod compose;
pub mod prompt;
pub mod redact;
pub mod sse;
pub mod verify;
