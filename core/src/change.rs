//! Measures how much a rewrite changed the original input.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// How much the rewrite changed the input.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Unchanged,
    Light,
    #[default]
    Full,
}

/// Classifies the edit size between `input` and `rewrite`.
///
/// Equality is checked after trimming and collapsing whitespace. Otherwise
/// casing, punctuation, and code count as word changes, and edits up to 25% of
/// the longer word count are classified as `Light`.
pub fn measure(input: &str, rewrite: &str) -> Change {
    let mut a: Vec<&str> = input.split_whitespace().collect();
    let mut b: Vec<&str> = rewrite.split_whitespace().collect();
    if a == b {
        return Change::Unchanged;
    }

    let max_len = a.len().max(b.len());
    // Integer floor of 25% avoids floating-point rounding drift.
    let limit = max_len / 4;
    if limit == 0 || a.len().abs_diff(b.len()) > limit {
        return Change::Full;
    }

    // Trim identical prefix and suffix; Levenshtein distance is invariant under both.
    let prefix = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
    a.drain(..prefix);
    b.drain(..prefix);
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    a.truncate(a.len() - suffix);
    b.truncate(b.len() - suffix);

    if a.is_empty() && b.is_empty() {
        return Change::Unchanged;
    }
    if a.len().max(b.len()) <= limit {
        return Change::Light;
    }
    if multiset_lower_bound(&a, &b) > limit {
        return Change::Full;
    }

    let (ia, ib) = intern(&a, &b);
    if ukkonen_within_limit(&ia, &ib, limit) {
        Change::Light
    } else {
        Change::Full
    }
}

/// Each edit changes word counts by at most 1 per side, so the larger surplus
/// is an exact lower bound on word-level Levenshtein distance.
fn multiset_lower_bound<'a>(a: &[&'a str], b: &[&'a str]) -> usize {
    let mut counts: HashMap<&'a str, isize> = HashMap::with_capacity(a.len().min(b.len()));
    for w in a {
        *counts.entry(w).or_insert(0) += 1;
    }
    for w in b {
        *counts.entry(w).or_insert(0) -= 1;
    }
    let mut pos = 0usize;
    let mut neg = 0usize;
    for v in counts.into_values() {
        if v > 0 {
            pos += v as usize;
        } else if v < 0 {
            neg += (-v) as usize;
        }
    }
    pos.max(neg)
}

fn intern<'a>(a: &[&'a str], b: &[&'a str]) -> (Vec<u32>, Vec<u32>) {
    let mut ids: HashMap<&'a str, u32> = HashMap::with_capacity(a.len().max(b.len()));
    let mut next_id = 0u32;
    let mut map_slice = |words: &[&'a str]| -> Vec<u32> {
        words
            .iter()
            .map(|&w| {
                *ids.entry(w).or_insert_with(|| {
                    let id = next_id;
                    next_id += 1;
                    id
                })
            })
            .collect()
    };
    (map_slice(a), map_slice(b))
}

/// Thresholded Ukkonen Levenshtein check in O(d * min(d, |a|+|b|)) time for
/// bounded edits, keeping 20,000-character inputs fast.
fn ukkonen_within_limit(a: &[u32], b: &[u32], limit: usize) -> bool {
    let n = a.len() as isize;
    let m = b.len() as isize;
    let limit_i = limit as isize;
    let target_k = n - m;
    if target_k.abs() > limit_i {
        return false;
    }

    let mut x = 0isize;
    while x < n && x < m && a[x as usize] == b[x as usize] {
        x += 1;
    }
    if target_k == 0 && x == n {
        return true;
    }

    let offset = limit_i;
    let width = 2 * limit + 1;
    let mut prev = vec![-1isize; width];
    let mut curr = vec![-1isize; width];
    prev[limit] = x;

    let mut prev_lo = 0isize;
    let mut prev_hi = 0isize;

    for d in 1..=limit_i {
        let rem = limit_i - d;
        let k_lo = (-d).max(target_k - rem);
        let k_hi = d.min(target_k + rem);

        for k in k_lo..=k_hi {
            let mut best = -1isize;
            // Substitute: stay on diagonal k.
            if k >= prev_lo && k <= prev_hi {
                let p = prev[(k + offset) as usize];
                if p >= 0 && p < n && p - k < m {
                    best = best.max(p + 1);
                }
            }
            // Delete from a: step from diagonal k - 1.
            if k > prev_lo && k - 1 <= prev_hi {
                let p = prev[(k - 1 + offset) as usize];
                if p >= 0 && p < n {
                    best = best.max(p + 1);
                }
            }
            // Insert into a (consume b): step from diagonal k + 1.
            if k + 1 >= prev_lo && k < prev_hi {
                let p = prev[(k + 1 + offset) as usize];
                if p >= 0 && p - k >= 1 && p - k <= m {
                    best = best.max(p);
                }
            }

            if best >= 0 {
                let mut i = best;
                let mut j = i - k;
                while i < n && j < m && a[i as usize] == b[j as usize] {
                    i += 1;
                    j += 1;
                }
                if k == target_k && i == n {
                    return true;
                }
                curr[(k + offset) as usize] = i;
            } else {
                curr[(k + offset) as usize] = -1;
            }
        }

        prev_lo = k_lo;
        prev_hi = k_hi;
        std::mem::swap(&mut prev, &mut curr);
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn naive_distance(a: &[&str], b: &[&str]) -> usize {
        let mut prev: Vec<usize> = (0..=b.len()).collect();
        let mut curr = vec![0usize; b.len() + 1];
        for (i, aw) in a.iter().enumerate() {
            curr[0] = i + 1;
            for (j, bw) in b.iter().enumerate() {
                let cost = usize::from(aw != bw);
                curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
            }
            std::mem::swap(&mut prev, &mut curr);
        }
        prev[b.len()]
    }

    #[test]
    fn unchanged_after_trim_and_whitespace_collapse() {
        assert_eq!(measure("", "  \n\t "), Change::Unchanged);
        assert_eq!(
            measure("  fix   the\n\tlogin  bug ", "fix the login bug"),
            Change::Unchanged
        );
    }

    #[test]
    fn casing_punctuation_and_code_count_as_changes() {
        assert_eq!(measure("fix bug", "Fix bug"), Change::Full);
        assert_eq!(measure("fix bug.", "fix bug"), Change::Full);
        assert_eq!(measure("fix `bug`", "fix bug"), Change::Full);
        // 1 of 4 words changed = 25% -> Light.
        assert_eq!(measure("Fix `bug` in app", "Fix bug in app"), Change::Light);
        assert_eq!(
            measure("one two three four", "One two three four"),
            Change::Light
        );
        assert_eq!(
            measure("one two three four.", "one two three four"),
            Change::Light
        );
        // 2 of 4 words changed = 50% -> Full.
        assert_eq!(
            measure("one two three four", "One Two three four"),
            Change::Full
        );
        // 1 of 3 words changed = 33% -> Full.
        assert_eq!(measure("one two three", "One two three"), Change::Full);
    }

    #[test]
    fn matches_naive_levenshtein_across_deterministic_cases() {
        let alphabet = ["a", "b", "c", "d"];
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            seed
        };
        for _ in 0..500 {
            let len_a = (next() % 18) as usize;
            let len_b = (next() % 18) as usize;
            let a: Vec<&str> = (0..len_a)
                .map(|_| alphabet[(next() as usize) % alphabet.len()])
                .collect();
            let b: Vec<&str> = (0..len_b)
                .map(|_| alphabet[(next() as usize) % alphabet.len()])
                .collect();
            let sa = a.join(" ");
            let sb = b.join(" ");
            let expected = if a == b {
                Change::Unchanged
            } else {
                let d = naive_distance(&a, &b);
                if d <= a.len().max(b.len()) / 4 {
                    Change::Light
                } else {
                    Change::Full
                }
            };
            assert_eq!(measure(&sa, &sb), expected, "a={sa:?} b={sb:?}");
        }
    }

    #[test]
    fn twenty_thousand_characters_stays_fast() {
        // 10,000 single-character words (~20,000 chars) across all three outcomes.
        let base: Vec<&str> = (0..10_000)
            .map(|i| if i % 2 == 0 { "a" } else { "b" })
            .collect();
        let input = base.join(" ");

        let start = Instant::now();
        assert_eq!(measure(&input, &input), Change::Unchanged);

        let mut light = base.clone();
        light[5_000] = "z";
        assert_eq!(measure(&input, &light.join(" ")), Change::Light);

        // Adversarial reorder with zero multiset difference and distance > limit.
        let mut half_a = vec!["a"; 5_000];
        half_a.extend(std::iter::repeat_n("b", 5_000));
        let mut half_b = vec!["b"; 5_000];
        half_b.extend(std::iter::repeat_n("a", 5_000));
        assert_eq!(measure(&half_a.join(" "), &half_b.join(" ")), Change::Full);

        assert!(start.elapsed().as_secs() < 5, "took {:?}", start.elapsed());
    }

    #[test]
    fn serializes_lowercase_with_full_default() {
        assert_eq!(Change::default(), Change::Full);
        assert_eq!(
            serde_json::to_value(Change::Unchanged).unwrap(),
            "unchanged"
        );
        assert_eq!(serde_json::to_value(Change::Light).unwrap(), "light");
        assert_eq!(serde_json::to_value(Change::Full).unwrap(), "full");
    }
}
