//! Deterministic post-rewrite verification against the original request.
//!
//! Pure, allocation-light checks shared by the app and the eval harness to
//! detect dropped anchors, mode violations, and disallowed gap sections.

use serde::{Deserialize, Serialize};

use crate::prompt::{Gap, Mode, Request};

/// A deterministic constraint violation found in a model rewrite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Violation {
    /// A high-signal anchor from the input disappeared from the rewrite.
    DroppedAnchor { anchor: String },
    /// `Mode::Shorten` produced output that is not strictly shorter than the input.
    NotShorter,
    /// `Mode::Polish` over-expanded the input beyond the allowed word-count ratio.
    PolishOverExpanded,
    /// Gaps were returned even though the request's mode/profile disallows them.
    DisallowedGaps,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Anchor {
    text: String,
    case_sensitive: bool,
}

const HTTP_METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const NUMBER_UNITS: &[&str] = &[
    "ms", "s", "px", "em", "rem", "kb", "mb", "gb", "tb", "hz", "khz", "mhz", "ghz", "k", "m", "b",
];

/// Conservatively extracts high-signal anchors from `input`:
/// - inline backtick code spans (`` `code` ``)
/// - double-quoted literals (`"literal"`)
/// - HTTP method + path pairs (`POST /api/v1/users`) and URLs (`https://...`)
/// - `#`-prefixed IDs (`#123`, `#PR-42`) and 3+ digit numbers / status codes (`404`, `5000`)
///
/// Designed to avoid false positives on ordinary prose.
pub fn extract_anchors(input: &str) -> Vec<String> {
    extract_anchors_typed(input)
        .into_iter()
        .map(|a| a.text)
        .collect()
}

/// Checks `rewrite` and `gaps` against `req` and returns all deterministic violations.
pub fn verify(req: &Request, rewrite: &str, gaps: &[Gap]) -> Vec<Violation> {
    let mut violations = Vec::new();
    let rewrite_lower = rewrite.to_lowercase();

    for anchor in extract_anchors_typed(req.text) {
        let present = if anchor.case_sensitive {
            rewrite.contains(&anchor.text)
        } else {
            rewrite_lower.contains(&anchor.text.to_lowercase())
        };
        if !present {
            violations.push(Violation::DroppedAnchor {
                anchor: anchor.text,
            });
        }
    }

    let in_trimmed = req.text.trim();
    let out_trimmed = rewrite.trim();

    if req.mode == Mode::Shorten
        && !in_trimmed.is_empty()
        && out_trimmed.chars().count() >= in_trimmed.chars().count()
    {
        violations.push(Violation::NotShorter);
    }

    if req.mode == Mode::Polish {
        let in_words = count_words(in_trimmed);
        let out_words = count_words(out_trimmed);
        if in_words >= 12 && out_words * 2 > in_words * 3 {
            violations.push(Violation::PolishOverExpanded);
        }
    }

    if !gaps.is_empty() && !req.wants_gaps() {
        violations.push(Violation::DisallowedGaps);
    }

    violations
}

fn count_words(s: &str) -> usize {
    s.split_whitespace().count()
}

fn overlaps(occupied: &[(usize, usize)], start: usize, end: usize) -> bool {
    occupied.iter().any(|&(s, e)| start < e && end > s)
}

fn push_unique(out: &mut Vec<Anchor>, anchor: Anchor) {
    let dup = out.iter().any(|existing| {
        if anchor.case_sensitive && existing.case_sensitive {
            existing.text == anchor.text
        } else {
            existing.text.eq_ignore_ascii_case(&anchor.text)
        }
    });
    if !dup {
        out.push(anchor);
    }
}

fn extract_anchors_typed(input: &str) -> Vec<Anchor> {
    let mut found: Vec<(usize, Anchor)> = Vec::new();
    let mut occupied: Vec<(usize, usize)> = Vec::new();

    // 1. Inline backtick code spans (exact match). Skip fenced ``` blocks.
    extract_backticks(input, &mut found, &mut occupied);

    // 2. Double-quoted literals (case-insensitive match).
    extract_double_quoted(input, &mut found, &mut occupied);

    // 3. URLs (http:// or https://, case-insensitive match).
    extract_urls(input, &mut found, &mut occupied);

    // 4. HTTP method + path (e.g. POST /api/v1/users, case-insensitive match).
    extract_http_routes(input, &mut found, &mut occupied);

    // 5. #-prefixed IDs (e.g. #42, #1234, #PR-99, exact match).
    extract_hash_ids(input, &mut found, &mut occupied);

    // 6. 3+ digit numbers / status codes (exact match).
    extract_numbers(input, &mut found, &mut occupied);

    found.sort_by_key(|(pos, _)| *pos);
    let mut result = Vec::with_capacity(found.len());
    for (_, anchor) in found {
        push_unique(&mut result, anchor);
    }
    result
}

fn extract_backticks(
    input: &str,
    found: &mut Vec<(usize, Anchor)>,
    occupied: &mut Vec<(usize, usize)>,
) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            // Skip fenced code blocks (``` ... ```).
            if bytes[i..].starts_with(b"```") {
                if let Some(close) = input[i + 3..].find("```") {
                    let end = i + 3 + close + 3;
                    occupied.push((i, end));
                    i = end;
                    continue;
                }
                i += 3;
                continue;
            }
            // Single inline backtick span on the same line.
            if let Some(rel_end) = input[i + 1..].find(['`', '\n']) {
                let end_idx = i + 1 + rel_end;
                if bytes[end_idx] == b'`' {
                    let inner = input[i + 1..end_idx].trim();
                    if !inner.is_empty() && inner.chars().count() <= 120 {
                        found.push((
                            i,
                            Anchor {
                                text: inner.to_owned(),
                                case_sensitive: true,
                            },
                        ));
                        occupied.push((i, end_idx + 1));
                    }
                    i = end_idx + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn extract_double_quoted(
    input: &str,
    found: &mut Vec<(usize, Anchor)>,
    occupied: &mut Vec<(usize, usize)>,
) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' && !overlaps(occupied, i, i + 1) {
            if let Some(rel_end) = input[i + 1..].find(['"', '\n']) {
                let end_idx = i + 1 + rel_end;
                if bytes[end_idx] == b'"' && !overlaps(occupied, i, end_idx + 1) {
                    let inner = input[i + 1..end_idx].trim();
                    let char_len = inner.chars().count();
                    if (2..=80).contains(&char_len) && inner.chars().any(|c| c.is_alphanumeric()) {
                        found.push((
                            i,
                            Anchor {
                                text: inner.to_owned(),
                                case_sensitive: false,
                            },
                        ));
                        occupied.push((i, end_idx + 1));
                    }
                    i = end_idx + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn extract_urls(input: &str, found: &mut Vec<(usize, Anchor)>, occupied: &mut Vec<(usize, usize)>) {
    let mut search_from = 0;
    while search_from < input.len() {
        let rest = &input[search_from..];
        let next_http = rest.find("http://");
        let next_https = rest.find("https://");
        let rel = match (next_http, next_https) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        let start = search_from + rel;
        let tail = &input[start..];
        let raw_len = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
            .unwrap_or(tail.len());
        let raw = &tail[..raw_len];
        let trimmed = raw.trim_end_matches(|c: char| {
            matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}')
        });
        let end = start + trimmed.len();
        let scheme_len = if trimmed.starts_with("https://") {
            8
        } else {
            7
        };
        if trimmed.len() > scheme_len && !overlaps(occupied, start, end) {
            found.push((
                start,
                Anchor {
                    text: trimmed.to_owned(),
                    case_sensitive: false,
                },
            ));
            occupied.push((start, end));
        }
        search_from = start + raw_len.max(1);
    }
}

fn extract_http_routes(
    input: &str,
    found: &mut Vec<(usize, Anchor)>,
    occupied: &mut Vec<(usize, usize)>,
) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Must start at a word boundary.
        let at_start = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if at_start {
            if let Some(&method) = HTTP_METHODS.iter().find(|&&m| {
                bytes[i..].starts_with(m.as_bytes())
                    && bytes.get(i + m.len()).copied() == Some(b' ')
            }) {
                let after_method = i + method.len();
                let ws_len = input[after_method..]
                    .bytes()
                    .take_while(|&b| b == b' ')
                    .count();
                let path_start = after_method + ws_len;
                if bytes.get(path_start).copied() == Some(b'/') {
                    let path_tail = &input[path_start..];
                    let raw_len = path_tail
                        .find(|c: char| {
                            c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`')
                        })
                        .unwrap_or(path_tail.len());
                    let path = path_tail[..raw_len].trim_end_matches(|c: char| {
                        matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}')
                    });
                    let end = path_start + path.len();
                    if path.len() >= 2 && !overlaps(occupied, i, end) {
                        found.push((
                            i,
                            Anchor {
                                text: format!("{method} {path}"),
                                case_sensitive: false,
                            },
                        ));
                        occupied.push((i, end));
                        i = end;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
}

fn extract_hash_ids(
    input: &str,
    found: &mut Vec<(usize, Anchor)>,
    occupied: &mut Vec<(usize, usize)>,
) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let valid_prev = i == 0
                || bytes[i - 1].is_ascii_whitespace()
                || matches!(bytes[i - 1], b'(' | b'[' | b'{' | b',' | b':');
            if valid_prev {
                let rest = &input[i + 1..];
                let token_len = rest
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
                    .count();
                let token = &rest[..token_len];
                let end = i + 1 + token_len;
                // Require at least one digit so markdown headings or `#general` aren't flagged.
                if !token.is_empty()
                    && token.bytes().any(|b| b.is_ascii_digit())
                    && !overlaps(occupied, i, end)
                {
                    found.push((
                        i,
                        Anchor {
                            text: input[i..end].to_owned(),
                            case_sensitive: true,
                        },
                    ));
                    occupied.push((i, end));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn extract_numbers(
    input: &str,
    found: &mut Vec<(usize, Anchor)>,
    occupied: &mut Vec<(usize, usize)>,
) {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let end = i;
            let len = end - start;
            if len < 3 || overlaps(occupied, start, end) {
                continue;
            }
            let valid_left = start == 0
                || (!bytes[start - 1].is_ascii_alphanumeric() && bytes[start - 1] != b'_');
            let valid_right = if end == bytes.len()
                || (!bytes[end].is_ascii_alphanumeric() && bytes[end] != b'_')
            {
                true
            } else {
                // Allow well-known unit suffixes like `500ms` or `1024kb`.
                let suffix_len = bytes[end..]
                    .iter()
                    .take_while(|b| b.is_ascii_alphabetic())
                    .count();
                let after_suffix = end + suffix_len;
                let suffix_bounded = after_suffix == bytes.len()
                    || (!bytes[after_suffix].is_ascii_alphanumeric()
                        && bytes[after_suffix] != b'_');
                let suffix = &input[end..after_suffix];
                suffix_bounded && NUMBER_UNITS.iter().any(|u| u.eq_ignore_ascii_case(suffix))
            };
            if valid_left && valid_right {
                found.push((
                    start,
                    Anchor {
                        text: input[start..end].to_owned(),
                        case_sensitive: true,
                    },
                ));
                occupied.push((start, end));
            }
        } else {
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompt::Profile;

    #[test]
    fn scans_routes_next_to_multibyte_text() {
        assert_eq!(
            extract_anchors("🔎 Résumé GET /東京 404"),
            ["GET /東京", "404"]
        );
    }

    #[test]
    fn extracts_high_signal_anchors_without_prose_false_positives() {
        let prose = "Please make this email sound warmer and clearer for my teammate on Friday.";
        assert!(extract_anchors(prose).is_empty());

        let rich = r#"Fix `handle_checkout` when POST /api/v1/orders returns 503 for issue #421 at https://status.example.com/v2 with "payment timeout" after 3000ms."#;
        let anchors = extract_anchors(rich);
        assert_eq!(
            anchors,
            vec![
                "handle_checkout",
                "POST /api/v1/orders",
                "503",
                "#421",
                "https://status.example.com/v2",
                "payment timeout",
                "3000",
            ]
        );
    }

    #[test]
    fn skips_markdown_headings_and_alphanumeric_hex_tokens() {
        let text = "# Overview\nCheck commit a94a8fe51234 and #general channel in v2.";
        assert!(extract_anchors(text).is_empty());
    }

    #[test]
    fn verify_detects_dropped_anchors_with_appropriate_case_sensitivity() {
        let req = Request::new("Fix `myFunc` on GET /api/v1/items returning 404.");
        // Exact code + number + case-insensitive route passes.
        assert!(verify(
            &req,
            "Investigate `myFunc` when get /api/v1/items returns 404.",
            &[]
        )
        .is_empty());

        // Changing code casing fails.
        let v = verify(
            &req,
            "Investigate `myfunc` when GET /api/v1/items returns 404.",
            &[],
        );
        assert_eq!(
            v,
            vec![Violation::DroppedAnchor {
                anchor: "myFunc".into()
            }]
        );

        // Dropping status code fails.
        let v = verify(&req, "Investigate `myFunc` on GET /api/v1/items.", &[]);
        assert_eq!(
            v,
            vec![Violation::DroppedAnchor {
                anchor: "404".into()
            }]
        );
    }

    #[test]
    fn verify_enforces_shorten_and_polish_bounds_and_disallowed_gaps() {
        let shorten_req = Request {
            mode: Mode::Shorten,
            ..Request::new("Please shorten this verbose sentence right now.")
        };
        assert_eq!(
            verify(
                &shorten_req,
                "Please shorten this verbose sentence right now, thanks!",
                &[]
            ),
            vec![Violation::NotShorter]
        );
        assert!(verify(&shorten_req, "Shorten this sentence.", &[]).is_empty());

        let polish_input = "We should probably meet tomorrow morning so that we can review the quarterly roadmap together before sending it out.";
        let polish_req = Request {
            mode: Mode::Polish,
            ..Request::new(polish_input)
        };
        // 19 words -> 1.5x is 28.5, so 29+ words triggers PolishOverExpanded.
        let bloated = "We should definitely schedule a comprehensive meeting tomorrow morning so that our entire team can thoroughly review and align on every single detail of the quarterly product roadmap together before we finally distribute it out to stakeholders.";
        assert_eq!(
            verify(&polish_req, bloated, &[]),
            vec![Violation::PolishOverExpanded]
        );
        assert!(verify(&polish_req, polish_input, &[]).is_empty());

        // Short inputs (< 12 words) are exempt from PolishOverExpanded.
        let short_polish = Request {
            mode: Mode::Polish,
            ..Request::new("fix the checkout flow soon")
        };
        assert!(verify(
            &short_polish,
            "Please fix the checkout flow as soon as you have a chance.",
            &[]
        )
        .is_empty());

        // DisallowedGaps when mode/profile doesn't allow gaps.
        let gap = vec![Gap {
            label: "Tone".into(),
            options: vec!["formal".into(), "casual".into()],
            evidence: false,
        }];
        let human_req = Request {
            profile: Profile::Human,
            mode: Mode::Polish,
            gaps: true,
            ..Request::new("hi team")
        };
        assert_eq!(
            verify(&human_req, "Hi team,", &gap),
            vec![Violation::DisallowedGaps]
        );

        let clarify_gaps_req = Request {
            mode: Mode::Clarify,
            gaps: true,
            ..Request::new("write a post")
        };
        assert!(verify(&clarify_gaps_req, "Write a post.", &gap).is_empty());
    }

    #[test]
    fn violation_serializes_with_snake_case_tag() {
        let v = Violation::DroppedAnchor {
            anchor: "404".into(),
        };
        let json = serde_json::to_value(&v).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "dropped_anchor", "anchor": "404"})
        );
        let v2 = Violation::NotShorter;
        assert_eq!(
            serde_json::to_value(&v2).unwrap(),
            serde_json::json!({"kind": "not_shorter"})
        );
    }
}
