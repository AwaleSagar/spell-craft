//! Appends user-supplied evidence verbatim after the rewrite.

use crate::prompt::Clarification;

/// Returns `rewrite` followed by each evidence answer as a label line and a
/// fenced code block strictly longer than any backtick run inside the answer.
/// Ordinary (non-evidence) clarifications are ignored.
pub fn attach(rewrite: &str, answers: &[Clarification]) -> String {
    let mut out = rewrite.to_owned();
    for item in answers
        .iter()
        .filter(|c| c.evidence && !c.answer.is_empty())
    {
        if !out.is_empty() {
            if out.ends_with("\n\n") {
                // Already separated by a blank line.
            } else if out.ends_with('\n') {
                out.push('\n');
            } else {
                out.push_str("\n\n");
            }
        }
        let label = clean_label(&item.label);
        let fence = fence_for(&item.answer);
        out.push_str(&label);
        out.push_str(":\n");
        out.push_str(&fence);
        out.push('\n');
        out.push_str(&item.answer);
        if !item.answer.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&fence);
    }
    out
}

fn clean_label(label: &str) -> String {
    let collapsed = label.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        "Evidence".to_owned()
    } else {
        collapsed
    }
}

/// Uses at least three backticks and always more than the longest run inside `text`.
fn fence_for(text: &str) -> String {
    let mut max_run = 0usize;
    let mut run = 0usize;
    for b in text.bytes() {
        if b == b'`' {
            run += 1;
            max_run = max_run.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat(max_run.max(2) + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(label: &str, answer: &str) -> Clarification {
        Clarification {
            label: label.into(),
            answer: answer.into(),
            evidence: true,
        }
    }

    #[test]
    fn ignores_ordinary_answers_and_returns_rewrite_verbatim() {
        let ordinary = [Clarification {
            label: "Audience".into(),
            answer: "customers".into(),
            evidence: false,
        }];
        assert_eq!(attach("Fix login.", &ordinary), "Fix login.");
        assert_eq!(attach("Fix login.", &[]), "Fix login.");
    }

    #[test]
    fn preserves_whitespace_blank_lines_indentation_and_crlf() {
        let raw = "  line 1\r\n\r\n    indented line 2  \n\n";
        let attached = attach("Investigate the crash.", &[ev("Error message", raw)]);
        let expected = format!("Investigate the crash.\n\nError message:\n```\n{raw}```");
        assert_eq!(attached, expected);
        assert!(attached.contains(raw));
    }

    #[test]
    fn fence_is_always_longer_than_any_backtick_run() {
        let nested = "before\n```\ncode\n```\nafter ```` four";
        let attached = attach("Fix this.", &[ev("Log", nested)]);
        let expected = format!("Fix this.\n\nLog:\n`````\n{nested}\n`````");
        assert_eq!(attached, expected);
    }

    #[test]
    fn attaches_multiple_evidence_blocks_in_order() {
        let attached = attach(
            "Debug checkout.\n",
            &[
                Clarification {
                    label: "Tone".into(),
                    answer: "direct".into(),
                    evidence: false,
                },
                ev("Error\noutput", "boom"),
                ev("   ", "assert_eq!(1, 2)"),
            ],
        );
        assert_eq!(
            attached,
            "Debug checkout.\n\nError output:\n```\nboom\n```\n\nEvidence:\n```\nassert_eq!(1, 2)\n```"
        );
    }
}
