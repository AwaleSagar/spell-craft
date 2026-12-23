//! Aggregation, the saved JSON run, the Markdown summary and baseline diffs.

use crate::judge::FLAGS;
use crate::run::{CaseResult, DownstreamOutcome, Status};
use serde::{Deserialize, Serialize};
use spellcraft_core::verify::Violation;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Group {
    pub cases: usize,
    /// Cases with a score (judged, or failed rewrites scored 0).
    pub scored: usize,
    pub score: u32,
    /// 2 × scored.
    pub max: u32,
}

impl Group {
    fn add(&mut self, r: &CaseResult) {
        self.cases += 1;
        if let Some(s) = r.score {
            self.scored += 1;
            self.score += u32::from(s);
            self.max += 2;
        }
    }
    pub fn percent(&self) -> Option<f64> {
        (self.max > 0).then(|| 100.0 * f64::from(self.score) / f64::from(self.max))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Summary {
    pub total: Group,
    pub by_profile: BTreeMap<String, Group>,
    pub by_mode: BTreeMap<String, Group>,
    /// Count of cases with each failure flag (every flag listed, zeros included).
    pub flags: BTreeMap<String, usize>,
    /// Cases with at least one model-free check failure.
    pub check_failures: usize,
    /// Total deterministic verifier violations across evaluated cases.
    pub verify_violations: usize,
    /// Number of evaluated cases with at least one deterministic verifier violation.
    pub verify_violation_cases: usize,
    /// Fraction of evaluated cases with at least one deterministic verifier violation.
    pub verify_violation_rate: Option<f64>,
    /// Mean score across scored cases (uses per-case `mean_score` when multi-trial).
    pub mean_score: Option<f64>,
    /// Cases that flipped between score 2 and <2 across trials.
    pub flaky_cases: usize,
    /// Number of cases that executed Turn-2 clarification simulation.
    pub turn2_total: usize,
    /// Number of Turn-2 simulations that integrated the answer without repeating the gap.
    pub turn2_passed: usize,
    /// Turn-2 clarification pass rate (`turn2_passed / turn2_total`).
    pub turn2_pass_rate: Option<f64>,
    /// Number of cases with completed position-debiased downstream evaluations.
    pub downstream_evaluated: usize,
    pub downstream_wins: usize,
    pub downstream_ties: usize,
    pub downstream_losses: usize,
    /// Position-debiased downstream win rate in [0.0, 1.0].
    pub downstream_win_rate: Option<f64>,
    /// Count of cases where `expect.change` was `unchanged` and output was `light` or `full`.
    pub needless_rewrites: usize,
    /// Count of cases where `expect.change` was `full` and output was `unchanged`.
    pub missed_rewrites: usize,
    /// Sum of rewrite character counts across evaluated cases (excluding gaps/attachments).
    pub total_output_chars: usize,
    /// Mean rewrite character count across evaluated cases.
    pub mean_output_chars: Option<f64>,
    /// Median rewrite character count across evaluated cases.
    pub median_output_chars: Option<u64>,
    pub errors: usize,
    pub unjudged: usize,
    pub skipped: usize,
    pub rewrite_cost: f64,
    pub judge_cost: f64,
    pub extra_cost: f64,
    pub cost: f64,
    pub median_latency_ms: Option<u64>,
    pub median_first_token_ms: Option<u64>,
}

fn name<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn median(mut v: Vec<u64>) -> Option<u64> {
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2
    })
}

pub fn summarize(results: &[CaseResult]) -> Summary {
    let mut s = Summary {
        flags: FLAGS.iter().map(|f| (f.to_string(), 0)).collect(),
        ..Default::default()
    };
    let mut evaluated_rewrites = 0usize;
    let mut mean_score_sum = 0.0f64;
    let mut mean_score_count = 0usize;
    let mut downstream_score_sum = 0.0f64;

    for r in results {
        match r.status {
            Status::Skipped => {
                s.skipped += 1;
                continue;
            }
            Status::Error => s.errors += 1,
            Status::Unjudged => {
                s.unjudged += 1;
                evaluated_rewrites += 1;
            }
            Status::Ok => {
                evaluated_rewrites += 1;
            }
        }
        s.total.add(r);
        s.by_profile.entry(name(&r.profile)).or_default().add(r);
        s.by_mode.entry(name(&r.mode)).or_default().add(r);
        for f in &r.flags {
            *s.flags.entry(f.clone()).or_default() += 1;
        }
        if !r.checks.is_empty() {
            s.check_failures += 1;
        }
        if !r.verify_violations.is_empty() {
            s.verify_violations += r.verify_violations.len();
            s.verify_violation_cases += 1;
        }
        if let Some(m) = r.mean_score.or_else(|| r.score.map(f64::from)) {
            mean_score_sum += m;
            mean_score_count += 1;
        }
        if r.flaky {
            s.flaky_cases += 1;
        }
        if let Some(t2) = &r.turn2 {
            s.turn2_total += 1;
            if t2.passed {
                s.turn2_passed += 1;
            }
            s.extra_cost += t2.cost.unwrap_or(0.0);
        }
        if let Some(ds) = &r.downstream {
            s.extra_cost += ds.cost.unwrap_or(0.0);
            if let Some(score) = ds.score {
                s.downstream_evaluated += 1;
                downstream_score_sum += score;
                match ds.outcome {
                    Some(DownstreamOutcome::Win) => s.downstream_wins += 1,
                    Some(DownstreamOutcome::Loss) => s.downstream_losses += 1,
                    Some(DownstreamOutcome::Tie) | None => s.downstream_ties += 1,
                }
            }
        }
        if r.status != Status::Error {
            if r.needless_rewrite {
                s.needless_rewrites += 1;
            }
            if r.missed_rewrite {
                s.missed_rewrites += 1;
            }
            s.total_output_chars += r.output_chars;
        }
        s.rewrite_cost += r.rewrite_cost.unwrap_or(0.0);
        s.judge_cost += r.judge_cost.unwrap_or(0.0);
    }
    s.verify_violation_rate = (evaluated_rewrites > 0)
        .then(|| s.verify_violation_cases as f64 / evaluated_rewrites as f64);
    s.mean_score = (mean_score_count > 0).then(|| mean_score_sum / mean_score_count as f64);
    s.turn2_pass_rate = (s.turn2_total > 0).then(|| s.turn2_passed as f64 / s.turn2_total as f64);
    s.downstream_win_rate =
        (s.downstream_evaluated > 0).then(|| downstream_score_sum / s.downstream_evaluated as f64);
    s.mean_output_chars =
        (evaluated_rewrites > 0).then(|| s.total_output_chars as f64 / evaluated_rewrites as f64);
    s.cost = s.rewrite_cost + s.judge_cost + s.extra_cost;
    let ok = || {
        results
            .iter()
            .filter(|r| matches!(r.status, Status::Ok | Status::Unjudged))
    };
    s.median_output_chars = median(ok().map(|r| r.output_chars as u64).collect());
    s.median_latency_ms = median(ok().filter_map(|r| r.latency_ms).collect());
    s.median_first_token_ms = median(ok().filter_map(|r| r.first_token_ms).collect());
    s
}

/// One saved run (`--out`), also the format `--baseline` reads.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Run {
    pub version: u32,
    pub created: String,
    pub rewrite_model: String,
    pub judge_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downstream_model: Option<String>,
    #[serde(default = "default_trials")]
    pub trials: usize,
    pub cases_file: String,
    pub budget: f64,
    /// Hash of every selected case's request. Changes whenever the system prompt or a case changes.
    pub prompt_fingerprint: String,
    pub summary: Summary,
    pub results: Vec<CaseResult>,
}

fn default_trials() -> usize {
    1
}

fn pct(g: &Group) -> String {
    g.percent().map_or("–".into(), |p| format!("{p:.0}%"))
}

fn ms(v: Option<u64>) -> String {
    v.map_or("–".into(), |v| format!("{:.2} s", v as f64 / 1000.0))
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

fn format_violation(v: &Violation) -> String {
    match v {
        Violation::DroppedAnchor { anchor } => format!("dropped_anchor({anchor})"),
        Violation::NotShorter => "not_shorter".into(),
        Violation::PolishOverExpanded => "polish_over_expanded".into(),
        Violation::DisallowedGaps => "disallowed_gaps".into(),
    }
}

pub fn markdown(run: &Run) -> String {
    let s = &run.summary;
    let mut o = String::new();
    let _ = writeln!(o, "# Spellcraft eval · {}\n", run.created);
    let _ = writeln!(
        o,
        "Rewrite model `{}` · judge `{}` · prompt `{}`\n",
        run.rewrite_model, run.judge_model, run.prompt_fingerprint
    );
    let verify_rate = s
        .verify_violation_rate
        .map_or("–".into(), |r| format!("{:.0}%", r * 100.0));
    let _ = writeln!(
        o,
        "**Score {}/{} ({})** over {} scored cases · {} errors · {} unjudged · {} skipped (budget) · {} with check failures · {} verify violations ({} of cases)\n",
        s.total.score,
        s.total.max,
        pct(&s.total),
        s.total.scored,
        s.errors,
        s.unjudged,
        s.skipped,
        s.check_failures,
        s.verify_violations,
        verify_rate
    );
    let mean_len = s
        .mean_output_chars
        .map_or("–".into(), |m| format!("{m:.0} chars"));
    let med_len = s
        .median_output_chars
        .map_or("–".into(), |m| format!("{m} chars"));
    let _ = writeln!(
        o,
        "Output length: mean {mean_len} · median {med_len} · total {} chars · {} needless rewrites · {} missed rewrites\n",
        s.total_output_chars, s.needless_rewrites, s.missed_rewrites
    );
    if run.trials > 1 || s.flaky_cases > 0 {
        let mean = s.mean_score.map_or("–".into(), |m| format!("{m:.2}/2.00"));
        let _ = writeln!(
            o,
            "Trials: {} · mean score {} · flaky cases: {}\n",
            run.trials.max(1),
            mean,
            s.flaky_cases
        );
    }
    if let Some(rate) = s.turn2_pass_rate {
        let _ = writeln!(
            o,
            "Turn-2 clarification pass rate: {}/{} ({:.0}%)\n",
            s.turn2_passed,
            s.turn2_total,
            rate * 100.0
        );
    }
    if let Some(rate) = s.downstream_win_rate {
        let _ = writeln!(
            o,
            "Downstream win rate: {:.0}% ({}W / {}T / {}L over {} cases)\n",
            rate * 100.0,
            s.downstream_wins,
            s.downstream_ties,
            s.downstream_losses,
            s.downstream_evaluated
        );
    }
    let _ = writeln!(
        o,
        "Cost ${:.4} (rewrites ${:.4}, judge ${:.4}) of ${:.2} budget · median latency {} · median first text {}\n",
        s.cost, s.rewrite_cost, s.judge_cost, run.budget, ms(s.median_latency_ms), ms(s.median_first_token_ms)
    );
    for (title, groups) in [("Profile", &s.by_profile), ("Mode", &s.by_mode)] {
        let _ = writeln!(o, "| {title} | Cases | Score | % |\n|---|---:|---:|---:|");
        for (k, g) in groups {
            let _ = writeln!(
                o,
                "| {k} | {} | {}/{} | {} |",
                g.cases,
                g.score,
                g.max,
                pct(g)
            );
        }
        o.push('\n');
    }
    let _ = writeln!(o, "| Failure | Cases |\n|---|---:|");
    for (f, n) in &s.flags {
        let _ = writeln!(o, "| {f} | {n} |");
    }
    o.push('\n');
    let weak: Vec<&CaseResult> = run
        .results
        .iter()
        .filter(|r| {
            r.score.is_some_and(|s| s < 2)
                || r.status == Status::Unjudged
                || !r.checks.is_empty()
                || !r.verify_violations.is_empty()
                || r.flaky
        })
        .collect();
    if !weak.is_empty() {
        let _ = writeln!(o, "## Cases to look at\n\n| Case | Score | Flags | Checks | Reason |\n|---|---:|---|---|---|");
        for r in weak {
            let score = r.score.map_or("–".into(), |s| s.to_string());
            let flags = r.flags.iter().cloned().collect::<Vec<_>>().join(", ");
            let mut checks = r.checks.clone();
            for v in &r.verify_violations {
                checks.push(format!("verify: {}", format_violation(v)));
            }
            let reason = r.error.as_deref().unwrap_or(&r.reason);
            let _ = writeln!(
                o,
                "| {} | {} | {} | {} | {} |",
                r.id,
                score,
                flags,
                cell(&checks.join("; ")),
                cell(reason)
            );
        }
        o.push('\n');
    }
    o
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaseDelta {
    pub id: String,
    pub before: Option<u8>,
    pub after: Option<u8>,
    pub new_flags: Vec<String>,
    pub cleared_flags: Vec<String>,
}

impl CaseDelta {
    pub fn delta(&self) -> Option<i32> {
        Some(i32::from(self.after?) - i32::from(self.before?))
    }
    /// A lower score, or a new failure flag on a case that was scored both times.
    pub fn is_regression(&self) -> bool {
        self.delta().is_some_and(|d| d < 0)
            || (self.delta().is_some() && !self.new_flags.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Diff {
    /// Cases present in both runs, in current order.
    pub cases: Vec<CaseDelta>,
    /// Score totals over cases scored in both runs.
    pub before: u32,
    pub after: u32,
    pub compared: usize,
    pub only_current: Vec<String>,
    pub only_baseline: Vec<String>,
    /// Flag count deltas over the compared cases: (flag, before, after).
    pub flags: Vec<(String, usize, usize)>,
    pub same_prompt: bool,
}

impl Diff {
    pub fn regressions(&self) -> Vec<&CaseDelta> {
        self.cases.iter().filter(|c| c.is_regression()).collect()
    }
}

pub fn diff(baseline: &Run, current: &Run) -> Diff {
    let old: BTreeMap<&str, &CaseResult> = baseline
        .results
        .iter()
        .filter(|r| r.status != Status::Skipped)
        .map(|r| (r.id.as_str(), r))
        .collect();
    let new_ids: BTreeSet<&str> = current
        .results
        .iter()
        .filter(|r| r.status != Status::Skipped)
        .map(|r| r.id.as_str())
        .collect();
    let mut d = Diff {
        same_prompt: baseline.prompt_fingerprint == current.prompt_fingerprint,
        ..Default::default()
    };
    let mut flag_counts: BTreeMap<String, (usize, usize)> =
        FLAGS.iter().map(|f| (f.to_string(), (0, 0))).collect();
    for r in current
        .results
        .iter()
        .filter(|r| r.status != Status::Skipped)
    {
        let Some(b) = old.get(r.id.as_str()) else {
            d.only_current.push(r.id.clone());
            continue;
        };
        let c = CaseDelta {
            id: r.id.clone(),
            before: b.score,
            after: r.score,
            new_flags: r.flags.difference(&b.flags).cloned().collect(),
            cleared_flags: b.flags.difference(&r.flags).cloned().collect(),
        };
        if let (Some(x), Some(y)) = (b.score, r.score) {
            d.before += u32::from(x);
            d.after += u32::from(y);
            d.compared += 1;
            for f in &b.flags {
                flag_counts.entry(f.clone()).or_default().0 += 1;
            }
            for f in &r.flags {
                flag_counts.entry(f.clone()).or_default().1 += 1;
            }
        }
        d.cases.push(c);
    }
    d.only_baseline = old
        .keys()
        .filter(|id| !new_ids.contains(*id))
        .map(|id| id.to_string())
        .collect();
    d.flags = flag_counts
        .into_iter()
        .filter(|(_, (a, b))| a != b)
        .map(|(f, (a, b))| (f, a, b))
        .collect();
    d
}

pub fn diff_markdown(d: &Diff, baseline_name: &str) -> String {
    let mut o = String::new();
    let delta = i64::from(d.after) - i64::from(d.before);
    let _ = writeln!(o, "## Compared with {baseline_name}\n");
    let _ = writeln!(
        o,
        "**Total {:+}** ({} → {} over {} cases scored in both runs){}\n",
        delta,
        d.before,
        d.after,
        d.compared,
        if d.same_prompt {
            " · same prompt fingerprint"
        } else {
            " · prompt changed"
        }
    );
    let changed: Vec<&CaseDelta> = d
        .cases
        .iter()
        .filter(|c| c.before != c.after || !c.new_flags.is_empty() || !c.cleared_flags.is_empty())
        .collect();
    if changed.is_empty() {
        o.push_str("No per-case changes.\n\n");
    } else {
        let _ = writeln!(o, "| Case | Before | After | Δ | New flags | Cleared flags |\n|---|---:|---:|---:|---|---|");
        for c in changed {
            let show = |s: Option<u8>| s.map_or("–".into(), |s| s.to_string());
            let delta = c.delta().map_or("–".into(), |d| format!("{d:+}"));
            let _ = writeln!(
                o,
                "| {} | {} | {} | {} | {} | {} |",
                c.id,
                show(c.before),
                show(c.after),
                delta,
                c.new_flags.join(", "),
                c.cleared_flags.join(", ")
            );
        }
        o.push('\n');
    }
    if !d.flags.is_empty() {
        let _ = writeln!(o, "| Failure | Before | After |\n|---|---:|---:|");
        for (f, a, b) in &d.flags {
            let _ = writeln!(o, "| {f} | {a} | {b} |");
        }
        o.push('\n');
    }
    let regressions = d.regressions();
    if regressions.is_empty() {
        o.push_str("**Regressions:** none.\n");
    } else {
        let ids: Vec<&str> = regressions.iter().map(|c| c.id.as_str()).collect();
        let _ = writeln!(o, "**Regressions ({}):** {}", ids.len(), ids.join(", "));
    }
    if !d.only_current.is_empty() {
        let _ = writeln!(
            o,
            "\nNew cases (no baseline): {}",
            d.only_current.join(", ")
        );
    }
    if !d.only_baseline.is_empty() {
        let _ = writeln!(o, "\nIn the baseline only: {}", d.only_baseline.join(", "));
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompt::{Mode, Profile};

    fn res(
        id: &str,
        profile: Profile,
        mode: Mode,
        status: Status,
        score: Option<u8>,
        flags: &[&str],
    ) -> CaseResult {
        CaseResult {
            id: id.into(),
            profile,
            mode,
            status,
            score,
            flags: flags.iter().map(|f| f.to_string()).collect(),
            rewrite_cost: Some(0.001),
            judge_cost: (status == Status::Ok).then_some(0.01),
            latency_ms: matches!(status, Status::Ok | Status::Unjudged)
                .then_some(1000 * u64::from(score.unwrap_or(1)) + 500),
            ..Default::default()
        }
    }

    fn sample() -> Vec<CaseResult> {
        vec![
            res(
                "a",
                Profile::General,
                Mode::Clarify,
                Status::Ok,
                Some(2),
                &[],
            ),
            res(
                "b",
                Profile::Coding,
                Mode::Spec,
                Status::Ok,
                Some(1),
                &["padded"],
            ),
            res(
                "c",
                Profile::Coding,
                Mode::Clarify,
                Status::Error,
                Some(0),
                &[],
            ),
            res(
                "d",
                Profile::Human,
                Mode::Polish,
                Status::Unjudged,
                None,
                &[],
            ),
            CaseResult {
                id: "e".into(),
                status: Status::Skipped,
                ..Default::default()
            },
        ]
    }

    #[test]
    fn aggregates_by_profile_mode_and_flag() {
        let s = summarize(&sample());
        assert_eq!(
            s.total,
            Group {
                cases: 4,
                scored: 3,
                score: 3,
                max: 6
            }
        );
        assert_eq!(
            s.by_profile["coding"],
            Group {
                cases: 2,
                scored: 2,
                score: 1,
                max: 4
            }
        );
        assert_eq!(
            s.by_profile["human"],
            Group {
                cases: 1,
                scored: 0,
                score: 0,
                max: 0
            }
        );
        assert_eq!(s.by_mode["clarify"].score, 2);
        assert!(!s.by_profile.contains_key("chat"));
        assert_eq!(s.flags.len(), FLAGS.len());
        assert_eq!((s.flags["padded"], s.flags["broke_role"]), (1, 0));
        assert_eq!((s.errors, s.unjudged, s.skipped), (1, 1, 1));
        assert!((s.cost - (0.004 + 0.02)).abs() < 1e-12);
        // Latencies of a, b, d: 2500, 1500, 1500 → median 1500. Failed rewrites are excluded.
        assert_eq!(s.median_latency_ms, Some(1500));
        assert_eq!(median(vec![4, 1, 3, 2]), Some(2));
        assert_eq!(s.total.percent().map(|p| p.round()), Some(50.0));
        let md = markdown(&Run {
            summary: s,
            results: sample(),
            ..Default::default()
        });
        assert!(
            md.contains("**Score 3/6 (50%)**")
                && md.contains("| coding | 2 | 1/4 | 25% |")
                && md.contains("| padded | 1 |")
        );
        assert!(md.contains("| b | 1 | padded |"));
    }

    #[test]
    fn diffs_against_a_baseline() {
        let base = Run {
            prompt_fingerprint: "x".into(),
            results: sample(),
            ..Default::default()
        };
        let mut now = sample();
        now[0].score = Some(1); // a: 2 → 1
        now[1].flags.clear(); // b: padded cleared, same score
        now[2] = res(
            "c",
            Profile::Coding,
            Mode::Clarify,
            Status::Ok,
            Some(0),
            &["broke_role"],
        ); // c: new flag, same score
        now.push(res(
            "f",
            Profile::Chat,
            Mode::Clarify,
            Status::Ok,
            Some(2),
            &[],
        ));
        now.retain(|r| r.id != "d");
        let cur = Run {
            prompt_fingerprint: "y".into(),
            results: now,
            ..Default::default()
        };
        let d = diff(&base, &cur);
        assert_eq!((d.before, d.after, d.compared), (3, 1 + 1, 3));
        assert_eq!(
            d.regressions()
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert_eq!(d.only_current, ["f"]);
        assert_eq!(d.only_baseline, ["d"]);
        assert!(!d.same_prompt);
        assert_eq!(
            d.flags,
            vec![
                ("broke_role".to_string(), 0, 1),
                ("padded".to_string(), 1, 0)
            ]
        );
        let md = diff_markdown(&d, "base.json");
        assert!(
            md.contains("**Total -1**")
                && md.contains("| a | 2 | 1 | -1 |")
                && md.contains("**Regressions (2):** a, c")
        );
        assert!(md.contains("New cases (no baseline): f") && md.contains("prompt changed"));
        // Identical runs: no regressions.
        let same = diff(&base, &base);
        assert!(same.regressions().is_empty() && same.same_prompt && same.flags.is_empty());
        assert!(diff_markdown(&same, "b").contains("No per-case changes"));
    }

    #[test]
    fn runs_round_trip_through_json() {
        let run = Run {
            version: 1,
            created: "t".into(),
            summary: summarize(&sample()),
            results: sample(),
            ..Default::default()
        };
        let text = serde_json::to_string(&run).unwrap();
        assert_eq!(serde_json::from_str::<Run>(&text).unwrap(), run);
        // Older or partial files still load.
        assert_eq!(
            serde_json::from_str::<Run>(r#"{"results":[{"id":"a","score":2}]}"#)
                .unwrap()
                .results[0]
                .score,
            Some(2)
        );
    }

    #[test]
    fn summarizes_right_size_counts_and_output_length() {
        let mut a = res("a", Profile::Coding, Mode::Polish, Status::Ok, Some(1), &[]);
        a.needless_rewrite = true;
        a.output_chars = 120;
        let mut b = res(
            "b",
            Profile::Coding,
            Mode::Clarify,
            Status::Ok,
            Some(1),
            &[],
        );
        b.missed_rewrite = true;
        b.output_chars = 20;
        let mut c = res(
            "c",
            Profile::Chat,
            Mode::Clarify,
            Status::Unjudged,
            None,
            &[],
        );
        c.output_chars = 40;
        let mut err = res(
            "err",
            Profile::Chat,
            Mode::Clarify,
            Status::Error,
            Some(0),
            &[],
        );
        err.needless_rewrite = true;
        err.output_chars = 999;

        let s = summarize(&[a.clone(), b.clone(), c.clone(), err.clone()]);
        assert_eq!(s.needless_rewrites, 1);
        assert_eq!(s.missed_rewrites, 1);
        assert_eq!(s.total_output_chars, 180);
        assert_eq!(s.mean_output_chars, Some(60.0));
        assert_eq!(s.median_output_chars, Some(40));

        let md = markdown(&Run {
            summary: s,
            results: vec![a, b, c, err],
            ..Default::default()
        });
        assert!(md.contains(
            "Output length: mean 60 chars · median 40 chars · total 180 chars · 1 needless rewrites · 1 missed rewrites"
        ));
    }
}
