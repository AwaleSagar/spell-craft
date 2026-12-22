//! Ephemeral secret redaction and restoration for outbound prompts.
//!
//! Replaces canonical credentials (API keys, tokens, JWTs, PEM keys, URI
//! credentials) with deterministic placeholders before text leaves the device,
//! then restores surviving placeholders verbatim once the rewrite returns.

use std::collections::HashSet;
use std::fmt;

/// Ephemeral in-memory map of placeholder -> secret value.
/// Overwrites and clears all stored secret bytes when dropped.
#[derive(Default)]
pub struct SecretVault {
    entries: Vec<(String, String)>,
}

impl SecretVault {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn missing_from<'a>(&'a self, text: &'a str) -> impl Iterator<Item = &'a str> {
        self.entries
            .iter()
            .map(|(key, _)| key.as_str())
            .filter(|key| !text.contains(key))
    }

    fn get_by_placeholder(&self, placeholder: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k == placeholder)
            .map(|(_, v)| v.as_str())
    }

    fn placeholder_for_secret(&self, secret: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(_, v)| v == secret)
            .map(|(k, _)| k.as_str())
    }
}

impl fmt::Debug for SecretVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretVault")
            .field("count", &self.entries.len())
            .finish()
    }
}

impl Drop for SecretVault {
    fn drop(&mut self) {
        for (k, v) in &mut self.entries {
            zeroize_string(k);
            zeroize_string(v);
        }
        self.entries.clear();
    }
}

fn zeroize_string(s: &mut String) {
    // SAFETY: We only overwrite existing UTF-8 bytes with 0x00 (valid ASCII/UTF-8)
    // and immediately clear the String so no zero bytes are ever observed.
    unsafe {
        let bytes = s.as_bytes_mut();
        for b in bytes.iter_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    s.clear();
}

/// Result of restoring redacted placeholders back into rewritten text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreResult {
    pub text: String,
    pub restored: usize,
    pub missing: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SecretKind {
    ApiKey,
    Token,
    Secret,
}

impl SecretKind {
    fn prefix(self) -> &'static str {
        match self {
            SecretKind::ApiKey => "API_KEY",
            SecretKind::Token => "TOKEN",
            SecretKind::Secret => "SECRET",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
    kind: SecretKind,
}

/// Detects canonical credentials in `text` and replaces them with deterministic
/// placeholders (`<API_KEY_1>`, `<TOKEN_1>`, `<SECRET_1>`).
pub fn redact(text: &str) -> (String, SecretVault) {
    let spans = collect_spans(text);
    if spans.is_empty() {
        return (text.to_owned(), SecretVault::default());
    }

    let mut vault = SecretVault::default();
    let mut api_key_n = 0usize;
    let mut token_n = 0usize;
    let mut secret_n = 0usize;

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;

    for span in spans {
        out.push_str(&text[cursor..span.start]);
        let raw = &text[span.start..span.end];
        let placeholder = if let Some(existing) = vault.placeholder_for_secret(raw) {
            existing.to_owned()
        } else {
            let counter = match span.kind {
                SecretKind::ApiKey => &mut api_key_n,
                SecretKind::Token => &mut token_n,
                SecretKind::Secret => &mut secret_n,
            };
            let ph = loop {
                *counter += 1;
                let candidate = format!("<{}_{counter}>", span.kind.prefix());
                if !text.contains(&candidate) {
                    break candidate;
                }
            };
            vault.entries.push((ph.clone(), raw.to_owned()));
            ph
        };
        out.push_str(&placeholder);
        cursor = span.end;
    }
    out.push_str(&text[cursor..]);
    (out, vault)
}

/// Restores all surviving placeholders from `vault` into `text` verbatim and
/// reports how many vault entries were restored vs. missing.
pub fn restore(text: &str, vault: &SecretVault) -> RestoreResult {
    if vault.is_empty() {
        return RestoreResult {
            text: text.to_owned(),
            restored: 0,
            missing: 0,
        };
    }

    let mut out = String::with_capacity(text.len());
    let mut seen: HashSet<&str> = HashSet::new();
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel_end) = text[i..].find('>') {
                let end = i + rel_end + 1;
                let candidate = &text[i..end];
                if let Some(secret) = vault.get_by_placeholder(candidate) {
                    out.push_str(secret);
                    // Record the vault's owned placeholder key.
                    if let Some((key, _)) = vault.entries.iter().find(|(k, _)| k == candidate) {
                        seen.insert(key.as_str());
                    }
                    i = end;
                    continue;
                }
            }
        }
        // Copy one UTF-8 char to stay on char boundaries.
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    let restored = seen.len();
    let missing = vault.len().saturating_sub(restored);
    RestoreResult {
        text: out,
        restored,
        missing,
    }
}

/// Context is never copied back to the user. Avoid creating placeholders that
/// could cause a background credential to be inserted into the user's draft.
pub fn mask_context(text: &str) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    for span in collect_spans(text) {
        out.push_str(&text[cursor..span.start]);
        out.push_str("[redacted]");
        cursor = span.end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn collect_spans(text: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();

    // 1. PEM private key blocks / headers (highest priority, may span multiple lines).
    find_pem_keys(text, &mut spans);

    // 2. URI credentials: `://user:pass@` (redact only `user:pass`).
    find_uri_credentials(text, &mut spans);

    // 3. JWTs: `eyJ...eyJ...` (3 base64url segments).
    find_jwts(text, &mut spans);

    // 4. OpenRouter / OpenAI / Anthropic `sk-...` keys.
    find_sk_keys(text, &mut spans);

    // 5. GitHub tokens: `ghp_...`, `github_pat_...`.
    find_github_tokens(text, &mut spans);

    // 6. AWS Access Key IDs: `AKIA[0-9A-Z]{16}`.
    find_aws_keys(text, &mut spans);

    // 7. `Bearer <token>` headers (redact only `<token>`).
    find_bearer_tokens(text, &mut spans);

    // Sort by start offset, then prefer longer spans on tie, and filter overlaps.
    spans.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| b.end.cmp(&a.end)));
    let mut non_overlapping: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        if let Some(last) = non_overlapping.last() {
            if span.start < last.end {
                continue;
            }
        }
        non_overlapping.push(span);
    }
    non_overlapping
}

fn is_token_boundary(bytes: &[u8], idx: usize) -> bool {
    if idx >= bytes.len() {
        return true;
    }
    let b = bytes[idx];
    !(b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_before_boundary(bytes: &[u8], start: usize) -> bool {
    start == 0 || is_token_boundary(bytes, start - 1)
}

fn is_after_boundary(bytes: &[u8], end: usize) -> bool {
    end >= bytes.len() || is_token_boundary(bytes, end)
}

fn find_pem_keys(text: &str, out: &mut Vec<Span>) {
    let mut pos = 0;
    while let Some(rel) = text[pos..].find("-----BEGIN ") {
        let start = pos + rel;
        let rest = &text[start..];
        let Some(header_end_rel) = rest.find("-----") else {
            break;
        };
        // Find the closing `-----` of the BEGIN line.
        let after_begin = start + "-----BEGIN ".len();
        let Some(label_end_rel) = text[after_begin..].find("-----") else {
            pos = start + header_end_rel + 5;
            continue;
        };
        let label = &text[after_begin..after_begin + label_end_rel];
        let header_end = after_begin + label_end_rel + 5;
        let is_private_key = label.ends_with("PRIVATE KEY")
            && label
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ');
        if is_private_key {
            let end_marker = format!("-----END {label}-----");
            let end = if let Some(close_rel) = text[header_end..].find(&end_marker) {
                header_end + close_rel + end_marker.len()
            } else {
                // An incomplete multi-line selection can still include private key data.
                if text[header_end..]
                    .trim_start_matches([' ', '\t'])
                    .starts_with(['\n', '\r'])
                {
                    text.len()
                } else {
                    header_end
                }
            };
            out.push(Span {
                start,
                end,
                kind: SecretKind::Secret,
            });
            pos = end;
        } else {
            pos = header_end;
        }
    }
}

fn find_uri_credentials(text: &str, out: &mut Vec<Span>) {
    let mut pos = 0;
    while let Some(rel) = text[pos..].find("://") {
        let cred_start = pos + rel + 3;
        let rest = &text[cred_start..];
        // Scan until whitespace or URI delimiter that ends authority.
        let auth_len = rest
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\'' | '<' | '>' | '`')
            })
            .unwrap_or(rest.len());
        let authority = &rest[..auth_len];
        if let Some(at_rel) = authority.rfind('@') {
            let userinfo = &authority[..at_rel];
            if let Some(colon_rel) = userinfo.find(':') {
                let user = &userinfo[..colon_rel];
                let pass = &userinfo[colon_rel + 1..];
                if !user.is_empty() && !pass.is_empty() {
                    out.push(Span {
                        start: cred_start,
                        end: cred_start + at_rel,
                        kind: SecretKind::Secret,
                    });
                }
            }
        }
        pos = cred_start + auth_len;
    }
}

fn is_b64url(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn find_jwts(text: &str, out: &mut Vec<Span>) {
    let bytes = text.as_bytes();
    let mut pos = 0;
    while let Some(rel) = text[pos..].find("eyJ") {
        let start = pos + rel;
        if !is_before_boundary(bytes, start) {
            pos = start + 3;
            continue;
        }
        let s1_len = bytes[start..].iter().take_while(|&&b| is_b64url(b)).count();
        let dot1 = start + s1_len;
        if s1_len >= 8
            && bytes.get(dot1).copied() == Some(b'.')
            && text[dot1 + 1..].starts_with("eyJ")
        {
            let s2_start = dot1 + 1;
            let s2_len = bytes[s2_start..]
                .iter()
                .take_while(|&&b| is_b64url(b))
                .count();
            let dot2 = s2_start + s2_len;
            if s2_len >= 8 && bytes.get(dot2).copied() == Some(b'.') {
                let s3_start = dot2 + 1;
                let s3_len = bytes[s3_start..]
                    .iter()
                    .take_while(|&&b| is_b64url(b))
                    .count();
                let end = s3_start + s3_len;
                if s3_len >= 8 && is_after_boundary(bytes, end) {
                    out.push(Span {
                        start,
                        end,
                        kind: SecretKind::Token,
                    });
                    pos = end;
                    continue;
                }
            }
        }
        pos = start + 3;
    }
}

fn find_sk_keys(text: &str, out: &mut Vec<Span>) {
    let bytes = text.as_bytes();
    let mut pos = 0;
    while let Some(rel) = text[pos..].find("sk-") {
        let start = pos + rel;
        if !is_before_boundary(bytes, start) {
            pos = start + 3;
            continue;
        }
        let len = bytes[start..]
            .iter()
            .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            .count();
        let end = start + len;
        // Require at least 20 chars total (e.g. sk-or-v1-..., sk-proj-..., sk-ant-..., sk-...).
        if len >= 20 && is_after_boundary(bytes, end) {
            out.push(Span {
                start,
                end,
                kind: SecretKind::ApiKey,
            });
            pos = end;
            continue;
        }
        pos = start + 3;
    }
}

fn find_github_tokens(text: &str, out: &mut Vec<Span>) {
    let bytes = text.as_bytes();
    for prefix in ["github_pat_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        let mut pos = 0;
        while let Some(rel) = text[pos..].find(prefix) {
            let start = pos + rel;
            if !is_before_boundary(bytes, start) {
                pos = start + prefix.len();
                continue;
            }
            let len = bytes[start..]
                .iter()
                .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_')
                .count();
            let end = start + len;
            let body_len = len - prefix.len();
            if body_len >= 20 && is_after_boundary(bytes, end) {
                out.push(Span {
                    start,
                    end,
                    kind: SecretKind::Token,
                });
                pos = end;
                continue;
            }
            pos = start + prefix.len();
        }
    }
}

fn find_aws_keys(text: &str, out: &mut Vec<Span>) {
    let bytes = text.as_bytes();
    let mut pos = 0;
    while let Some(rel) = bytes[pos..]
        .windows(4)
        .position(|w| w == b"AKIA" || w == b"ASIA")
    {
        let start = pos + rel;
        let end = start + 20;
        if end <= bytes.len()
            && is_before_boundary(bytes, start)
            && is_after_boundary(bytes, end)
            && bytes[start + 4..end]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            out.push(Span {
                start,
                end,
                kind: SecretKind::ApiKey,
            });
            pos = end;
            continue;
        }
        pos = start + 4;
    }
}

fn is_bearer_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~' | b'+' | b'/' | b'=')
}

fn find_bearer_tokens(text: &str, out: &mut Vec<Span>) {
    let bytes = text.as_bytes();
    let mut pos = 0;
    while let Some(rel) = bytes[pos..]
        .windows(7)
        .position(|w| w[..6].eq_ignore_ascii_case(b"Bearer") && matches!(w[6], b' ' | b'\t'))
    {
        let start = pos + rel;
        if !is_before_boundary(bytes, start) {
            pos = start + 7;
            continue;
        }
        let mut tok_start = start + 7;
        while tok_start < bytes.len() && matches!(bytes[tok_start], b' ' | b'\t') {
            tok_start += 1;
        }
        let tok_len = bytes[tok_start..]
            .iter()
            .take_while(|&&b| is_bearer_token_byte(b))
            .count();
        let tok_end = tok_start + tok_len;
        if tok_len >= 16 {
            out.push(Span {
                start: tok_start,
                end: tok_end,
                kind: SecretKind::Token,
            });
            pos = tok_end;
            continue;
        }
        pos = start + 7;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_and_restores_all_canonical_credential_types() {
        let sk = "sk-or-v1-1234567890abcdef1234567890abcdef";
        let ghp = "ghp_1234567890abcdefghijklmnopqrstuvwxyz";
        let pat = "github_pat_11AAAAAA0123456789abcdef_0123456789abcdef";
        let aws = "AKIAIOSFODNN7EXAMPLE";
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        let bearer = "tok_9f8e7d6c5b4a3210fedcba98";
        let pem =
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEAtest\n-----END RSA PRIVATE KEY-----";
        let uri = "postgres://admin:s3cr3tPass@db.internal:5432/prod";

        let input = format!(
            "keys: {sk}, {aws}\ntokens: {ghp}, {pat}, {jwt}, Bearer {bearer}\nuri: {uri}\npem:\n{pem}\ndup: {sk}"
        );

        let (redacted, vault) = redact(&input);
        assert!(!redacted.contains(sk));
        assert!(!redacted.contains(ghp));
        assert!(!redacted.contains(pat));
        assert!(!redacted.contains(aws));
        assert!(!redacted.contains(jwt));
        assert!(!redacted.contains(bearer));
        assert!(!redacted.contains("MIIEowIBAAKCAQEAtest"));
        assert!(!redacted.contains("s3cr3tPass"));

        // Deterministic placeholders and duplicate reuse.
        assert!(redacted.contains("keys: <API_KEY_1>, <API_KEY_2>"));
        assert!(redacted.contains("dup: <API_KEY_1>"));
        assert!(redacted.contains("Bearer <TOKEN_4>"));
        assert!(redacted.contains("postgres://<SECRET_1>@db.internal:5432/prod"));
        assert!(redacted.contains("<SECRET_2>"));
        assert_eq!(vault.len(), 8);

        // Debug output never leaks secret values.
        let dbg = format!("{vault:?}");
        assert!(!dbg.contains(sk));
        assert!(dbg.contains("count: 8"));

        // Round-trip restore is verbatim.
        let restored = restore(&redacted, &vault);
        assert_eq!(restored.text, input);
        assert_eq!(restored.restored, 8);
        assert_eq!(restored.missing, 0);
    }

    #[test]
    fn zero_false_positives_on_prose_uuids_and_git_shas() {
        let clean = "Deploy commit a94a8fe5ccb19ba61c4c0873d391e987982fbbd3 for request 550e8400-e29b-41d4-a716-446655440000. Do not be the Bearer of bad news about ask-me-anything or https://example.com/docs.";
        let (redacted, vault) = redact(clean);
        assert_eq!(redacted, clean);
        assert!(vault.is_empty());
        let res = restore(&redacted, &vault);
        assert_eq!(res.text, clean);
        assert_eq!(res.restored, 0);
        assert_eq!(res.missing, 0);
    }

    #[test]
    fn restore_reports_missing_placeholders_without_corrupting_text() {
        let input = "Use sk-proj-abcdef1234567890abcdef1234 and AKIAIOSFODNN7EXAMPLE.";
        let (redacted, vault) = redact(input);
        assert_eq!(redacted, "Use <API_KEY_1> and <API_KEY_2>.");

        // Simulate the LLM dropping <API_KEY_2> and leaving unrelated angle brackets.
        let rewritten = "Configure <API_KEY_1> in <env> settings.";
        let res = restore(rewritten, &vault);
        assert_eq!(
            res.text,
            "Configure sk-proj-abcdef1234567890abcdef1234 in <env> settings."
        );
        assert_eq!(res.restored, 1);
        assert_eq!(res.missing, 1);
    }

    #[test]
    fn handles_partial_urls_unicode_and_literal_placeholders() {
        for text in ["https://", "url://\u{2003}📌", "a://://"] {
            assert_eq!(redact(text).0, text);
        }
        let text =
            "<API_KEY_1> ASIAIOSFODNN7EXAMPLE ghs_0123456789abcdefghij Bearer\tabcdefghijklmnop";
        let (masked, vault) = redact(text);
        assert_eq!(
            masked,
            "<API_KEY_1> <API_KEY_2> <TOKEN_1> Bearer\t<TOKEN_2>"
        );
        assert_eq!(restore(&masked, &vault).text, text);
        assert_eq!(
            redact("-----BEGIN PRIVATE KEY-----\npartial").0,
            "<SECRET_1>"
        );
    }

    #[test]
    fn redacts_truncated_pem_header() {
        let input = "Found -----BEGIN OPENSSH PRIVATE KEY----- in logs.";
        let (redacted, vault) = redact(input);
        assert_eq!(redacted, "Found <SECRET_1> in logs.");
        assert_eq!(restore(&redacted, &vault).text, input);
    }
}
