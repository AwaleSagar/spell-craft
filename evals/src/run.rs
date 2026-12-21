//! Runs cases against a `Backend`: rewrite, split gaps, model-free checks, judge.

use crate::budget::Budget;
use crate::cases::{self, Case};
use crate::judge;
use crate::net::{Backend, CallError};
use crate::prompt::{self, Gap, Mode, Profile};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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
pub struct CaseResult {
    pub id: String,
    pub profile: Profile,
    pub mode: Mode,
    pub status: Status,
    /// The raw model output, including any gaps block.
    pub output: String,
    /// The rewrite the app would show (`split_gaps`).
    pub rewrite: String,
    pub gaps: Vec<Gap>,
    pub latency_ms: Option<u64>,
    pub first_token_ms: Option<u64>,
    pub provider: Option<String>,
    pub rewrite_cost: Option<f64>,
    pub judge_cost: Option<f64>,
    pub score: Option<u8>,
    /// Judge flags merged with model-free check flags.
    pub flags: BTreeSet<String>,
    pub reason: String,
    /// Model-free check failures from the case's `expect`.
    pub checks: Vec<String>,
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
        match (self.rewrite_cost, self.judge_cost) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        }
    }
}

pub struct Config {
    pub model: String,
    pub judge: String,
}

/// Exactly what the app sends, plus OpenRouter usage accounting so cost can be recorded.
pub fn rewrite_payload(model: &str, case: &Case) -> Value {
    let mut p = prompt::payload(model, &case.request());
    p["usage"] = serde_json::json!({"include": true});
    p
}

pub fn run_case(backend: &dyn Backend, case: &Case, cfg: &Config) -> CaseResult {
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
    let (rewrite, gaps) = prompt::split_gaps(&out.text);
    r.output = out.text;
    r.rewrite = rewrite;
    r.gaps = gaps;

    let checks = cases::check(case, &r.rewrite, &r.gaps);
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
}
