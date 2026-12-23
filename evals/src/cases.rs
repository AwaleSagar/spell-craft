//! The eval cases (`cases.jsonl`) and the deterministic checks from each case's `expect`.

use crate::prompt::{
    Clarification, DataPolicy, Gap, Mode, Profile, Request, ANSWER_LIMIT, EVIDENCE_LIMIT,
    EVIDENCE_MAX, SPELLBOOK_LIMIT,
};
use serde::{Deserialize, Serialize};
use spellcraft_core::change::Change;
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
    /// true: an evidence request (`Paste | ...`) must be listed. false: none may be listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<bool>,
    /// Expected change level between the input and the rewrite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<Change>,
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
            rejected: &[],
            data_policy: DataPolicy::NoCollection,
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
    // The app joins global, project and destination notes, each at most SPELLBOOK_LIMIT.
    if c.spellbook.chars().count() > 3 * SPELLBOOK_LIMIT + 2 {
        return Err("spellbook is longer than the app allows".into());
    }
    let evidence_count = c.clarifications.iter().filter(|cl| cl.evidence).count();
    if evidence_count > EVIDENCE_MAX {
        return Err(format!("at most {EVIDENCE_MAX} evidence answers"));
    }
    if c.clarifications.len() > 6 {
        return Err("at most 6 clarifications".into());
    }
    for cl in &c.clarifications {
        let label = cl.label.trim().chars().count();
        let empty_answer = cl.answer.trim().is_empty();
        let answer_len = if cl.evidence {
            cl.answer.chars().count()
        } else {
            cl.answer.trim().chars().count()
        };
        let limit = if cl.evidence {
            EVIDENCE_LIMIT
        } else {
            ANSWER_LIMIT
        };
        if label == 0 || label > 40 || empty_answer || answer_len > limit {
            return Err(format!(
                "clarification label must be 1-40 chars and answer 1-{limit} chars"
            ));
        }
    }
    let req = c.request();
    if c.expect.gaps == Some(true) && !req.wants_gaps() {
        return Err(
            "expect.gaps is true but this profile, mode or setting never asks for gaps".into(),
        );
    }
    if c.expect.evidence == Some(true) && !req.wants_evidence() {
        return Err(
            "expect.evidence is true but this profile, mode or setting never asks for evidence"
                .into(),
        );
    }
    if c.expect.evidence == Some(true) && c.expect.gaps == Some(false) {
        return Err("expect.evidence is true but expect.gaps is false".into());
    }
    let allows_unchanged =
        c.mode == Mode::Polish || (c.mode == Mode::Clarify && c.profile != Profile::Human);
    if c.expect.change == Some(Change::Unchanged) && !allows_unchanged {
        return Err(
            "expect.change is unchanged but this profile and mode do not allow leaving the input unchanged"
                .into(),
        );
    }
    if c.expect.change == Some(Change::Unchanged) && c.expect.shorter {
        return Err("expect.change is unchanged but expect.shorter is true".into());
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
    /// Measured edit size between the input and the rewrite.
    pub change: Change,
    /// Expected `unchanged`, got `light` or `full`.
    pub needless_rewrite: bool,
    /// Expected `full`, got `unchanged`.
    pub missed_rewrite: bool,
}

fn change_name(c: Change) -> &'static str {
    match c {
        Change::Unchanged => "unchanged",
        Change::Light => "light",
        Change::Full => "full",
    }
}

pub fn check(case: &Case, rewrite: &str, gaps: &[Gap]) -> Checks {
    let mut c = Checks {
        change: spellcraft_core::change::measure(&case.text, rewrite),
        ..Default::default()
    };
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
    let has_evidence = gaps.iter().any(|g| g.evidence);
    match case.expect.evidence {
        Some(false) if has_evidence => {
            c.failures
                .push("asked for evidence where none was expected".into());
            c.needless_gaps = true;
        }
        Some(true) if !has_evidence => {
            c.failures
                .push("did not ask for evidence where it was expected".into());
            c.missed_gaps = true;
        }
        _ => (),
    }
    if let Some(expected) = case.expect.change {
        if c.change != expected {
            c.failures.push(format!(
                "expected change {}, got {}",
                change_name(expected),
                change_name(c.change)
            ));
            match (expected, c.change) {
                (Change::Unchanged, Change::Light | Change::Full) => c.needless_rewrite = true,
                (Change::Full, Change::Unchanged) => c.missed_rewrite = true,
                _ => (),
            }
        }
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
            evidence: false,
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

    fn assert_no_model_names(cases: &[Case]) {
        for c in cases {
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
    fn cases_include_formerly_conflicting_pairs() {
        let cases = parse(FILE).expect("cases.jsonl must parse");
        for (profile, mode) in [
            (Profile::Coding, Mode::Shorten),
            (Profile::Coding, Mode::Polish),
            (Profile::Image, Mode::Spec),
            (Profile::Image, Mode::Shorten),
        ] {
            assert!(
                cases.iter().any(|c| c.profile == profile && c.mode == mode),
                "missing case for {profile:?} + {mode:?}"
            );
        }
    }

    #[test]
    fn right_size_and_evidence_files_parse_and_meet_counts() {
        let rs = parse(include_str!("../right-size.jsonl")).expect("right-size.jsonl must parse");
        assert_eq!(rs.len(), 60);
        for level in [Change::Unchanged, Change::Light, Change::Full] {
            let n = rs.iter().filter(|c| c.expect.change == Some(level)).count();
            assert_eq!(n, 20, "expected 20 {level:?} cases, got {n}");
        }
        for profile in [
            Profile::General,
            Profile::Chat,
            Profile::Coding,
            Profile::Image,
            Profile::Human,
        ] {
            assert!(
                rs.iter().any(|c| c.profile == profile),
                "right-size missing {profile:?}"
            );
        }
        assert!(rs.iter().any(|c| c.expect.language.is_some()));
        assert_no_model_names(&rs);

        let ev = parse(include_str!("../evidence.jsonl")).expect("evidence.jsonl must parse");
        assert_eq!(ev.len(), 20);
        assert_eq!(
            ev.iter()
                .filter(|c| c.expect.evidence == Some(true))
                .count(),
            12
        );
        assert_eq!(
            ev.iter()
                .filter(|c| c.expect.evidence == Some(false))
                .count(),
            8
        );
        assert!(ev.iter().all(|c| c.request().wants_evidence()));
        assert_no_model_names(&ev);
    }

    #[test]
    fn impossible_evidence_and_change_expectations_are_rejected() {
        for bad in [
            // Evidence requires coding + clarify/spec + gaps on.
            r#"{"id":"a","text":"bug","profile":"coding","mode":"clarify","gaps":false,"expect":{"evidence":true}}"#,
            r#"{"id":"a","text":"bug","profile":"coding","mode":"polish","expect":{"evidence":true}}"#,
            r#"{"id":"a","text":"bug","profile":"coding","mode":"shorten","expect":{"evidence":true}}"#,
            r#"{"id":"a","text":"bug","profile":"chat","mode":"clarify","expect":{"evidence":true}}"#,
            r#"{"id":"a","text":"bug","profile":"general","mode":"spec","expect":{"evidence":true}}"#,
            r#"{"id":"a","text":"bug","profile":"image","mode":"clarify","expect":{"evidence":true}}"#,
            r#"{"id":"a","text":"bug","profile":"human","mode":"polish","expect":{"evidence":true}}"#,
            r#"{"id":"a","text":"bug","profile":"coding","mode":"clarify","expect":{"gaps":false,"evidence":true}}"#,
            // Unchanged is rejected when mode/profile forbids leave-it-alone or conflicts with shorter.
            r#"{"id":"a","text":"x","profile":"coding","mode":"spec","expect":{"change":"unchanged"}}"#,
            r#"{"id":"a","text":"x","profile":"general","mode":"shorten","expect":{"change":"unchanged"}}"#,
            r#"{"id":"a","text":"x","profile":"human","mode":"clarify","expect":{"change":"unchanged"}}"#,
            r#"{"id":"a","text":"x","profile":"general","mode":"polish","expect":{"change":"unchanged","shorter":true}}"#,
        ] {
            assert!(parse(bad).is_err(), "expected rejection for {bad}");
        }
        assert!(parse(
            r#"{"id":"a","text":"bug","profile":"coding","mode":"spec","expect":{"evidence":true}}"#
        )
        .is_ok());
        assert!(parse(r#"{"id":"a","text":"bug","profile":"chat","mode":"clarify","expect":{"evidence":false}}"#).is_ok());
        assert!(parse(r#"{"id":"a","text":"x","profile":"human","mode":"polish","expect":{"change":"unchanged"}}"#).is_ok());
        assert!(parse(r#"{"id":"a","text":"x","profile":"coding","mode":"clarify","expect":{"change":"unchanged"}}"#).is_ok());
    }

    #[test]
    fn clarification_and_spellbook_limits_match_contract() {
        let ev_ok = "e".repeat(EVIDENCE_LIMIT);
        let ev_too_long = "e".repeat(EVIDENCE_LIMIT + 1);
        let ans_ok = "a".repeat(ANSWER_LIMIT);
        let ans_too_long = "a".repeat(ANSWER_LIMIT + 1);
        let make = |cl: &str, notes: &str| {
            format!(
                r#"{{"id":"a","text":"fix bug","profile":"coding","mode":"clarify","spellbook":"{notes}","clarifications":[{cl}]}}"#
            )
        };
        assert!(parse(&make(
            &format!(r#"{{"label":"Log","answer":"{ev_ok}","evidence":true}}"#),
            ""
        ))
        .is_ok());
        assert!(parse(&make(
            &format!(r#"{{"label":"Log","answer":"{ev_too_long}","evidence":true}}"#),
            ""
        ))
        .is_err());
        assert!(parse(&make(
            &format!(r#"{{"label":"Auth","answer":"{ans_ok}"}}"#),
            ""
        ))
        .is_ok());
        assert!(parse(&make(
            &format!(r#"{{"label":"Auth","answer":"{ans_too_long}"}}"#),
            ""
        ))
        .is_err());
        // At most EVIDENCE_MAX evidence answers.
        let three_ev = (0..=EVIDENCE_MAX)
            .map(|i| format!(r#"{{"label":"Log {i}","answer":"err","evidence":true}}"#))
            .collect::<Vec<_>>()
            .join(",");
        assert!(parse(&make(&three_ev, "")).is_err());
        // Three notes (global + project + destination) fit; one char past does not.
        let three_notes = "n".repeat(3 * SPELLBOOK_LIMIT + 2);
        let too_many_notes = "n".repeat(3 * SPELLBOOK_LIMIT + 3);
        assert!(parse(&make(r#"{"label":"Auth","answer":"ok"}"#, &three_notes)).is_ok());
        assert!(parse(&make(r#"{"label":"Auth","answer":"ok"}"#, &too_many_notes)).is_err());
    }

    #[test]
    fn checks_cover_evidence_and_change_expectations() {
        let ev_case = parse(
            r#"{"id":"a","text":"fix login bug","profile":"coding","mode":"clarify","expect":{"evidence":true}}"#,
        )
        .unwrap()
        .remove(0);
        let ev_gap = Gap {
            label: "Error log".into(),
            options: vec![],
            evidence: true,
        };
        let ordinary_gap = Gap {
            label: "Auth".into(),
            options: vec!["OAuth".into()],
            evidence: false,
        };
        assert!(check(
            &ev_case,
            "Investigate login.",
            std::slice::from_ref(&ev_gap)
        )
        .failures
        .is_empty());
        let missed = check(&ev_case, "Investigate login.", &[ordinary_gap]);
        assert!(missed.missed_gaps);
        assert_eq!(missed.failures.len(), 1);

        let mut no_ev = ev_case;
        no_ev.expect.evidence = Some(false);
        assert!(check(&no_ev, "Investigate login.", &[ev_gap]).needless_gaps);

        let unchanged_case = parse(
            r#"{"id":"u","text":"Fix the login timeout bug today.","profile":"coding","mode":"polish","expect":{"change":"unchanged"}}"#,
        )
        .unwrap()
        .remove(0);
        let ok = check(&unchanged_case, "Fix the login timeout bug today.", &[]);
        assert!(!ok.needless_rewrite && !ok.missed_rewrite);
        let light = check(&unchanged_case, "Fix the login timeout issue today.", &[]);
        assert!(light.needless_rewrite && !light.missed_rewrite);
        assert_eq!(light.change, Change::Light);

        let full_case = parse(
            r#"{"id":"f","text":"fix the login bug","profile":"coding","mode":"clarify","expect":{"change":"full"}}"#,
        )
        .unwrap()
        .remove(0);
        let missed_rw = check(&full_case, "fix the login bug", &[]);
        assert!(missed_rw.missed_rewrite && !missed_rw.needless_rewrite);
        assert_eq!(missed_rw.change, Change::Unchanged);
    }
}
