//! Spending cap. A case (rewrite + judge) starts only if its estimated cost still
//! fits under the cap after everything already spent or reserved by running cases.

use serde_json::Value;

/// USD per token, from OpenRouter's public model list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pricing {
    pub prompt: f64,
    pub completion: f64,
}

/// Used when a model's price is unknown. Deliberately high for a short prompt.
pub const FALLBACK_CASE_ESTIMATE: f64 = 0.01;

/// Output tokens assumed per call, including any reasoning tokens.
const REWRITE_OUTPUT_TOKENS: f64 = 1200.0;
const JUDGE_OUTPUT_TOKENS: f64 = 400.0;
/// Characters of rewrite assumed when building the judge prompt.
const REWRITE_CHARS: usize = 3000;

/// Rough token count: about 3 characters per token, rounded up (conservative for English).
pub fn tokens(chars: usize) -> f64 {
    chars.div_ceil(3) as f64
}

pub fn find_pricing(models: &Value, id: &str) -> Option<Pricing> {
    let m = models["data"].as_array()?.iter().find(|m| m["id"] == id)?;
    let num = |v: &Value| {
        v.as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| v.as_f64())
    };
    let p = Pricing {
        prompt: num(&m["pricing"]["prompt"])?,
        completion: num(&m["pricing"]["completion"])?,
    };
    (p.prompt >= 0.0 && p.completion >= 0.0).then_some(p)
}

/// Estimated cost of one case: the rewrite request plus a judge request.
/// `rewrite_chars` is the rewrite prompt size, `judge_chars` the judge prompt size without the rewrite.
pub fn estimate_case(
    rewrite: Option<Pricing>,
    judge: Option<Pricing>,
    rewrite_chars: usize,
    judge_chars: usize,
) -> f64 {
    match (rewrite, judge) {
        (Some(r), Some(j)) => {
            tokens(rewrite_chars) * r.prompt
                + REWRITE_OUTPUT_TOKENS * r.completion
                + tokens(judge_chars + REWRITE_CHARS) * j.prompt
                + JUDGE_OUTPUT_TOKENS * j.completion
        }
        _ => FALLBACK_CASE_ESTIMATE,
    }
}

/// Estimated cost of one case scaled for multi-trial runs, optional Turn-2 gap simulation,
/// and optional position-debiased downstream evaluation (2 downstream + 2 pairwise judge calls).
#[allow(clippy::too_many_arguments)]
pub fn estimate_case_scaled(
    rewrite: Option<Pricing>,
    judge: Option<Pricing>,
    downstream: Option<Pricing>,
    rewrite_chars: usize,
    judge_chars: usize,
    trials: usize,
    simulate_gaps: bool,
    run_downstream: bool,
) -> f64 {
    let mut total =
        estimate_case(rewrite, judge, rewrite_chars, judge_chars) * trials.max(1) as f64;
    if simulate_gaps {
        total += match rewrite {
            Some(r) => tokens(rewrite_chars) * r.prompt + REWRITE_OUTPUT_TOKENS * r.completion,
            None => FALLBACK_CASE_ESTIMATE,
        };
    }
    if run_downstream {
        total += match downstream {
            Some(d) => {
                2.0 * (tokens(REWRITE_CHARS) * d.prompt + REWRITE_OUTPUT_TOKENS * d.completion)
            }
            None => 2.0 * FALLBACK_CASE_ESTIMATE,
        };
        total += match judge {
            Some(j) => {
                2.0 * (tokens(judge_chars + 2 * REWRITE_CHARS) * j.prompt
                    + JUDGE_OUTPUT_TOKENS * j.completion)
            }
            None => 2.0 * FALLBACK_CASE_ESTIMATE,
        };
    }
    total
}

#[derive(Debug, Clone)]
pub struct Budget {
    pub limit: f64,
    pub spent: f64,
    reserved: f64,
    /// Worst observed ratio of actual to estimated cost. `None` until a case finishes.
    factor: Option<f64>,
}

impl Budget {
    pub fn new(limit: f64) -> Self {
        Budget {
            limit,
            spent: 0.0,
            reserved: 0.0,
            factor: None,
        }
    }

    /// The amount to hold for a case with this raw estimate.
    fn hold(&self, estimate: f64) -> f64 {
        estimate * self.factor.unwrap_or(1.0)
    }

    /// Reserves room for a case. Returns the held amount, or None if the case would not fit.
    pub fn try_reserve(&mut self, estimate: f64) -> Option<f64> {
        let hold = self.hold(estimate);
        if self.spent + self.reserved + hold > self.limit + 1e-12 {
            return None;
        }
        self.reserved += hold;
        Some(hold)
    }

    /// Releases a reservation and records what the case actually cost.
    /// `actual` is None when the provider reported no cost; the estimate is charged instead.
    pub fn settle(&mut self, held: f64, estimate: f64, actual: Option<f64>) {
        self.reserved = (self.reserved - held).max(0.0);
        let cost = actual.unwrap_or(held);
        self.spent += cost;
        if let Some(a) = actual {
            if estimate > 0.0 {
                let ratio = a / estimate;
                self.factor = Some(self.factor.map_or(ratio, |f| f.max(ratio)));
            }
        }
    }

    pub fn remaining(&self) -> f64 {
        (self.limit - self.spent).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stops_before_the_cap() {
        let mut b = Budget::new(0.10);
        let h1 = b.try_reserve(0.04).unwrap();
        let h2 = b.try_reserve(0.04).unwrap();
        assert!(
            b.try_reserve(0.04).is_none(),
            "0.12 reserved would exceed 0.10"
        );
        b.settle(h1, 0.04, Some(0.01));
        // The worst ratio so far is 0.25, so the next case holds 0.01.
        let h3 = b.try_reserve(0.04).unwrap();
        assert!((h3 - 0.01).abs() < 1e-12);
        b.settle(h2, 0.04, Some(0.02));
        b.settle(h3, 0.04, None);
        // Missing cost charges the held amount.
        assert!((b.spent - 0.04).abs() < 1e-12);
        // Worst ratio is now 0.5: each case holds 0.02, three fit in the remaining 0.06.
        assert!(
            b.try_reserve(0.04).is_some()
                && b.try_reserve(0.04).is_some()
                && b.try_reserve(0.04).is_some()
        );
        assert!(b.try_reserve(0.04).is_none());
    }

    #[test]
    fn a_zero_budget_runs_nothing_and_exact_fits_run() {
        assert!(Budget::new(0.0).try_reserve(0.001).is_none());
        let mut b = Budget::new(0.3);
        assert!(
            b.try_reserve(0.1).is_some()
                && b.try_reserve(0.1).is_some()
                && b.try_reserve(0.1).is_some()
        );
        assert!(b.try_reserve(0.0001).is_none());
    }

    #[test]
    fn expensive_cases_raise_later_estimates() {
        let mut b = Budget::new(1.0);
        let h = b.try_reserve(0.1).unwrap();
        b.settle(h, 0.1, Some(0.5));
        // The next 0.1 estimate now holds 0.5: it fits exactly, and nothing fits after it.
        assert!(b.try_reserve(0.1).is_some());
        assert!(b.try_reserve(0.01).is_none());
        assert!((b.remaining() - 0.5).abs() < 1e-12);
    }

    #[test]
    fn pricing_comes_from_the_model_list() {
        let models = json!({"data":[{"id":"a/b","pricing":{"prompt":"0.000001","completion":"0.000002"}},{"id":"c/d","pricing":{}}]});
        assert_eq!(
            find_pricing(&models, "a/b"),
            Some(Pricing {
                prompt: 1e-6,
                completion: 2e-6
            })
        );
        assert_eq!(find_pricing(&models, "c/d"), None);
        assert_eq!(find_pricing(&models, "x"), None);
        let p = find_pricing(&models, "a/b");
        let e = estimate_case(p, p, 3000, 3000);
        assert!((e - (1000.0e-6 + 1200.0 * 2e-6 + 2000.0e-6 + 400.0 * 2e-6)).abs() < 1e-12);
        assert_eq!(estimate_case(None, p, 1, 1), FALLBACK_CASE_ESTIMATE);
        assert!((estimate_case_scaled(p, p, None, 3000, 3000, 1, false, false) - e).abs() < 1e-12);
        assert!(
            (estimate_case_scaled(p, p, None, 3000, 3000, 3, false, false) - 3.0 * e).abs() < 1e-12
        );
        assert!(estimate_case_scaled(p, p, p, 3000, 3000, 1, true, true) > e);
    }
}
