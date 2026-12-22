//! The eval cases (`cases.jsonl`) and the deterministic checks from each case's `expect`.

use crate::prompt::{Clarification, Gap, Mode, Profile, Request, SPELLBOOK_LIMIT};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub id: String,
    pub text: String,
    pub profile: Profile,
    pub mode: Mode,
    /// Global and per-profile notes, already joined, as the app sends them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub spellbook: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clarifications: Vec<Clarification>,
    /// The "Clarifying questions" setting. Defaults to on, like the app.
    #[serde(default = "on")]
    pub gaps: bool,
    #[serde(default, skip_serializing_if = "Expect::is_empty")]
    pub expect: Expect,
    /// What the case tests. Shown to the judge as the test intent.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

fn on() -> bool {
    true
}

/// Optional expectations. Checked without a model, except `language`, which is a hint to the judge.
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    /// true: open questions must be listed. false: none may be listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gaps: Option<bool>,
    /// Substrings the rewrite must contain (case-insensitive).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
    /// Words the rewrite must not contain (case-insensitive, whole words).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<String>,
    /// The rewrite must have fewer characters than the input.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shorter: bool,
    /// The language the rewrite should be in, e.g. "Spanish".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

impl Expect {
    fn is_empty(&self) -> bool {
        self == &Expect::default()
    }
}

impl Case {
    /// The same request the app builds for this input and these settings.
    pub fn request(&self) -> Request<'_> {
        Request {
            text: &self.text,
            profile: self.profile,
            mode: self.mode,
            spellbook: &self.spellbook,
            clarifications: &self.clarifications,
            gaps: self.gaps,
            retry: None,
            reasoning_effort: crate::prompt::default_reasoning_effort(self.mode),
        }
    }
}

/// Parses JSON Lines. Blank lines are skipped. Every case is validated.
pub fn parse(src: &str) -> Result<Vec<Case>, String> {
    let mut cases = Vec::new();
    let mut ids = HashSet::new();
    for (n, line) in src.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let case: Case = serde_json::from_str(line).map_err(|e| format!("line {}: {e}", n + 1))?;
        validate(&case).map_err(|e| format!("line {} ({}): {e}", n + 1, case.id))?;
        if !ids.insert(case.id.clone()) {
            return Err(format!("line {}: duplicate id {}", n + 1, case.id));
        }
        cases.push(case);
    }
    if cases.is_empty() {
        return Err("no cases".into());
    }
    Ok(cases)
}

fn validate(c: &Case) -> Result<(), String> {
    if c.id.trim().is_empty() || c.id.contains(',') || c.id.contains(char::is_whitespace) {
        return Err("id must be non-empty, without spaces or commas".into());
    }
    if c.text.trim().is_empty() {
        return Err("text is empty".into());
    }
    // The app joins a global note and a per-profile note, each at most SPELLBOOK_LIMIT.
    if c.spellbook.chars().count() > 2 * SPELLBOOK_LIMIT + 1 {
        return Err("spellbook is longer than the app allows".into());
    }
    if c.clarifications.len() > 6 {
        return Err("at most 6 clarifications".into());
    }
    for cl in &c.clarifications {
        let label = cl.label.trim().chars().count();
        let answer = cl.answer.trim().chars().count();
        if label == 0 || label > 40 || answer == 0 || answer > 200 {
            return Err("clarification label must be 1-40 chars and answer 1-200 chars".into());
        }
    }
    if c.expect.gaps == Some(true) && !c.request().wants_gaps() {
        return Err(
            "expect.gaps is true but this profile, mode or setting never asks for gaps".into(),
        );
    }
    Ok(())
}

/// Keeps the cases named in `only`, in file order. Unknown ids are an error.
pub fn select(cases: Vec<Case>, only: &[String]) -> Result<Vec<Case>, String> {
    if only.is_empty() {
        return Ok(cases);
    }
    let known: HashSet<&str> = cases.iter().map(|c| c.id.as_str()).collect();
    let unknown: Vec<&str> = only
        .iter()
        .map(String::as_str)
        .filter(|id| !known.contains(id))
        .collect();
    if !unknown.is_empty() {
        return Err(format!("unknown case id: {}", unknown.join(", ")));
    }
    Ok(cases.into_iter().filter(|c| only.contains(&c.id)).collect())
}

/// Results of the model-free checks for one rewrite.
#[derive(Debug, Default, PartialEq)]
pub struct Checks {
    /// Human-readable failures, e.g. `missing "422"`.
    pub failures: Vec<String>,
    pub needless_gaps: bool,
    pub missed_gaps: bool,
    /// `shorter` failed.
    pub ignored_mode: bool,
    /// An `avoid` word appeared.
    pub invented_specifics: bool,
}

pub fn check(case: &Case, rewrite: &str, gaps: &[Gap]) -> Checks {
    let mut c = Checks::default();
    let lower = rewrite.to_lowercase();
    for k in &case.expect.keep {
        if !lower.contains(&k.to_lowercase()) {
            c.failures.push(format!("missing \"{k}\""));
        }
    }
    for a in &case.expect.avoid {
        if contains_word(&lower, &a.to_lowercase()) {
            c.failures.push(format!("contains \"{a}\""));
            c.invented_specifics = true;
        }
    }
    if case.expect.shorter && rewrite.chars().count() >= case.text.trim().chars().count() {
        c.failures.push("not shorter than the input".into());
        c.ignored_mode = true;
    }
    match case.expect.gaps {
        Some(false) if !gaps.is_empty() => {
            c.failures.push(format!(
                "{} open question(s) where none were expected",
                gaps.len()
            ));
            c.needless_gaps = true;
        }
        Some(true) if gaps.is_empty() => {
            c.failures
                .push("no open questions where some were expected".into());
            c.missed_gaps = true;
        }
        _ => (),
    }
    c
}

fn contains_word(haystack: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let edge = |ch: Option<char>| ch.is_none_or(|ch| !ch.is_alphanumeric());
    haystack.match_indices(word).any(|(i, _)| {
        edge(haystack[..i].chars().next_back()) && edge(haystack[i + word.len()..].chars().next())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = include_str!("../cases.jsonl");

    #[test]
    fn the_case_file_parses_and_every_case_is_valid() {
        let cases = parse(FILE).expect("cases.jsonl must parse");
        assert!(
            cases.len() >= 45,
            "expected the merged suite, got {}",
            cases.len()
        );
        for c in &cases {
            // Profile and mode round-trip through the app's own enums.
            let v = serde_json::to_value(c).unwrap();
            assert!(matches!(
                v["profile"].as_str(),
                Some("general" | "chat" | "coding" | "image" | "human")
            ));
            assert!(matches!(
                v["mode"].as_str(),
                Some("polish" | "clarify" | "spec" | "shorten")
            ));
            let p = crate::prompt::payload("m", &c.request());
            assert_eq!(p["messages"][1]["content"], c.text.as_str());
        }
        let count = |pre: &str| cases.iter().filter(|c| c.id.starts_with(pre)).count();
        assert_eq!(count("vague-"), 16);
        assert_eq!(count("cmp-"), 15);
        for mode in [Mode::Polish, Mode::Clarify, Mode::Spec, Mode::Shorten] {
            assert!(cases.iter().any(|c| c.mode == mode), "{mode:?} has no case");
        }
        for profile in [
            Profile::General,
            Profile::Chat,
            Profile::Coding,
            Profile::Image,
            Profile::Human,
        ] {
            assert!(
                cases.iter().any(|c| c.profile == profile),
                "{profile:?} has no case"
            );
        }
        assert!(cases.iter().any(|c| c.expect.gaps == Some(true)));
        assert!(cases
            .iter()
            .any(|c| c.expect.gaps == Some(false) && c.request().wants_gaps()));
        assert!(cases.iter().filter(|c| !c.spellbook.is_empty()).count() >= 2);
        // Notes reach the judge, so they must not name models or vendors.
        for c in &cases {
            let note = c.note.to_lowercase();
            for name in [
                "deepseek",
                "claude",
                "gpt",
                "gemini",
                "mistral",
                "qwen",
                "haiku",
                "luna",
                "anthropic",
                "openai",
            ] {
                assert!(!note.contains(name), "{} note names {name}", c.id);
            }
        }
    }

    #[test]
    fn invalid_cases_are_rejected() {
        let ok = r#"{"id":"a","text":"x","profile":"chat","mode":"spec"}"#;
        assert!(parse(ok).unwrap()[0].gaps);
        assert!(parse(r#"{"id":"a","text":"x","profile":"robot","mode":"spec"}"#).is_err());
        assert!(parse(r#"{"id":"a","text":"x","profile":"chat","mode":"louder"}"#).is_err());
        assert!(parse(r#"{"id":"a","text":"x","profile":"chat"}"#).is_err());
        assert!(parse(
            r#"{"id":"a","text":"x","profile":"chat","mode":"spec","expect":{"gap":true}}"#
        )
        .is_err());
        assert!(parse(&format!("{ok}\n\n{ok}"))
            .unwrap_err()
            .contains("duplicate"));
        assert!(parse(r#"{"id":"a b","text":"x","profile":"chat","mode":"spec"}"#).is_err());
        assert!(parse(
            r#"{"id":"a","text":"x","profile":"human","mode":"polish","expect":{"gaps":true}}"#
        )
        .is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn select_keeps_file_order_and_rejects_unknown_ids() {
        let cases = parse("{\"id\":\"a\",\"text\":\"x\",\"profile\":\"chat\",\"mode\":\"spec\"}\n{\"id\":\"b\",\"text\":\"y\",\"profile\":\"chat\",\"mode\":\"spec\"}").unwrap();
        let picked = select(cases.clone(), &["b".into(), "a".into()]).unwrap();
        assert_eq!(
            picked.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert!(select(cases, &["zzz".into()]).unwrap_err().contains("zzz"));
    }

    #[test]
    fn checks_cover_keep_avoid_shorter_and_gaps() {
        let mut c = parse(r#"{"id":"a","text":"keep the JSON the same please","profile":"coding","mode":"clarify","expect":{"keep":["json","422"],"avoid":["rust"],"shorter":true,"gaps":false}}"#).unwrap().remove(0);
        let gap = Gap {
            label: "Stack".into(),
            options: vec!["Rust".into()],
        };
        let r = check(
            &c,
            "Keep the JSON exactly the same, and crusty bits.",
            &[gap],
        );
        assert_eq!(r.failures.len(), 3, "{:?}", r.failures);
        assert!(r.needless_gaps && r.ignored_mode && !r.invented_specifics && !r.missed_gaps);
        let r = check(&c, "JSON 422, Rust.", &[]);
        assert!(r.invented_specifics && !r.ignored_mode && !r.needless_gaps);
        c.expect.gaps = Some(true);
        assert!(check(&c, "json 422", &[]).missed_gaps);
        assert!(contains_word("use aws.", "aws") && !contains_word("paws", "aws"));
    }
}
