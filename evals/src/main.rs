//! Spellcraft regression evals. See evals/README.md.

use spellcraft_core::prompt;

mod budget;
mod cases;
mod judge;
mod net;
mod report;
mod run;

use budget::Budget;
use report::Run;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// The app's default model (`Prefs` default in src-tauri/src/preferences.rs).
const DEFAULT_MODEL: &str = "deepseek/deepseek-v4.1-flash-1214";
/// A strong judge from a different vendor than the default rewrite model.
const DEFAULT_JUDGE: &str = "anthropic/claude-sonnet-5.5";

const USAGE: &str = "Usage: npm run eval -- [options]
  --model ID          rewrite model (default deepseek/deepseek-v4.1-flash-1214)
  --judge ID          judge model (default anthropic/claude-sonnet-5.5)
  --cases PATH        case file (default evals/cases.jsonl)
  --only ID,ID        run only these case ids
  --budget USD        stop before spending more than this (default 0.50)
  --concurrency N     parallel cases (default 4)
  --trials N          trials per case for variance/flakiness (default 1)
  --simulate-gaps     run Turn-2 clarification loopback on cases expecting gaps
  --downstream ID     downstream model for position-debiased win-rate
  --out PATH          results JSON (default evals/results/<timestamp>.json)
  --baseline PATH     compare with an earlier results JSON
  --dry-run           no network: print payloads and prompt sizes
Needs OPENROUTER_API_KEY in the environment, except with --dry-run.";

#[derive(Debug, PartialEq)]
struct Args {
    model: String,
    judge: String,
    cases: PathBuf,
    only: Vec<String>,
    budget: f64,
    concurrency: usize,
    trials: usize,
    simulate_gaps: bool,
    downstream: Option<String>,
    out: Option<PathBuf>,
    baseline: Option<PathBuf>,
    dry_run: bool,
}

fn evals_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<Args>, String> {
    let mut a = Args {
        model: DEFAULT_MODEL.into(),
        judge: DEFAULT_JUDGE.into(),
        cases: evals_dir().join("cases.jsonl"),
        only: vec![],
        budget: 0.50,
        concurrency: 4,
        trials: 1,
        simulate_gaps: false,
        downstream: None,
        out: None,
        baseline: None,
        dry_run: false,
    };
    let mut it = args.into_iter();
    while let Some(flag) = it.next() {
        let (flag, inline) = match flag.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
            _ => (flag, None),
        };
        let mut value = |name: &str| {
            inline
                .clone()
                .or_else(|| it.next())
                .filter(|v| !v.is_empty())
                .ok_or(format!("{name} needs a value"))
        };
        match flag.as_str() {
            "--model" => a.model = value("--model")?,
            "--judge" => a.judge = value("--judge")?,
            "--cases" => a.cases = value("--cases")?.into(),
            "--only" => {
                a.only = value("--only")?
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            }
            "--budget" => {
                a.budget = value("--budget")?
                    .trim_start_matches('$')
                    .parse()
                    .map_err(|_| "--budget must be a number of USD")?;
                if !(a.budget.is_finite() && a.budget >= 0.0) {
                    return Err("--budget must be zero or more".into());
                }
            }
            "--concurrency" => {
                a.concurrency = value("--concurrency")?
                    .parse()
                    .map_err(|_| "--concurrency must be a whole number")?;
                if !(1..=32).contains(&a.concurrency) {
                    return Err("--concurrency must be 1-32".into());
                }
            }
            "--trials" => {
                a.trials = value("--trials")?
                    .parse()
                    .map_err(|_| "--trials must be a whole number")?;
                if !(1..=20).contains(&a.trials) {
                    return Err("--trials must be 1-20".into());
                }
            }
            "--simulate-gaps" => a.simulate_gaps = true,
            "--downstream" => a.downstream = Some(value("--downstream")?),
            "--out" => a.out = Some(value("--out")?.into()),
            "--baseline" => a.baseline = Some(value("--baseline")?.into()),
            "--dry-run" => a.dry_run = true,
            "-h" | "--help" => return Ok(None),
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(Some(a))
}

/// UTC "YYYY-MM-DDTHH:MM:SSZ" and a file-name form "YYYYMMDD-HHMMSS".
fn timestamp(secs: u64) -> (String, String) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    // Civil-from-days (Howard Hinnant), valid for the Unix era.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    (
        format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z"),
        format!("{y:04}{mo:02}{d:02}-{h:02}{m:02}{s:02}"),
    )
}

/// FNV-1a over every request, so two runs with the same prompt and cases share a fingerprint.
fn fingerprint(cases: &[cases::Case]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for c in cases {
        let messages = prompt::messages(&c.request()).to_string();
        for b in c.id.bytes().chain([0]).chain(messages.bytes()).chain([0]) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(path, text + "\n").map_err(|e| format!("cannot write {}: {e}", path.display()))
}

struct Sizes {
    system: usize,
    user: usize,
    judge: usize,
}

fn sizes(case: &cases::Case) -> Sizes {
    let r = case.request();
    Sizes {
        system: prompt::system_prompt(&r).chars().count(),
        user: case.text.chars().count(),
        judge: judge::system_prompt().chars().count()
            + judge::user_message(case, "", &[]).chars().count(),
    }
}

fn dry_run(args: &Args, cases: &[cases::Case], file_stamp: &str) -> Result<(), String> {
    let print_payloads = cases.len() <= 3;
    let mut rows = Vec::new();
    let (mut total_sys, mut total_user, mut total_judge) = (0, 0, 0);
    println!("# Dry run · {} cases · no network\n", cases.len());
    println!("| Case | Profile | Mode | Gaps | Evidence | Change | System chars | Input chars | ≈ Tokens in |\n|---|---|---|---|---|---|---:|---:|---:|");
    for c in cases {
        let s = sizes(c);
        let payload = run::rewrite_payload(&args.model, c);
        let profile = payload_name(&c.profile);
        let mode = payload_name(&c.mode);
        let req = c.request();
        let change = c
            .expect
            .change
            .map(|ch| payload_name(&ch))
            .unwrap_or_else(|| "–".into());
        println!(
            "| {} | {profile} | {mode} | {} | {} | {change} | {} | {} | {:.0} |",
            c.id,
            if req.wants_gaps() { "yes" } else { "no" },
            if req.wants_evidence() { "yes" } else { "no" },
            s.system,
            s.user,
            budget::tokens(s.system + s.user)
        );
        total_sys += s.system;
        total_user += s.user;
        total_judge += s.judge;
        rows.push(json!({"id": c.id, "system_chars": s.system, "input_chars": s.user, "judge_chars_without_rewrite": s.judge, "payload": payload}));
    }
    let total = total_sys + total_user;
    println!(
        "\n**Total rewrite prompt characters: {total}** (system {total_sys}, input {total_user}, ≈{:.0} tokens) · judge prompts without rewrites: {total_judge} characters (≈{:.0} tokens)",
        budget::tokens(total),
        budget::tokens(total_judge)
    );
    let trials = cases.len() * args.trials;
    let followups = cases
        .iter()
        .filter(|c| args.simulate_gaps && c.expect.gaps == Some(true))
        .count();
    let pairs = cases
        .iter()
        .filter(|c| {
            args.downstream.is_some()
                && matches!(
                    c.profile,
                    prompt::Profile::General | prompt::Profile::Chat | prompt::Profile::Coding
                )
        })
        .count();
    println!(
        "A real run makes up to {} rewrite calls, {} judge calls and {} downstream calls.",
        trials + followups,
        trials + 2 * pairs,
        2 * pairs
    );
    if print_payloads {
        for row in &rows {
            println!(
                "\n## {}\n\n```json\n{}\n```",
                row["id"].as_str().unwrap_or(""),
                serde_json::to_string_pretty(&row["payload"]).unwrap_or_default()
            );
        }
    }
    let out = args.out.clone().unwrap_or_else(|| {
        evals_dir()
            .join("results")
            .join(format!("dry-run-{file_stamp}.json"))
    });
    write_json(
        &out,
        &json!({
            "dry_run": true,
            "rewrite_model": args.model,
            "judge_model": args.judge,
            "prompt_fingerprint": fingerprint(cases),
            "cases": cases.len(),
            "total_prompt_chars": total,
            "total_judge_chars_without_rewrites": total_judge,
            "payloads": rows,
        }),
    )?;
    println!("\nPayloads written to {}", out.display());
    Ok(())
}

fn payload_name<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn real_run(
    args: &Args,
    cases: Vec<cases::Case>,
    created: String,
    file_stamp: &str,
) -> Result<(), String> {
    let key = std::env::var("OPENROUTER_API_KEY")
        .ok()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty());
    let Some(key) = key else {
        return Err("Set OPENROUTER_API_KEY in the environment (or use --dry-run).".into());
    };
    let baseline = match &args.baseline {
        Some(p) => {
            let text = std::fs::read_to_string(p)
                .map_err(|e| format!("cannot read baseline {}: {e}", p.display()))?;
            Some(
                serde_json::from_str::<Run>(&text)
                    .map_err(|e| format!("baseline {} is not a results file: {e}", p.display()))?,
            )
        }
        None => None,
    };
    let models = net::fetch_models();
    let price = |id: &str| models.as_ref().and_then(|m| budget::find_pricing(m, id));
    let (rp, jp) = (price(&args.model), price(&args.judge));
    let dp = args.downstream.as_deref().and_then(price);
    if models.is_some() && rp.is_none() {
        eprintln!("warning: {} is not in OpenRouter's model list", args.model);
    }
    if models.is_some() && jp.is_none() {
        eprintln!("warning: {} is not in OpenRouter's model list", args.judge);
    }
    if let Some(ds) = args.downstream.as_deref() {
        if models.is_some() && dp.is_none() {
            eprintln!("warning: {ds} is not in OpenRouter's model list");
        }
    }
    let estimates: Vec<f64> = cases
        .iter()
        .map(|c| {
            let s = sizes(c);
            let sim_gaps = args.simulate_gaps && c.expect.gaps == Some(true);
            let run_ds = args.downstream.is_some()
                && matches!(
                    c.profile,
                    prompt::Profile::General | prompt::Profile::Chat | prompt::Profile::Coding
                );
            budget::estimate_case_scaled(
                rp,
                jp,
                dp,
                s.system + s.user,
                s.judge,
                args.trials,
                sim_gaps,
                run_ds,
            )
        })
        .collect();
    eprintln!(
        "Running {} cases (trials={}) with {} (judge {}), budget ${:.2}, estimated worst case ${:.4}{}",
        cases.len(),
        args.trials,
        args.model,
        args.judge,
        args.budget,
        estimates.iter().sum::<f64>(),
        if rp.is_some() && jp.is_some() && (args.downstream.is_none() || dp.is_some()) {
            ""
        } else {
            " (prices unknown: fallback estimate)"
        }
    );
    let backend = net::OpenRouter::new(key)?;
    let cfg = run::Config {
        model: args.model.clone(),
        judge: args.judge.clone(),
        trials: args.trials,
        simulate_gaps: args.simulate_gaps,
        downstream: args.downstream.clone(),
    };
    let budget = Mutex::new(Budget::new(args.budget));
    let total = cases.len();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let progress = |r: &run::CaseResult, b: &Budget| {
        let n = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let what = match r.status {
            run::Status::Ok => format!("score {}", r.score.unwrap_or(0)),
            run::Status::Error => format!("error: {}", r.error.as_deref().unwrap_or("")),
            run::Status::Unjudged => format!("unjudged: {}", r.error.as_deref().unwrap_or("")),
            run::Status::Skipped => "skipped (budget)".into(),
        };
        eprintln!(
            "[{n}/{total}] {} · {what} · spent ${:.4}, ${:.4} left",
            r.id,
            b.spent,
            b.remaining()
        );
    };
    let results = run::run_all(
        &backend,
        &cases,
        &estimates,
        &cfg,
        &budget,
        args.concurrency,
        &progress,
    );
    let run = Run {
        version: 1,
        created,
        rewrite_model: args.model.clone(),
        judge_model: args.judge.clone(),
        downstream_model: args.downstream.clone(),
        trials: args.trials,
        cases_file: args.cases.display().to_string(),
        budget: args.budget,
        prompt_fingerprint: fingerprint(&cases),
        summary: report::summarize(&results),
        results,
    };
    let out = args.out.clone().unwrap_or_else(|| {
        evals_dir()
            .join("results")
            .join(format!("{file_stamp}.json"))
    });
    write_json(&out, &run)?;
    print!("{}", report::markdown(&run));
    if let (Some(base), Some(path)) = (&baseline, &args.baseline) {
        println!(
            "{}",
            report::diff_markdown(&report::diff(base, &run), &path.display().to_string())
        );
    }
    println!("Results written to {}", out.display());
    Ok(())
}

fn main() {
    let result = parse_args(std::env::args().skip(1)).and_then(|args| {
        let Some(args) = args else {
            println!("{USAGE}");
            return Ok(());
        };
        let src = std::fs::read_to_string(&args.cases)
            .map_err(|e| format!("cannot read {}: {e}", args.cases.display()))?;
        let cases = cases::select(cases::parse(&src)?, &args.only)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let (created, file_stamp) = timestamp(now);
        if args.dry_run {
            dry_run(&args, &cases, &file_stamp)
        } else {
            real_run(&args, cases, created, &file_stamp)
        }
    });
    if let Err(e) = result {
        eprintln!("error: {e}\n\n{USAGE}");
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Result<Option<Args>, String> {
        parse_args(s.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn cli_defaults_and_options() {
        let a = args("").unwrap().unwrap();
        assert_eq!(
            (
                a.model.as_str(),
                a.judge.as_str(),
                a.budget,
                a.concurrency,
                a.trials,
                a.simulate_gaps,
                a.downstream.as_deref(),
                a.dry_run
            ),
            (DEFAULT_MODEL, DEFAULT_JUDGE, 0.5, 4, 1, false, None, false)
        );
        assert!(a.cases.ends_with("evals/cases.jsonl"));
        let a = args("--model x/y --judge=j/k --only a,b --budget $1.25 --concurrency 2 --trials 3 --simulate-gaps --downstream d/m --out o.json --baseline b.json --dry-run").unwrap().unwrap();
        assert_eq!(
            (
                a.model.as_str(),
                a.judge.as_str(),
                a.budget,
                a.concurrency,
                a.trials,
                a.simulate_gaps,
                a.downstream.as_deref()
            ),
            ("x/y", "j/k", 1.25, 2, 3, true, Some("d/m"))
        );
        assert_eq!(a.only, ["a", "b"]);
        assert_eq!(
            (a.out, a.baseline, a.dry_run),
            (Some("o.json".into()), Some("b.json".into()), true)
        );
        assert!(args("--help").unwrap().is_none());
        for bad in [
            "--budget -1",
            "--budget x",
            "--concurrency 0",
            "--trials 0",
            "--trials x",
            "--downstream",
            "--model",
            "--nope",
            "--only",
        ] {
            assert!(args(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn timestamps_are_utc() {
        assert_eq!(timestamp(0).0, "1970-01-01T00:00:00Z");
        assert_eq!(
            timestamp(1_797_250_980),
            ("2026-12-14T12:23:00Z".into(), "20261214-122300".into())
        );
        assert_eq!(timestamp(951_782_400).0, "2000-02-29T00:00:00Z");
    }

    #[test]
    fn fingerprint_tracks_the_requests() {
        let a = cases::parse(r#"{"id":"a","text":"x","profile":"chat","mode":"spec"}"#).unwrap();
        let b = cases::parse(r#"{"id":"a","text":"x","profile":"chat","mode":"clarify"}"#).unwrap();
        assert_eq!(fingerprint(&a), fingerprint(&a.clone()));
        assert_ne!(fingerprint(&a), fingerprint(&b));
    }
}
