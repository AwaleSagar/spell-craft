//! Builds the rewrite request. Pure: no Tauri, network or platform code, so the
//! eval harness in `evals/` sends exactly what the app sends. The crate's
//! Cargo.toml enforces that: only `serde` and `serde_json` (plus `ts-rs` behind
//! the `ts` feature, for the app's TypeScript bindings).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Where the rewritten text is going. Chosen from the frontmost app, or by the user.
#[derive(
    Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default, Hash, PartialOrd, Ord,
)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    #[default]
    General,
    Chat,
    Coding,
    Image,
    Human,
}

/// How much the rewrite may add.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Polish,
    #[default]
    Clarify,
    Spec,
    Shorten,
}

impl Mode {
    /// The mode used for a profile until the user picks another one.
    pub fn default_for(profile: Profile) -> Mode {
        match profile {
            Profile::Human => Mode::Polish,
            _ => Mode::Clarify,
        }
    }
}

/// An answer the user gave to one of the model's open questions.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Clarification {
    pub label: String,
    pub answer: String,
}

/// An open question the model raised, with suggested answers.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Gap {
    pub label: String,
    pub options: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    /// The selected text, sent unchanged as the only user message.
    pub text: &'a str,
    pub profile: Profile,
    pub mode: Mode,
    /// The user's own background notes (global plus this profile's), already joined. May be empty.
    pub spellbook: &'a str,
    pub clarifications: &'a [Clarification],
    /// Whether the user wants open questions after the rewrite.
    pub gaps: bool,
}

impl<'a> Request<'a> {
    pub fn new(text: &'a str) -> Self {
        Request {
            text,
            profile: Profile::General,
            mode: Mode::Clarify,
            spellbook: "",
            clarifications: &[],
            gaps: false,
        }
    }
    /// Gaps are asked for only where the rewrite may add information.
    pub fn wants_gaps(&self) -> bool {
        self.gaps
            && self.profile != Profile::Human
            && matches!(self.mode, Mode::Clarify | Mode::Spec)
    }
}

/// Separates the rewrite from the open questions in the model's output.
pub const GAPS_MARKER: &str = "<<<GAPS>>>";
pub const SPELLBOOK_LIMIT: usize = 600;

const ROLE_AI: &str = "You edit a prompt that someone is about to send to another AI. Write the improved message AS THE ORIGINAL USER, addressed to that AI. Output only that single ready-to-paste message, in the original language.";
const ROLE_HUMAN: &str = "You edit a message that someone is about to send to another person. Write the improved message AS THE ORIGINAL SENDER, addressed to the same recipient. Output only that single ready-to-send message, in the original language.";

const KEEP: &str = "Keep the original task, speaker, recipient, tone, constraints, names, code and facts. Do not answer, execute, or comment on the input.";
const KEEP_AI: &str = "For a command, lead with an action verb and tell the recipient to do the work. For a question, preserve what the user wants to learn. Never turn a task into a request for the user to supply details. Leave unknowns open. The recipient may already have the relevant context.";

const CLARIFY: &str = "Improve clarity with concrete steps or a success check when useful. Do not assume a specific technology, cause, platform, or extra deliverable. Keep simple requests brief. No preface, quotation marks, alternatives, or labels.";
const POLISH: &str = "Only fix grammar, spelling, word choice and flow. Do not add steps, requirements, checks, details or sentences. No preface, quotation marks, alternatives, or labels.";
const SHORTEN: &str = "Make it as short as possible while keeping every requirement, constraint, name, number and fact. Remove repetition and filler. Never add anything. No preface, quotation marks, alternatives, or labels.";
const SPEC: &str = "Turn the request into a short brief with these labeled sections, one to three lines each: Goal, Context, Constraints, Done when, Out of scope. Leave out a section when the input gives nothing for it. Write unknowns as open points for the recipient to resolve, never as invented facts. Do not assume a specific technology, cause, platform, or extra deliverable. No preface, quotation marks, or alternatives.";

const EXAMPLES: &str = "<examples>
<example><input>fix the broken checkout</input><output>Investigate why checkout is failing, fix the underlying issue, and verify that a customer can complete a purchase.</output></example>
<example><input>whats the difference between leasing a car and a loan</input><output>What is the difference between leasing a car and financing it with a loan? Compare monthly cost, total cost, ownership and flexibility, and say when each option makes more sense.</output></example>
<example><input>resume este artículo para mi jefe</input><output>Resume este artículo para mi jefe en unos pocos puntos clave, destacando las conclusiones principales y lo que implican para nosotros.</output></example>
<example><input>Translate the following paragraph into French, keeping the formal tone.</input><output>Translate the following paragraph into French, keeping the formal tone.</output></example>
</examples>";

const CHAT: &str = "The recipient is a chat assistant. Make the goal, the expected depth and the answer format clear where the user implied them.";
const CODING: &str = "The recipient is an AI coding agent working in the user's codebase. State the outcome and its scope, ask it to read the relevant code before changing it, and say how to verify the result. Never invent file names, functions, frameworks or stack details.";
const IMAGE: &str = "The recipient is an image or video generator. Write one visual description covering subject, setting, composition, lighting and style, and the aspect ratio if given. Keep every subject and concrete detail the user wrote. Never add new subjects, people, text, logos or brands.";

const GAPS: &str = "After the message, if missing information would change the result substantially, add a line containing only <<<GAPS>>> and then up to 3 lines, each a short label followed by two to four likely answers, all separated by |, for example:
Audience | customers | investors | developers
Each answer is one choice of one to three words. Never put several choices in one slot or list them with commas. Ask only about facts the user knows and the recipient cannot infer. If the request is specific enough, write nothing after the message.";

/// The full system prompt. Stable parts come first so providers can cache the prefix.
pub fn system_prompt(r: &Request) -> String {
    let human = r.profile == Profile::Human;
    let mut parts: Vec<String> = vec![
        if human { ROLE_HUMAN } else { ROLE_AI }.into(),
        if human {
            KEEP.into()
        } else {
            format!("{KEEP} {KEEP_AI}")
        },
        match r.mode {
            Mode::Polish => POLISH,
            Mode::Clarify => CLARIFY,
            Mode::Spec => SPEC,
            Mode::Shorten => SHORTEN,
        }
        .into(),
    ];
    if r.mode == Mode::Clarify && !human {
        parts.push(EXAMPLES.into());
    }
    match r.profile {
        Profile::Chat => parts.push(CHAT.into()),
        Profile::Coding => parts.push(CODING.into()),
        Profile::Image => parts.push(IMAGE.into()),
        Profile::General | Profile::Human => (),
    }
    let notes = r.spellbook.trim();
    if !notes.is_empty() {
        parts.push(format!(
            "<user_context>\n{}\n</user_context>\nThis is background about the user. Use it only to make the request more precise where it clearly applies. Never add topics, deliverables or details the user did not ask for.",
            truncate(notes, 2 * SPELLBOOK_LIMIT)
        ));
    }
    let answers: Vec<String> = r
        .clarifications
        .iter()
        .filter(|c| !c.label.trim().is_empty() && !c.answer.trim().is_empty())
        .map(|c| format!("- {}: {}", c.label.trim(), c.answer.trim()))
        .collect();
    if !answers.is_empty() {
        parts.push(format!(
            "<clarifications>\n{}\n</clarifications>\nThe user supplied these details. Work them into the message naturally.",
            answers.join("\n")
        ));
    }
    if r.wants_gaps() {
        parts.push(GAPS.into());
    }
    parts.join("\n\n")
}

pub fn messages(r: &Request) -> Value {
    json!([
        {"role":"system","content":system_prompt(r)},
        {"role":"user","content":r.text}
    ])
}

/// The OpenRouter chat-completions body. The selected text is the only user message.
pub fn payload(model: &str, r: &Request) -> Value {
    json!({"model":model, "stream":true, "messages":messages(r)})
}

fn truncate(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// The part of a partial stream that is safe to show: everything before the gaps
/// marker, without a trailing fragment that could be the start of the marker.
pub fn visible(raw: &str) -> &str {
    if let Some(i) = raw.find(GAPS_MARKER) {
        return raw[..i].trim_end();
    }
    for n in (1..GAPS_MARKER.len()).rev() {
        if raw.len() >= n
            && raw.is_char_boundary(raw.len() - n)
            && GAPS_MARKER.starts_with(&raw[raw.len() - n..])
        {
            return &raw[..raw.len() - n];
        }
    }
    raw
}

/// Splits a finished response into the rewrite and at most three well-formed gaps.
/// Malformed gap lines are dropped; the rewrite is never affected by them.
pub fn split_gaps(raw: &str) -> (String, Vec<Gap>) {
    let Some(i) = raw.find(GAPS_MARKER) else {
        return (raw.trim().to_owned(), vec![]);
    };
    let text = raw[..i].trim().to_owned();
    let gaps = raw[i + GAPS_MARKER.len()..]
        .lines()
        .filter_map(parse_gap)
        .take(3)
        .collect();
    (text, gaps)
}

pub const GAP_OPTIONS: usize = 4;
const GAP_OPTION_CHARS: usize = 40;

/// Removes a list marker ("- ", "* ", "• ", "2. ", "3) ") but keeps a label
/// that merely starts with a digit, such as "3D style".
fn strip_bullet(line: &str) -> &str {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix(['-', '*', '•']) {
        return rest.trim_start();
    }
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 {
        let rest = &line[digits..];
        if let Some(rest) = rest.strip_prefix(['.', ')']) {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                return rest.trim_start();
            }
        }
    }
    line
}

/// One question line. The expected form is `Label | answer | answer`, but models
/// also pack several answers into one slot ("new product, new feature") or write
/// `Label: answer, answer`. Every answer becomes its own short chip.
fn parse_gap(line: &str) -> Option<Gap> {
    let line = strip_bullet(line);
    let (label, rest): (&str, Vec<&str>) = if line.contains('|') {
        let mut cells = line.split('|');
        (cells.next()?, cells.collect())
    } else {
        let (label, rest) = line.split_once(':')?;
        (label, vec![rest])
    };
    let label = label.trim().trim_end_matches(':').trim();
    let mut options: Vec<String> = Vec::new();
    for answer in rest.iter().flat_map(|cell| cell.split([',', ';'])) {
        let answer = answer
            .trim()
            .trim_matches(|c: char| c == '"' || c == '\'' || c == '“' || c == '”')
            .trim_end_matches('.')
            .trim();
        let fits = !answer.is_empty() && answer.chars().count() <= GAP_OPTION_CHARS;
        if fits && !options.iter().any(|o| o.eq_ignore_ascii_case(answer)) {
            options.push(answer.to_owned());
        }
        if options.len() == GAP_OPTIONS {
            break;
        }
    }
    (!label.is_empty() && label.chars().count() <= 40 && !options.is_empty()).then(|| Gap {
        label: label.to_owned(),
        options,
    })
}

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// Picks a profile from the frontmost app's bundle identifier and, for browsers,
/// the focused page's host. Both may be empty. Unknown apps get `General`.
pub fn profile_for(bundle: &str, host: &str) -> Profile {
    let host = host.trim().trim_start_matches("www.").to_ascii_lowercase();
    const HOSTS: &[(&str, Profile)] = &[
        ("chatgpt.com", Profile::Chat),
        ("chat.openai.com", Profile::Chat),
        ("claude.ai", Profile::Chat),
        ("gemini.google.com", Profile::Chat),
        ("perplexity.ai", Profile::Chat),
        ("chat.mistral.ai", Profile::Chat),
        ("copilot.microsoft.com", Profile::Chat),
        ("chat.deepseek.com", Profile::Chat),
        ("grok.com", Profile::Chat),
        ("bolt.new", Profile::Coding),
        ("lovable.dev", Profile::Coding),
        ("v0.dev", Profile::Coding),
        ("v0.app", Profile::Coding),
        ("replit.com", Profile::Coding),
        ("midjourney.com", Profile::Image),
        ("ideogram.ai", Profile::Image),
        ("leonardo.ai", Profile::Image),
        ("krea.ai", Profile::Image),
        ("firefly.adobe.com", Profile::Image),
        ("mail.google.com", Profile::Human),
        ("app.slack.com", Profile::Human),
        ("outlook.live.com", Profile::Human),
        ("outlook.office.com", Profile::Human),
        ("teams.microsoft.com", Profile::Human),
        ("web.whatsapp.com", Profile::Human),
        ("discord.com", Profile::Human),
    ];
    if let Some((_, p)) = HOSTS.iter().find(|(d, _)| host_matches(&host, d)) {
        return *p;
    }
    const APPS: &[(&str, Profile)] = &[
        ("chatgpt.exe", Profile::Chat),
        ("claude.exe", Profile::Chat),
        ("code.exe", Profile::Coding),
        ("cursor.exe", Profile::Coding),
        ("windsurf.exe", Profile::Coding),
        ("devenv.exe", Profile::Coding),
        ("slack.exe", Profile::Human),
        ("ms-teams.exe", Profile::Human),
        ("outlook.exe", Profile::Human),
        ("discord.exe", Profile::Human),
        ("com.openai.chat", Profile::Chat),
        ("com.anthropic.claudefordesktop", Profile::Chat),
        ("com.todesktop.230313mzl4w4u92", Profile::Coding), // Cursor
        ("com.microsoft.VSCode", Profile::Coding),
        ("com.microsoft.VSCodeInsiders", Profile::Coding),
        ("com.exafunction.windsurf", Profile::Coding),
        ("dev.zed.Zed", Profile::Coding),
        ("com.apple.dt.Xcode", Profile::Coding),
        ("com.tinyspeck.slackmacgap", Profile::Human),
        ("com.apple.mail", Profile::Human),
        ("com.apple.MobileSMS", Profile::Human),
        ("com.microsoft.teams2", Profile::Human),
        ("com.microsoft.Outlook", Profile::Human),
        ("ru.keepcoder.Telegram", Profile::Human),
        ("net.whatsapp.WhatsApp", Profile::Human),
        ("com.hnc.Discord", Profile::Human),
    ];
    if let Some((_, p)) = APPS.iter().find(|(b, _)| *b == bundle) {
        return *p;
    }
    if bundle.starts_with("com.jetbrains.") || bundle.starts_with("com.google.android.studio") {
        return Profile::Coding;
    }
    Profile::General
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_request_keeps_the_selected_text_as_the_only_user_message() {
        let text = "  fix \"login\" 🪄\n";
        let p = payload("provider/model", &Request::new(text));
        assert_eq!(p.as_object().unwrap().len(), 3);
        assert_eq!(p["messages"].as_array().unwrap().len(), 2);
        assert_eq!(p["messages"][1], json!({"role":"user","content":text}));
        let system = p["messages"][0]["content"].as_str().unwrap();
        assert!(system.starts_with(ROLE_AI));
        assert!(system.contains("<examples>"));
        assert!(!system.contains(GAPS_MARKER));
        assert!(!system.contains("user_context"));
    }

    #[test]
    fn stable_prefix_comes_first() {
        let base = system_prompt(&Request::new("x"));
        let r = Request {
            profile: Profile::Coding,
            spellbook: "I use Rust.",
            gaps: true,
            ..Request::new("x")
        };
        assert!(system_prompt(&r).starts_with(&base));
    }

    #[test]
    fn modes_and_profiles_change_the_rules() {
        let human = system_prompt(&Request {
            profile: Profile::Human,
            mode: Mode::Polish,
            gaps: true,
            ..Request::new("x")
        });
        assert!(human.starts_with(ROLE_HUMAN));
        assert!(!human.contains("another AI"));
        assert!(!human.contains(GAPS_MARKER));
        let spec = system_prompt(&Request {
            profile: Profile::Coding,
            mode: Mode::Spec,
            gaps: true,
            ..Request::new("x")
        });
        assert!(spec.contains("Done when") && spec.contains(CODING) && spec.contains(GAPS_MARKER));
        assert!(!spec.contains("<examples>"));
        let short = system_prompt(&Request {
            mode: Mode::Shorten,
            gaps: true,
            ..Request::new("x")
        });
        assert!(short.contains(SHORTEN) && !short.contains(GAPS_MARKER));
    }

    #[test]
    fn spellbook_and_clarifications_are_included_only_when_present() {
        let c = [
            Clarification {
                label: "Audience".into(),
                answer: "customers".into(),
            },
            Clarification {
                label: " ".into(),
                answer: "ignored".into(),
            },
        ];
        let s = system_prompt(&Request {
            spellbook: "  Backend engineer.  ",
            clarifications: &c,
            ..Request::new("x")
        });
        assert!(s.contains("<user_context>\nBackend engineer.\n</user_context>"));
        assert!(s.contains("- Audience: customers"));
        assert!(!s.contains("ignored"));
    }

    #[test]
    fn partial_markers_are_hidden_while_streaming() {
        assert_eq!(visible("Write a post."), "Write a post.");
        assert_eq!(visible("Write a post.\n<<<GA"), "Write a post.\n");
        assert_eq!(visible("Write a post.\n<<<GAPS>>>\nChan"), "Write a post.");
        assert_eq!(visible("a < b"), "a < b");
        assert_eq!(visible("café<"), "café");
    }

    #[test]
    fn gaps_are_parsed_leniently_and_never_leak_into_the_rewrite() {
        let raw = "Write an announcement.\n<<<GAPS>>>\nChannel | blog post | email | social post\n- Audience: | existing users | new prospects\nbroken line\nTone |\n4. A | b\nE | f";
        let (text, gaps) = split_gaps(raw);
        assert_eq!(text, "Write an announcement.");
        assert_eq!(gaps.len(), 3);
        assert_eq!(
            gaps[0],
            Gap {
                label: "Channel".into(),
                options: vec!["blog post".into(), "email".into(), "social post".into()]
            }
        );
        assert_eq!(gaps[1].label, "Audience");
        assert_eq!(gaps[2].label, "A");
        assert_eq!(split_gaps("  Plain.  "), ("Plain.".into(), vec![]));
        assert_eq!(split_gaps("<<<GAPS>>>\nA | b").0, "");
    }

    #[test]
    fn every_answer_becomes_its_own_short_chip() {
        let opts = |raw: &str| -> Vec<Vec<String>> {
            split_gaps(raw).1.into_iter().map(|g| g.options).collect()
        };
        // Seen in the packaged app: whole lists packed into single slots.
        let packed = "Write launch content.\n<<<GAPS>>>\nLaunch subject | new product, new feature, event, company milestone | product launch, feature launch, event opening\nFormat | social post; email | Email";
        assert_eq!(
            opts(packed),
            vec![
                vec!["new product", "new feature", "event", "company milestone"],
                vec!["social post", "email"],
            ]
        );
        // "Label: a, b" without pipes, quotes and full stops tidied.
        let (_, gaps) = split_gaps("X\n<<<GAPS>>>\nAudience: \"customers\", investors.\n");
        assert_eq!(
            gaps,
            vec![Gap {
                label: "Audience".into(),
                options: vec!["customers".into(), "investors".into()]
            }]
        );
        // Over-long answers are dropped rather than drawn as one huge chip.
        let long = "X\n<<<GAPS>>>\nGoal | a very long answer that is really a whole sentence of text | short";
        assert_eq!(opts(long), vec![vec!["short"]]);
        // Bullets go, but a label that starts with a digit stays whole.
        let (_, gaps) = split_gaps("X\n<<<GAPS>>>\n1) 3D style | low poly | realistic\n- 2024 plan | Q1 | Q2\n10. Size | small");
        let labels: Vec<_> = gaps.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, ["3D style", "2024 plan", "Size"]);
    }

    #[test]
    fn the_gaps_instruction_shows_one_answer_per_slot() {
        let s = system_prompt(&Request {
            gaps: true,
            ..Request::new("x")
        });
        assert!(s.contains("Audience | customers | investors | developers"));
        assert!(s.contains("Never put several choices in one slot"));
    }

    #[test]
    fn profiles_come_from_host_then_app() {
        assert_eq!(
            profile_for("com.google.Chrome", "chatgpt.com"),
            Profile::Chat
        );
        assert_eq!(
            profile_for("com.apple.Safari", "www.midjourney.com"),
            Profile::Image
        );
        assert_eq!(
            profile_for("com.google.Chrome", "mail.google.com"),
            Profile::Human
        );
        assert_eq!(
            profile_for("com.google.Chrome", "example.com"),
            Profile::General
        );
        assert_eq!(
            profile_for("com.todesktop.230313mzl4w4u92", ""),
            Profile::Coding
        );
        assert_eq!(profile_for("com.jetbrains.intellij", ""), Profile::Coding);
        assert_eq!(profile_for("com.tinyspeck.slackmacgap", ""), Profile::Human);
        assert_eq!(profile_for("", ""), Profile::General);
        assert_eq!(profile_for("x", "notclaude.ai"), Profile::General);
        assert_eq!(Mode::default_for(Profile::Human), Mode::Polish);
    }
}
