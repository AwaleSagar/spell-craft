//! Runs cases against a `Backend`: rewrite, split gaps, model-free checks, judge.

use crate::budget::Budget;
use crate::cases::{self, Case};
use crate::judge::{self, PairwiseWinner};
use crate::net::{Backend, CallError};
use crate::prompt::{self, Clarification, Gap, Mode, Profile};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use spellcraft_core::change::Change;
use spellcraft_core::compose;
use spellcraft_core::verify::{self, Violation};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Rewritten and judged.
    #[default]
    Ok,
    /// The rewrite call failed. Scored 0, like a timeout in the earlier tests.
    Error,
    /// The rewrite worked but the judge failed. Not scored.
    Unjudged,
    /// Not run: the budget would have been exceeded.
    Skipped,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Turn2Result {
    pub label: String,
    pub answer: String,
    pub rewrite: String,
    pub gaps: Vec<Gap>,
    pub answer_integrated: bool,
    pub repeated_gap: bool,
    pub passed: bool,
    pub cost: Option<f64>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DownstreamOutcome {
    Win,
    Loss,
    Tie,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct DownstreamResult {
    pub ab_winner: Option<PairwiseWinner>,
    pub ba_winner: Option<PairwiseWinner>,
    pub outcome: Option<DownstreamOutcome>,
    /// Position-debiased rewrite win score in [0.0, 1.0]:
    /// 1.0 = rewrite wins both orders, 0.5 = tie or pure position bias, 0.0 = raw wins both.
    pub score: Option<f64>,
    pub cost: Option<f64>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct CaseResult {
    pub id: String,
    pub profile: Profile,
    pub mode: Mode,
    pub status: Status,
    /// The raw model output, including any gaps block.
    pub output: String,
    /// The rewrite the app would show (`split_reply`), without attached evidence.
    pub rewrite: String,
    pub gaps: Vec<Gap>,
    /// Assumptions listed by `split_reply`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
    /// Measured edit size between input and rewrite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<Change>,
    /// Character count of the rewrite (excluding any gaps block or attached evidence).
    #[serde(default)]
    pub output_chars: usize,
    /// True when the case expected `unchanged` but the rewrite was `light` or `full`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needless_rewrite: bool,
    /// True when the case expected `full` but the rewrite was `unchanged`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missed_rewrite: bool,
    pub latency_ms: Option<u64>,
    pub first_token_ms: Option<u64>,
    pub provider: Option<String>,
    pub rewrite_cost: Option<f64>,
    pub judge_cost: Option<f64>,
    pub score: Option<u8>,
    /// Scores across trials when `--trials N` is used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trial_scores: Vec<u8>,
    /// Mean score across scored trials.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_score: Option<f64>,
    /// True when a case flipped between score 2 and <2 across trials.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flaky: bool,
    /// Judge flags merged with model-free check flags.
    pub flags: BTreeSet<String>,
    pub reason: String,
    /// Model-free check failures from the case's `expect`.
    pub checks: Vec<String>,
    /// Deterministic violations reported by `spellcraft_core::verify`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verify_violations: Vec<Violation>,
    /// Optional 2-turn clarification loop result (`--simulate-gaps`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn2: Option<Turn2Result>,
    /// Optional position-debiased downstream win-rate result (`--downstream`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downstream: Option<DownstreamResult>,
    pub error: Option<String>,
}

impl CaseResult {
    fn new(case: &Case, status: Status) -> Self {
        CaseResult {
            id: case.id.clone(),
            profile: case.profile,
            mode: case.mode,
            status,
            ..Default::default()
        }
    }
    pub fn cost(&self) -> Option<f64> {
        let parts = [
            self.rewrite_cost,
            self.judge_cost,
            self.turn2.as_ref().and_then(|t| t.cost),
            self.downstream.as_ref().and_then(|d| d.cost),
        ];
        if parts.iter().all(Option::is_none) {
            None
        } else {
            Some(parts.into_iter().flatten().sum())
        }
    }
}

pub struct Config {
    pub model: String,
    pub judge: String,
    pub trials: usize,
    pub simulate_gaps: bool,
    pub downstream: Option<String>,
}

/// Exactly what the app sends, plus OpenRouter usage accounting so cost can be recorded.
pub fn rewrite_payload(model: &str, case: &Case) -> Value {
    let mut p = prompt::payload(model, &case.request());
    p["usage"] = serde_json::json!({"include": true});
    p
}

/// Non-streamed completion sent to the downstream model for raw vs. rewrite evaluation.
pub fn downstream_payload(model: &str, prompt_text: &str) -> Value {
    serde_json::json!({
        "model": model,
        "stream": false,
        "max_tokens": 1500,
        "usage": {"include": true},
        "messages": [
            {"role": "user", "content": prompt_text},
        ],
    })
}

fn add_opt_cost(acc: &mut Option<f64>, next: Option<f64>) {
    if let Some(c) = next {
        *acc = Some(acc.unwrap_or(0.0) + c);
    }
}

fn run_single_trial(backend: &dyn Backend, case: &Case, cfg: &Config) -> CaseResult {
    let mut r = CaseResult::new(case, Status::Ok);
    let out = match backend.complete(&rewrite_payload(&cfg.model, case)) {
        Ok(out) => out,
        Err(CallError { message, cost }) => {
            r.status = Status::Error;
            r.rewrite_cost = cost;
            r.score = Some(0);
            r.error = Some(message);
            return r;
        }
    };
    r.rewrite_cost = out.cost;
    r.latency_ms = Some(out.latency_ms);
    r.first_token_ms = out.first_token_ms;
    r.provider = out.provider;
    let reply = prompt::split_reply(&out.text);
    r.output = out.text;
    r.rewrite = reply.text;
    r.gaps = reply.gaps;
    r.assumptions = reply.assumptions;
    r.output_chars = r.rewrite.chars().count();

    let req = case.request();
    r.verify_violations = verify::verify(&req, &r.rewrite, &r.gaps);

    let checks = cases::check(case, &r.rewrite, &r.gaps);
    r.change = Some(checks.change);
    r.needless_rewrite = checks.needless_rewrite;
    r.missed_rewrite = checks.missed_rewrite;
    r.checks = checks.failures;
    for (on, flag) in [
        (checks.needless_gaps, "needless_gaps"),
        (checks.missed_gaps, "missed_gaps"),
        (checks.ignored_mode, "ignored_mode"),
        (checks.invented_specifics, "invented_specifics"),
    ] {
        if on {
            r.flags.insert(flag.into());
        }
    }

    match backend.complete(&judge::payload(&cfg.judge, case, &r.rewrite, &r.gaps)) {
        Ok(reply) => {
            r.judge_cost = reply.cost;
            match judge::parse(&reply.text) {
                Ok(v) => {
                    r.score = Some(v.score);
                    r.reason = v.reason;
                    for f in v.flags {
                        // Missed gaps only count where the case says gaps are expected.
                        if f == "missed_gaps" && case.expect.gaps != Some(true) {
                            continue;
                        }
                        r.flags.insert(f);
                    }
                }
                Err(e) => {
                    r.status = Status::Unjudged;
                    r.error = Some(e);
                }
            }
        }
        Err(CallError { message, cost }) => {
            r.judge_cost = cost;
            r.status = Status::Unjudged;
            r.error = Some(format!("judge: {message}"));
        }
    }
    r
}

fn run_turn2(backend: &dyn Backend, case: &Case, cfg: &Config, gap: &Gap) -> Turn2Result {
    let answer = gap.options[0].clone();
    let mut turn2_case = case.clone();
    turn2_case.clarifications.push(Clarification {
        label: gap.label.clone(),
        answer: answer.clone(),
        evidence: false,
    });
    match backend.complete(&rewrite_payload(&cfg.model, &turn2_case)) {
        Ok(out) => {
            let reply = prompt::split_reply(&out.text);
            let rewrite = reply.text;
            let gaps = reply.gaps;
            let answer_trimmed = answer.trim().to_lowercase();
            let answer_integrated =
                !answer_trimmed.is_empty() && rewrite.to_lowercase().contains(&answer_trimmed);
            let repeated_gap = gaps
                .iter()
                .any(|g| g.label.trim().eq_ignore_ascii_case(gap.label.trim()));
            let passed = answer_integrated && !repeated_gap;
            Turn2Result {
                label: gap.label.clone(),
                answer,
                rewrite,
                gaps,
                answer_integrated,
                repeated_gap,
                passed,
                cost: out.cost,
                error: None,
            }
        }
        Err(CallError { message, cost }) => Turn2Result {
            label: gap.label.clone(),
            answer,
            cost,
            error: Some(message),
            ..Default::default()
        },
    }
}

fn run_downstream(
    backend: &dyn Backend,
    downstream_model: &str,
    judge_model: &str,
    original_prompt: &str,
    rewrite: &str,
) -> DownstreamResult {
    let mut res = DownstreamResult::default();
    let raw_out = match backend.complete(&downstream_payload(downstream_model, original_prompt)) {
        Ok(c) => {
            add_opt_cost(&mut res.cost, c.cost);
            c.text
        }
        Err(CallError { message, cost }) => {
            add_opt_cost(&mut res.cost, cost);
            res.error = Some(format!("downstream raw: {message}"));
            return res;
        }
    };
    let rewrite_out = match backend.complete(&downstream_payload(downstream_model, rewrite)) {
        Ok(c) => {
            add_opt_cost(&mut res.cost, c.cost);
            c.text
        }
        Err(CallError { message, cost }) => {
            add_opt_cost(&mut res.cost, cost);
            res.error = Some(format!("downstream rewrite: {message}"));
            return res;
        }
    };
    // Order AB: (A = raw, B = rewrite)
    let ab = match backend.complete(&judge::pairwise_payload(
        judge_model,
        original_prompt,
        &raw_out,
        &rewrite_out,
    )) {
        Ok(c) => {
            add_opt_cost(&mut res.cost, c.cost);
            match judge::parse_pairwise(&c.text) {
                Ok(v) => v.winner,
                Err(e) => {
                    res.error = Some(format!("pairwise AB: {e}"));
                    return res;
                }
            }
        }
        Err(CallError { message, cost }) => {
            add_opt_cost(&mut res.cost, cost);
            res.error = Some(format!("pairwise AB: {message}"));
            return res;
        }
    };
    // Order BA: (A = rewrite, B = raw)
    let ba = match backend.complete(&judge::pairwise_payload(
        judge_model,
        original_prompt,
        &rewrite_out,
        &raw_out,
    )) {
        Ok(c) => {
            add_opt_cost(&mut res.cost, c.cost);
            match judge::parse_pairwise(&c.text) {
                Ok(v) => v.winner,
                Err(e) => {
                    res.error = Some(format!("pairwise BA: {e}"));
                    return res;
                }
            }
        }
        Err(CallError { message, cost }) => {
            add_opt_cost(&mut res.cost, cost);
            res.error = Some(format!("pairwise BA: {message}"));
            return res;
        }
    };

    let score_ab = match ab {
        PairwiseWinner::B => 1.0,
        PairwiseWinner::Tie => 0.5,
        PairwiseWinner::A => 0.0,
    };
    let score_ba = match ba {
        PairwiseWinner::A => 1.0,
        PairwiseWinner::Tie => 0.5,
        PairwiseWinner::B => 0.0,
    };
    let score = (score_ab + score_ba) / 2.0;
    let outcome = if score > 0.5 {
        DownstreamOutcome::Win
    } else if score < 0.5 {
        DownstreamOutcome::Loss
    } else {
        DownstreamOutcome::Tie
    };
    res.ab_winner = Some(ab);
    res.ba_winner = Some(ba);
    res.score = Some(score);
    res.outcome = Some(outcome);
    res
}

pub fn run_case(backend: &dyn Backend, case: &Case, cfg: &Config) -> CaseResult {
    let trials = cfg.trials.max(1);
    let mut r = if trials == 1 {
        let mut single = run_single_trial(backend, case, cfg);
        if let Some(s) = single.score {
            single.trial_scores = vec![s];
            single.mean_score = Some(f64::from(s));
        }
        single
    } else {
        let mut all = Vec::with_capacity(trials);
        for _ in 0..trials {
            all.push(run_single_trial(backend, case, cfg));
        }
        // Pick the first non-Error trial as the primary representative, else the first trial.
        let primary_idx = all
            .iter()
            .position(|t| t.status != Status::Error)
            .unwrap_or(0);
        let mut agg = all[primary_idx].clone();
        agg.rewrite_cost = None;
        agg.judge_cost = None;
        agg.flags.clear();
        agg.verify_violations.clear();
        let mut scores = Vec::new();
        let mut any_ok = false;
        let mut any_unjudged = false;
        for t in &all {
            add_opt_cost(&mut agg.rewrite_cost, t.rewrite_cost);
            add_opt_cost(&mut agg.judge_cost, t.judge_cost);
            if let Some(s) = t.score {
                scores.push(s);
            }
            for f in &t.flags {
                agg.flags.insert(f.clone());
            }
            for v in &t.verify_violations {
                if !agg.verify_violations.contains(v) {
                    agg.verify_violations.push(v.clone());
                }
            }
            agg.needless_rewrite |= t.needless_rewrite;
            agg.missed_rewrite |= t.missed_rewrite;
            match t.status {
                Status::Ok => any_ok = true,
                Status::Unjudged => any_unjudged = true,
                Status::Error | Status::Skipped => (),
            }
        }
        agg.status = if any_ok {
            Status::Ok
        } else if any_unjudged {
            Status::Unjudged
        } else {
            Status::Error
        };
        if !scores.is_empty() {
            let mean = scores.iter().map(|&s| f64::from(s)).sum::<f64>() / scores.len() as f64;
            agg.mean_score = Some(mean);
            agg.score = Some(mean.round() as u8);
            agg.flaky = scores.contains(&2) && scores.iter().any(|&s| s < 2);
            agg.trial_scores = scores;
        }
        agg
    };

    if cfg.simulate_gaps && case.expect.gaps == Some(true) && r.status != Status::Error {
        if let Some(gap) = r.gaps.iter().find(|g| !g.options.is_empty()).cloned() {
            r.turn2 = Some(run_turn2(backend, case, cfg, &gap));
        }
    }

    if let Some(downstream_model) = cfg.downstream.as_deref() {
        if matches!(
            case.profile,
            Profile::General | Profile::Chat | Profile::Coding
        ) && r.status != Status::Error
            && !r.rewrite.trim().is_empty()
        {
            let attached = compose::attach(&r.rewrite, &case.clarifications);
            r.downstream = Some(run_downstream(
                backend,
                downstream_model,
                &cfg.judge,
                &case.text,
                &attached,
            ));
        }
    }

    r
}

/// Runs cases on `concurrency` threads. A case starts only if `estimates[i]` fits in the budget.
/// Results keep the case order. `progress` is called after each case.
pub fn run_all(
    backend: &dyn Backend,
    cases: &[Case],
    estimates: &[f64],
    cfg: &Config,
    budget: &Mutex<Budget>,
    concurrency: usize,
    progress: &(dyn Fn(&CaseResult, &Budget) + Sync),
) -> Vec<CaseResult> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<CaseResult>>> = Mutex::new(vec![None; cases.len()]);
    std::thread::scope(|s| {
        for _ in 0..concurrency.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(case) = cases.get(i) else { break };
                let estimate = estimates
                    .get(i)
                    .copied()
                    .unwrap_or(crate::budget::FALLBACK_CASE_ESTIMATE);
                let held = budget.lock().unwrap().try_reserve(estimate);
                let result = match held {
                    None => CaseResult::new(case, Status::Skipped),
                    Some(held) => {
                        let r = run_case(backend, case, cfg);
                        budget.lock().unwrap().settle(held, estimate, r.cost());
                        r
                    }
                };
                progress(&result, &budget.lock().unwrap());
                results.lock().unwrap()[i] = Some(result);
            });
        }
    });
    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("every case has a result"))
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::net::Completion;

    /// Answers rewrites with `rewrite` and judge calls with `verdict`, each costing `cost`.
    pub struct Fake {
        pub rewrite: Result<String, String>,
        pub verdict: String,
        pub cost: f64,
        pub calls: AtomicUsize,
    }

    impl Fake {
        pub fn new(rewrite: &str, verdict: &str, cost: f64) -> Self {
            Fake {
                rewrite: Ok(rewrite.into()),
                verdict: verdict.into(),
                cost,
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl Backend for Fake {
        fn complete(&self, body: &Value) -> Result<Completion, CallError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let judging = body["stream"] == false;
            if !judging {
                assert_eq!(body["usage"]["include"], true);
            }
            let text = if judging {
                Ok(self.verdict.clone())
            } else {
                self.rewrite.clone()
            };
            text.map(|text| Completion {
                text,
                cost: Some(self.cost),
                latency_ms: 100,
                ..Default::default()
            })
            .map_err(|m| CallError {
                message: m,
                cost: Some(self.cost),
            })
        }
    }

    fn case(json: &str) -> Case {
        cases::parse(json).unwrap().remove(0)
    }

    fn cfg() -> Config {
        Config {
            model: "m".into(),
            judge: "j".into(),
            trials: 1,
            simulate_gaps: false,
            downstream: None,
        }
    }

    #[test]
    fn the_rewrite_request_is_the_apps_payload_plus_usage() {
        let c = case(
            r#"{"id":"a","text":"fix it","profile":"coding","mode":"spec","spellbook":"Go."}"#,
        );
        let mut p = rewrite_payload("m", &c);
        assert_eq!(
            p.as_object_mut().unwrap().remove("usage"),
            Some(serde_json::json!({"include": true}))
        );
        assert_eq!(p, prompt::payload("m", &c.request()));
    }

    #[test]
    fn a_case_records_rewrite_gaps_checks_and_verdict() {
        let c = case(
            r#"{"id":"a","text":"add login","profile":"coding","mode":"clarify","expect":{"gaps":false,"keep":["login"]}}"#,
        );
        let fake = Fake::new(
            "Add login.\n<<<GAPS>>>\nAuth | email | OAuth",
            r#"{"score":1,"flags":{"needless_gaps":true,"missed_gaps":true},"reason":"Asks needlessly."}"#,
            0.001,
        );
        let r = run_case(&fake, &c, &cfg());
        assert_eq!(r.status, Status::Ok);
        assert_eq!(r.rewrite, "Add login.");
        assert_eq!(r.gaps.len(), 1);
        assert_eq!(r.score, Some(1));
        // missed_gaps is dropped: this case does not expect gaps.
        assert_eq!(r.flags.iter().collect::<Vec<_>>(), ["needless_gaps"]);
        assert_eq!(r.checks.len(), 1);
        assert_eq!(r.cost(), Some(0.002));
        assert_eq!(r.latency_ms, Some(100));
    }

    #[test]
    fn failures_are_recorded_not_fatal() {
        let c = case(r#"{"id":"a","text":"x","profile":"chat","mode":"clarify"}"#);
        let mut fake = Fake::new("X.", "garbage", 0.001);
        let r = run_case(&fake, &c, &cfg());
        assert_eq!((r.status, r.score), (Status::Unjudged, None));
        fake.rewrite = Err("HTTP 500".into());
        let r = run_case(&fake, &c, &cfg());
        assert_eq!(
            (r.status, r.score, r.judge_cost),
            (Status::Error, Some(0), None)
        );
        assert_eq!(r.error.as_deref(), Some("HTTP 500"));
    }

    #[test]
    fn run_all_stops_at_the_budget_and_keeps_order() {
        let src: String = (0..10).map(|i| format!("{{\"id\":\"c{i}\",\"text\":\"x\",\"profile\":\"chat\",\"mode\":\"clarify\"}}\n")).collect();
        let cases = cases::parse(&src).unwrap();
        // Each case costs 0.02 (two calls of 0.01); estimates say 0.02; cap 0.11 fits five.
        let fake = Fake::new("X.", r#"{"score":2}"#, 0.01);
        let budget = Mutex::new(Budget::new(0.11));
        let results = run_all(&fake, &cases, &[0.02; 10], &cfg(), &budget, 1, &|_, _| {});
        assert_eq!(
            results.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            (0..10).map(|i| format!("c{i}")).collect::<Vec<_>>()
        );
        let ran = results.iter().filter(|r| r.status == Status::Ok).count();
        assert_eq!(ran, 5);
        assert!(results[5..].iter().all(|r| r.status == Status::Skipped));
        let b = budget.lock().unwrap();
        assert!(b.spent <= b.limit && (b.spent - 0.10).abs() < 1e-9);
        assert_eq!(fake.calls.load(Ordering::SeqCst), 10);

        // With several threads, reservations still keep spending under the cap.
        let fake = Fake::new("X.", r#"{"score":2}"#, 0.01);
        let budget = Mutex::new(Budget::new(0.11));
        let results = run_all(&fake, &cases, &[0.02; 10], &cfg(), &budget, 4, &|_, _| {});
        assert_eq!(results.iter().filter(|r| r.status == Status::Ok).count(), 5);
        assert!(budget.lock().unwrap().spent <= 0.11);
    }

    type Handler = dyn Fn(&Value) -> Result<Completion, CallError> + Sync;

    /// Scripted backend that dispatches by call type (rewrite, judge, downstream, pairwise)
    /// using per-kind reply queues or handlers.
    struct ScriptedBackend {
        handler: Box<Handler>,
        calls: AtomicUsize,
    }

    impl ScriptedBackend {
        fn new(f: impl Fn(&Value) -> Result<Completion, CallError> + Sync + 'static) -> Self {
            ScriptedBackend {
                handler: Box::new(f),
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl Backend for ScriptedBackend {
        fn complete(&self, body: &Value) -> Result<Completion, CallError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            (self.handler)(body)
        }
    }

    #[test]
    fn verify_violations_are_recorded_on_case_results_and_summarized() {
        let c = case(
            r#"{"id":"anchor-drop","text":"Fix `myFunc` returning 404 on GET /api/v1/items.","profile":"coding","mode":"clarify"}"#,
        );
        // Drops `myFunc` and `404` anchors.
        let fake = Fake::new("Investigate GET /api/v1/items.", r#"{"score":1}"#, 0.001);
        let r = run_case(&fake, &c, &cfg());
        assert_eq!(
            r.verify_violations,
            vec![
                Violation::DroppedAnchor {
                    anchor: "myFunc".into()
                },
                Violation::DroppedAnchor {
                    anchor: "404".into()
                },
            ]
        );
        let summary = crate::report::summarize(std::slice::from_ref(&r));
        assert_eq!(summary.verify_violations, 2);
        assert_eq!(summary.verify_violation_cases, 1);
        assert_eq!(summary.verify_violation_rate, Some(1.0));
        let md = crate::report::markdown(&crate::report::Run {
            summary,
            results: vec![r],
            ..Default::default()
        });
        assert!(md.contains("2 verify violations (100% of cases)"));
        assert!(md.contains("verify: dropped_anchor(myFunc)"));
    }

    #[test]
    fn multi_trial_counts_flakiness_and_enforces_strict_budget_cap() {
        let cases = cases::parse(
            "{\"id\":\"flaky\",\"text\":\"fix it\",\"profile\":\"chat\",\"mode\":\"clarify\"}\n\
             {\"id\":\"stable\",\"text\":\"fix it\",\"profile\":\"chat\",\"mode\":\"clarify\"}\n\
             {\"id\":\"overbudget\",\"text\":\"fix it\",\"profile\":\"chat\",\"mode\":\"clarify\"}",
        )
        .unwrap();

        let judge_idx = AtomicUsize::new(0);
        // Trial scores:
        // Case 0 ("flaky"):  [2, 1, 2] -> flaky = true, mean = 5/3
        // Case 1 ("stable"): [2, 2, 2] -> flaky = false, mean = 2.0
        let scores = [2u8, 1, 2, 2, 2, 2];
        let backend = ScriptedBackend::new(move |body| {
            let is_rewrite = body["stream"] == true;
            let text = if is_rewrite {
                "Clear rewrite.".to_owned()
            } else {
                let idx = judge_idx.fetch_add(1, Ordering::SeqCst);
                let sc = scores.get(idx).copied().unwrap_or(2);
                format!(r#"{{"score":{sc}}}"#)
            };
            Ok(Completion {
                text,
                cost: Some(0.01),
                latency_ms: 50,
                ..Default::default()
            })
        });

        let mut c = cfg();
        c.trials = 3;
        // 3 trials * 2 calls * $0.01 = $0.06 per case. Budget $0.13 fits 2 cases ($0.12), skips 3rd.
        let estimates = vec![0.06; 3];
        let budget = Mutex::new(Budget::new(0.13));
        let results = run_all(&backend, &cases, &estimates, &c, &budget, 1, &|_, _| {});

        assert_eq!(results[0].status, Status::Ok);
        assert_eq!(results[0].trial_scores, vec![2, 1, 2]);
        assert!(results[0].flaky);
        assert!((results[0].mean_score.unwrap() - (5.0 / 3.0)).abs() < 1e-9);

        assert_eq!(results[1].status, Status::Ok);
        assert_eq!(results[1].trial_scores, vec![2, 2, 2]);
        assert!(!results[1].flaky);
        assert!((results[1].mean_score.unwrap() - 2.0).abs() < 1e-9);

        assert_eq!(results[2].status, Status::Skipped);

        let b = budget.lock().unwrap();
        assert!(b.spent <= b.limit + 1e-12);
        assert!((b.spent - 0.12).abs() < 1e-9);

        let summary = crate::report::summarize(&results);
        assert_eq!(summary.flaky_cases, 1);
        assert!((summary.mean_score.unwrap() - ((5.0 / 3.0 + 2.0) / 2.0)).abs() < 1e-9);
        assert_eq!(summary.skipped, 1);

        let md = crate::report::markdown(&crate::report::Run {
            trials: 3,
            summary,
            results,
            ..Default::default()
        });
        assert!(md.contains("Trials: 3"));
        assert!(md.contains("flaky cases: 1"));
    }

    #[test]
    fn simulate_gaps_runs_turn2_and_detects_repeated_gaps() {
        let cases = cases::parse(
            "{\"id\":\"pass-t2\",\"text\":\"add auth\",\"profile\":\"coding\",\"mode\":\"clarify\",\"expect\":{\"gaps\":true}}\n\
             {\"id\":\"repeat-gap\",\"text\":\"add cache\",\"profile\":\"coding\",\"mode\":\"clarify\",\"expect\":{\"gaps\":true}}\n\
             {\"id\":\"no-gaps-expected\",\"text\":\"fix typo\",\"profile\":\"coding\",\"mode\":\"clarify\",\"expect\":{\"gaps\":false}}",
        )
        .unwrap();

        let backend = ScriptedBackend::new(|body| {
            if body["stream"] == false {
                return Ok(Completion {
                    text: r#"{"score":2}"#.into(),
                    cost: Some(0.001),
                    ..Default::default()
                });
            }
            let sys = body["messages"][0]["content"].as_str().unwrap_or("");
            let user = body["messages"][1]["content"].as_str().unwrap_or("");
            let has_clarification = sys.contains("<clarifications>");
            let text = if user == "add auth" {
                if !has_clarification {
                    "Add authentication.\n<<<GAPS>>>\nAuth method | OAuth | Email".into()
                } else {
                    // Integrates "OAuth" and does NOT repeat "Auth method".
                    assert!(sys.contains("Auth method: OAuth"));
                    "Add OAuth authentication to the service.".into()
                }
            } else if user == "add cache" {
                if !has_clarification {
                    "Add caching.\n<<<GAPS>>>\nBackend | Redis | Memcached".into()
                } else {
                    // Integrates "Redis" but repeats the same gap label "Backend"!
                    "Add Redis caching.\n<<<GAPS>>>\nBackend | Redis | Memcached".into()
                }
            } else {
                "Fix the typo.".into()
            };
            Ok(Completion {
                text,
                cost: Some(0.002),
                ..Default::default()
            })
        });

        let mut c = cfg();
        c.simulate_gaps = true;
        let r0 = run_case(&backend, &cases[0], &c);
        let t2_0 = r0.turn2.as_ref().expect("pass-t2 should run Turn 2");
        assert!(t2_0.answer_integrated);
        assert!(!t2_0.repeated_gap);
        assert!(t2_0.passed);
        assert_eq!(t2_0.label, "Auth method");
        assert_eq!(t2_0.answer, "OAuth");

        let r1 = run_case(&backend, &cases[1], &c);
        let t2_1 = r1.turn2.as_ref().expect("repeat-gap should run Turn 2");
        assert!(t2_1.answer_integrated);
        assert!(t2_1.repeated_gap);
        assert!(!t2_1.passed);

        let r2 = run_case(&backend, &cases[2], &c);
        assert!(r2.turn2.is_none());

        let summary = crate::report::summarize(&[r0.clone(), r1.clone(), r2.clone()]);
        assert_eq!(summary.turn2_total, 2);
        assert_eq!(summary.turn2_passed, 1);
        assert_eq!(summary.turn2_pass_rate, Some(0.5));

        let md = crate::report::markdown(&crate::report::Run {
            summary,
            results: vec![r0, r1, r2],
            ..Default::default()
        });
        assert!(md.contains("Turn-2 clarification pass rate: 1/2 (50%)"));
    }

    #[test]
    fn downstream_swapped_order_cancels_position_bias() {
        let coding = case(r#"{"id":"code","text":"fix bug","profile":"coding","mode":"clarify"}"#);
        let image = case(r#"{"id":"img","text":"red cat","profile":"image","mode":"clarify"}"#);

        // 1. Pure position-biased judge: ALWAYS picks "A" regardless of content.
        let biased = ScriptedBackend::new(|body| {
            if body["stream"] == true {
                return Ok(Completion {
                    text: "Fix the checkout bug with unit tests.".into(),
                    cost: Some(0.001),
                    ..Default::default()
                });
            }
            if body["model"] == "ds-model" {
                let prompt = body["messages"][0]["content"].as_str().unwrap_or("");
                return Ok(Completion {
                    text: format!("Downstream answer for: {prompt}"),
                    cost: Some(0.002),
                    ..Default::default()
                });
            }
            let sys = body["messages"][0]["content"].as_str().unwrap_or("");
            if sys.contains("Response A and Response B") {
                return Ok(Completion {
                    text: r#"{"winner":"A","reason":"Always picks first."}"#.into(),
                    cost: Some(0.001),
                    ..Default::default()
                });
            }
            Ok(Completion {
                text: r#"{"score":2}"#.into(),
                cost: Some(0.001),
                ..Default::default()
            })
        });

        let mut c = cfg();
        c.downstream = Some("ds-model".into());

        let r_biased = run_case(&biased, &coding, &c);
        let ds = r_biased
            .downstream
            .as_ref()
            .expect("coding profile runs downstream");
        assert_eq!(ds.ab_winner, Some(PairwiseWinner::A));
        assert_eq!(ds.ba_winner, Some(PairwiseWinner::A));
        assert_eq!(ds.outcome, Some(DownstreamOutcome::Tie));
        assert_eq!(ds.score, Some(0.5));

        // Image profile is NOT a text-output profile, so downstream is skipped.
        let r_img = run_case(&biased, &image, &c);
        assert!(r_img.downstream.is_none());

        // 2. Genuine rewrite win: picks whichever response came from the rewrite.
        let genuine = ScriptedBackend::new(|body| {
            if body["stream"] == true {
                return Ok(Completion {
                    text: "BETTER_REWRITE".into(),
                    cost: Some(0.001),
                    ..Default::default()
                });
            }
            if body["model"] == "ds-model" {
                let prompt = body["messages"][0]["content"].as_str().unwrap_or("");
                return Ok(Completion {
                    text: format!("ANS({prompt})"),
                    cost: Some(0.002),
                    ..Default::default()
                });
            }
            let sys = body["messages"][0]["content"].as_str().unwrap_or("");
            if sys.contains("Response A and Response B") {
                let user = body["messages"][1]["content"].as_str().unwrap_or("");
                let a_section = user
                    .split("<response_a>")
                    .nth(1)
                    .and_then(|s| s.split("</response_a>").next())
                    .unwrap_or("");
                let winner = if a_section.contains("BETTER_REWRITE") {
                    "A"
                } else {
                    "B"
                };
                return Ok(Completion {
                    text: format!(
                        r#"{{"winner":"{winner}","reason":"Rewrite answer is better."}}"#
                    ),
                    cost: Some(0.001),
                    ..Default::default()
                });
            }
            Ok(Completion {
                text: r#"{"score":2}"#.into(),
                cost: Some(0.001),
                ..Default::default()
            })
        });

        let r_win = run_case(&genuine, &coding, &c);
        let ds_win = r_win.downstream.as_ref().unwrap();
        assert_eq!(ds_win.ab_winner, Some(PairwiseWinner::B));
        assert_eq!(ds_win.ba_winner, Some(PairwiseWinner::A));
        assert_eq!(ds_win.outcome, Some(DownstreamOutcome::Win));
        assert_eq!(ds_win.score, Some(1.0));

        let summary = crate::report::summarize(&[r_biased.clone(), r_win.clone()]);
        assert_eq!(summary.downstream_evaluated, 2);
        assert_eq!(summary.downstream_wins, 1);
        assert_eq!(summary.downstream_ties, 1);
        assert_eq!(summary.downstream_losses, 0);
        assert_eq!(summary.downstream_win_rate, Some(0.75));

        let md = crate::report::markdown(&crate::report::Run {
            summary,
            results: vec![r_biased, r_win],
            ..Default::default()
        });
        assert!(md.contains("Downstream win rate: 75% (1W / 1T / 0L over 2 cases)"));
    }

    #[test]
    fn split_reply_assumptions_and_downstream_attached_evidence() {
        let ev_text = "line 1\n  indented\n```rs\nfn main() {}\n```";
        let c = case(&format!(
            r#"{{"id":"ev-ds","text":"fix the crash","profile":"coding","mode":"clarify","clarifications":[{{"label":"Crash log","answer":{},"evidence":true}}]}}"#,
            serde_json::to_string(ev_text).unwrap()
        ));
        let seen_ds = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_ds_clone = std::sync::Arc::clone(&seen_ds);
        let backend = ScriptedBackend::new(move |body| {
            if body["stream"] == true {
                return Ok(Completion {
                    text: "Fix the crash described in the attached log.\n<<<GAPS>>>\nAssumed | Keep existing API shape"
                        .into(),
                    cost: Some(0.001),
                    ..Default::default()
                });
            }
            if body["model"] == "ds-model" {
                let prompt = body["messages"][0]["content"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned();
                seen_ds_clone.lock().unwrap().push(prompt);
                return Ok(Completion {
                    text: "Downstream reply".into(),
                    cost: Some(0.001),
                    ..Default::default()
                });
            }
            let sys = body["messages"][0]["content"].as_str().unwrap_or("");
            if sys.contains("Response A and Response B") {
                return Ok(Completion {
                    text: r#"{"winner":"tie","reason":"Equal."}"#.into(),
                    cost: Some(0.001),
                    ..Default::default()
                });
            }
            Ok(Completion {
                text: r#"{"score":2}"#.into(),
                cost: Some(0.001),
                ..Default::default()
            })
        });
        let mut c_cfg = cfg();
        c_cfg.downstream = Some("ds-model".into());
        let r = run_case(&backend, &c, &c_cfg);
        assert_eq!(r.rewrite, "Fix the crash described in the attached log.");
        assert_eq!(r.output_chars, r.rewrite.chars().count());
        assert_eq!(r.assumptions, vec!["Keep existing API shape"]);
        assert_eq!(r.change, Some(Change::Full));
        let expected_attached = compose::attach(&r.rewrite, &c.clarifications);
        let seen = seen_ds.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0], "fix the crash");
        assert_eq!(seen[1], expected_attached);
        assert!(seen[1].contains("Crash log"));
        assert!(r.downstream.is_some());
    }
}
