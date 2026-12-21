//! The Rewrite session: one popup's worth of state, from Capture through the
//! streamed Rewrite to Replace.
//!
//! Callers use `open`, `apply`, `invalidate`, `close` and `view`. The phase
//! machine, request ids, cancellation, Retry, and the Replace fallbacks stay
//! inside. The OS sits behind `Desktop` and OpenRouter behind `Rewriter`, so
//! tests drive the whole lifecycle with fakes and no Tauri app.

use crate::desktop::{Desktop, ReplaceOutcome};
use crate::locks::Lock;
use crate::preferences::{Override, Preferences};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use spellcraft_core::prompt::{self, Clarification, Gap, Mode, Profile};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};
use ts_rs::TS;

/// Where the popup is in its lifecycle.
#[derive(Serialize, Clone, Copy, Default, Debug, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// No popup session.
    #[default]
    #[serde(rename = "")]
    Idle,
    /// Waiting for the user to type or paste a prompt.
    Input,
    Streaming,
    Ready,
    Error,
}

/// What the popup shows. Published on every change, with a rising `revision`
/// within one `id`; a new request gets a new `id`.
#[derive(Serialize, Clone, Default, Debug, TS)]
pub struct View {
    pub id: u32,
    pub revision: u32,
    pub phase: Phase,
    pub text: String,
    pub error: String,
    pub replace: bool,
    pub lost: bool,
    pub manual: bool,
    /// The captured or typed input, for the popup's local diff.
    pub original: String,
    pub profile: Profile,
    pub mode: Mode,
    /// Open questions from the model; non-empty only when ready.
    pub gaps: Vec<Gap>,
    /// Answers applied to this rewrite so far.
    pub clarifications: Vec<Clarification>,
    /// Display name of the captured app; empty for manual input.
    pub app: String,
}

/// What the popup asks for.
#[derive(Debug, PartialEq)]
pub enum Action {
    Dismiss,
    Settings,
    /// Periodic check that the captured selection is still there.
    Check,
    Send(String),
    Retry,
    Mode(Mode),
    Profile(Profile),
    Clarify(Clarification),
    Copy,
    Replace,
    /// Replace without a writable target: edit the rewrite in the popup.
    Swap,
}

impl Action {
    /// Reads the popup's `(action, value)` pair. Unknown actions are errors.
    pub fn parse(name: &str, value: String) -> Result<Self, String> {
        Ok(match name {
            "dismiss" => Action::Dismiss,
            "settings" => Action::Settings,
            "check" => Action::Check,
            "send" => Action::Send(value),
            "retry" => Action::Retry,
            "mode" => Action::Mode(parse_name(&value).ok_or("Unknown mode.")?),
            "profile" => Action::Profile(parse_name(&value).ok_or("Unknown destination.")?),
            "clarify" => Action::Clarify(parse_clarification(&value)?),
            "copy" => Action::Copy,
            "replace" => Action::Replace,
            "swap" => Action::Swap,
            _ => return Err("Unknown action.".into()),
        })
    }
}

/// What the windows should do after an action.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    HidePopup,
    ShowSettings,
}

/// What opened the popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Shortcut,
    /// The floating Enhance button.
    Button,
    /// New Prompt: no capture.
    Manual,
}

pub type Outcome = Result<(String, Vec<Gap>), &'static str>;
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
/// Receives the visible rewrite so far.
pub type Update = Box<dyn Fn(&str) + Send + Sync>;
pub type Publish = Arc<dyn Fn(&View) + Send + Sync>;

/// Produces one streamed rewrite.
pub trait Rewriter: Send + Sync {
    fn rewrite(&self, key: String, payload: Value, update: Update) -> BoxFuture<Outcome>;
}

pub const NO_KEY: &str = "Add an OpenRouter key in Settings to enhance prompts.";
pub const NOT_REPLACED_MESSAGE: &str =
    "Couldn’t replace the text in the app. Copy the rewrite instead.";
pub const UNCONFIRMED_MESSAGE: &str =
    "Couldn’t confirm the change. Check the text in the app before pasting, or copy the rewrite.";

/// Parses a lowercase enum name such as a mode or destination.
pub fn parse_name<T: DeserializeOwned>(value: &str) -> Option<T> {
    serde_json::from_value(Value::String(value.into())).ok()
}

/// Reads and checks the user's answer to an open question.
fn parse_clarification(value: &str) -> Result<Clarification, String> {
    let c: Clarification = serde_json::from_str(value).map_err(|_| "Invalid answer.")?;
    let label = c.label.trim();
    let answer = c.answer.trim();
    if label.is_empty() || label.chars().count() > 40 {
        return Err("Questions need a label under 40 characters.".into());
    }
    if answer.is_empty() || answer.chars().count() > 200 {
        return Err("Answers must be 1 to 200 characters.".into());
    }
    Ok(Clarification {
        label: label.into(),
        answer: answer.into(),
    })
}

/// Adds an answer, replacing an earlier answer to the same question.
fn add_clarification(list: &mut Vec<Clarification>, next: Clarification) -> Result<(), String> {
    if let Some(existing) = list
        .iter_mut()
        .find(|c| c.label.eq_ignore_ascii_case(&next.label))
    {
        *existing = next;
    } else if list.len() >= 6 {
        return Err("You can answer up to 6 questions.".into());
    } else {
        list.push(next);
    }
    Ok(())
}

/// Questions the user already answered are not asked again.
fn open_gaps(gaps: Vec<Gap>, answered: &[Clarification]) -> Vec<Gap> {
    gaps.into_iter()
        .filter(|g| {
            !answered
                .iter()
                .any(|c| c.label.eq_ignore_ascii_case(&g.label))
        })
        .collect()
}

/// Keeps the whitespace that surrounded the original selection, so replacing
/// " fix the bug " inside "alpha fix the bug omega" does not glue words together.
fn fit_spacing(original: &str, rewrite: &str) -> String {
    let body = rewrite.trim();
    if body.is_empty() {
        return rewrite.to_string();
    }
    let lead = &original[..original.len() - original.trim_start().len()];
    let trail = &original[original.trim_end().len()..];
    if original.trim().is_empty() {
        return format!("{lead}{body}");
    }
    format!("{lead}{body}{trail}")
}

// The view holds profile, mode, clarifications and app; `bundle` stays private to Rust.
#[derive(Default)]
struct Session {
    view: View,
    input: String,
    bundle: String,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
}

impl Session {
    /// Cancels any request and starts a new id.
    fn reset(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
        let id = self.view.id.wrapping_add(1);
        self.view = View {
            id,
            ..Default::default()
        };
        self.input.clear();
        self.bundle.clear();
    }
    /// Whether a streamed update for request `id` still belongs on screen.
    fn accept(&self, id: u32) -> bool {
        self.view.id == id && self.view.phase == Phase::Streaming
    }
    fn can_edit(&self, id: u32) -> bool {
        self.view.id == id
            && self.view.phase == Phase::Ready
            && self.view.replace
            && !self.view.lost
    }
    /// After a Replace that did not complete. Returns false when no rewrite is showing.
    fn mark_replace_failed(&mut self, unconfirmed: bool) -> bool {
        if self.view.manual || self.view.phase != Phase::Ready {
            return false;
        }
        self.view.replace = false;
        self.view.lost = true;
        self.view.error = if unconfirmed {
            UNCONFIRMED_MESSAGE
        } else {
            NOT_REPLACED_MESSAGE
        }
        .into();
        true
    }
    /// Replace without a safe target field: the rewrite becomes the popup's own
    /// editable prompt, as a fresh manual entry that keeps destination and mode.
    /// Returns false (and changes nothing) unless a finished rewrite is showing.
    fn swap_into_input(&mut self) -> bool {
        if self.view.phase != Phase::Ready || self.view.text.trim().is_empty() {
            return false;
        }
        let text = std::mem::take(&mut self.view.text);
        let (profile, mode) = (self.view.profile, self.view.mode);
        self.reset();
        self.view.phase = Phase::Input;
        self.view.manual = true;
        self.view.text = text;
        self.view.profile = profile;
        self.view.mode = mode;
        true
    }
}

pub struct Rewrites {
    desktop: Arc<dyn Desktop>,
    prefs: Arc<Preferences>,
    rewriter: Arc<dyn Rewriter>,
    publish: Publish,
    session: Mutex<Session>,
}

// Lock order: session, then preferences. Preferences are never written while
// the session is locked.
impl Rewrites {
    pub fn new(
        desktop: Arc<dyn Desktop>,
        prefs: Arc<Preferences>,
        rewriter: Arc<dyn Rewriter>,
        publish: Publish,
    ) -> Self {
        Self {
            desktop,
            prefs,
            rewriter,
            publish,
            session: Mutex::default(),
        }
    }

    pub fn view(&self) -> View {
        self.session.guard().view.clone()
    }

    fn publish(&self, s: &mut Session) {
        s.view.revision += 1;
        (self.publish)(&s.view);
    }

    /// Starts a session: captures text and rewrites it, or waits for input.
    pub fn open(self: &Arc<Self>, trigger: Trigger) {
        let capture = match trigger {
            Trigger::Manual => None,
            Trigger::Shortcut => self.desktop.capture(false),
            Trigger::Button => self.desktop.capture(true),
        }
        .filter(|c| !c.text.trim().is_empty());
        let mut s = self.session.guard();
        s.reset();
        match capture {
            Some(c) => {
                let (profile, mode) = self.prefs.read(|p| {
                    let profile = p.profile_for(&c.context.bundle, &c.context.host);
                    (profile, p.mode_for(profile))
                });
                s.view.profile = profile;
                s.view.mode = mode;
                s.input = c.text;
                s.bundle = c.context.bundle;
                s.view.app = c.context.app;
                s.view.replace = c.writable;
                self.run(&mut s);
            }
            None => {
                self.desktop.clear();
                s.view.profile = Profile::General;
                s.view.mode = self.prefs.read(|p| p.mode_for(Profile::General));
                s.view.phase = Phase::Input;
                s.view.manual = true;
                self.publish(&mut s);
            }
        }
    }

    /// Ends the session, cancelling any request.
    pub fn close(&self) {
        self.desktop.clear();
        let mut s = self.session.guard();
        s.reset();
        self.publish(&mut s);
    }

    /// The captured selection changed: Replace may no longer write to it.
    pub fn invalidate(&self) {
        let mut s = self.session.guard();
        if !s.view.manual && s.view.phase != Phase::Idle {
            s.view.replace = false;
            s.view.lost = true;
            self.publish(&mut s);
        }
    }

    /// Applies a popup action to session `id`. Actions for an older session,
    /// or that the current phase does not allow, change nothing.
    pub fn apply(self: &Arc<Self>, id: u32, action: Action) -> Result<Effect, String> {
        let mut s = self.session.guard();
        if s.view.id != id {
            return Ok(Effect::None);
        }
        match action {
            Action::Dismiss => {
                drop(s);
                self.close();
                return Ok(Effect::HidePopup);
            }
            Action::Settings => return Ok(Effect::ShowSettings),
            Action::Check => {
                if !s.view.manual && !s.view.lost && s.view.phase != Phase::Idle {
                    drop(s);
                    if !self.desktop.valid() {
                        self.desktop.clear();
                        self.invalidate();
                    }
                }
            }
            Action::Send(text) => {
                if s.view.phase == Phase::Input && !text.trim().is_empty() {
                    s.input = text;
                    self.run(&mut s);
                }
            }
            Action::Retry => {
                if (s.view.phase == Phase::Ready && !s.view.lost) || s.view.phase == Phase::Error {
                    self.rerun(&mut s);
                }
            }
            Action::Mode(mode) => {
                let profile = s.view.profile;
                drop(s);
                self.prefs.update(|p| {
                    p.modes.insert(profile, mode);
                    Ok(())
                })?;
                let mut s = self.session.guard();
                if s.view.id == id {
                    s.view.mode = mode;
                    self.refresh(&mut s);
                }
            }
            Action::Profile(profile) => {
                let (bundle, app) = (s.bundle.clone(), s.view.app.clone());
                drop(s);
                if !bundle.is_empty() {
                    self.prefs.update(|p| {
                        p.overrides.insert(bundle, Override { profile, app });
                        Ok(())
                    })?;
                }
                let mode = self.prefs.read(|p| p.mode_for(profile));
                let mut s = self.session.guard();
                if s.view.id == id {
                    s.view.profile = profile;
                    s.view.mode = mode;
                    self.refresh(&mut s);
                }
            }
            Action::Clarify(answer) => {
                if s.view.phase == Phase::Ready {
                    add_clarification(&mut s.view.clarifications, answer)?;
                    self.rerun(&mut s);
                }
            }
            Action::Copy => {
                if s.view.phase == Phase::Ready && !self.desktop.copy(&s.view.text) {
                    return Err("Could not copy this rewrite.".into());
                }
            }
            Action::Replace => {
                if s.can_edit(id) {
                    let text = fit_spacing(&s.input, &s.view.text);
                    drop(s);
                    match self.desktop.replace(&text) {
                        ReplaceOutcome::Replaced => {
                            self.close();
                            return Ok(Effect::HidePopup);
                        }
                        outcome => {
                            log::info!("Replace did not complete: {outcome:?}");
                            self.desktop.clear();
                            self.replace_failed(outcome == ReplaceOutcome::Unconfirmed);
                        }
                    }
                }
            }
            // Replace when there is no field Spellcraft may write to (manual entry,
            // terminals, or a selection that changed): edit the rewrite in the popup.
            // Nothing is written to another app and the clipboard is untouched.
            Action::Swap => {
                if !s.can_edit(id) && s.swap_into_input() {
                    self.desktop.clear();
                    self.publish(&mut s);
                }
            }
        }
        Ok(Effect::None)
    }

    /// Replace did not finish: keep the rewrite on screen with Copy, and say what happened,
    /// so a failed write is never mistaken for a successful one.
    fn replace_failed(&self, unconfirmed: bool) {
        let mut s = self.session.guard();
        if s.mark_replace_failed(unconfirmed) {
            self.publish(&mut s);
        }
    }

    /// Starts streaming a rewrite of `s.input` under the current id.
    fn run(self: &Arc<Self>, s: &mut Session) {
        let (payload, wanted) = self.prefs.read(|prefs| {
            let spellbook = prefs.spellbook_for(s.view.profile);
            let request = prompt::Request {
                profile: s.view.profile,
                mode: s.view.mode,
                spellbook: &spellbook,
                clarifications: &s.view.clarifications,
                gaps: prefs.gaps,
                ..prompt::Request::new(&s.input)
            };
            (
                prompt::payload(&prefs.model, &request),
                request.wants_gaps(),
            )
        });
        let id = s.view.id;
        s.view.original = s.input.clone();
        s.view.phase = Phase::Streaming;
        s.view.text.clear();
        s.view.error.clear();
        s.view.gaps.clear();
        self.publish(s);
        let this = Arc::clone(self);
        s.task = Some(tauri::async_runtime::spawn(async move {
            let desktop = this.desktop.clone();
            let key = tauri::async_runtime::spawn_blocking(move || desktop.read_key())
                .await
                .ok()
                .flatten();
            let result = match key {
                None => Err(NO_KEY),
                Some(key) => {
                    let to = Arc::clone(&this);
                    let update: Update = Box::new(move |part| {
                        let mut s = to.session.guard();
                        if s.accept(id) {
                            s.view.text = part.into();
                            to.publish(&mut s);
                        }
                    });
                    this.rewriter.rewrite(key, payload, update).await
                }
            };
            let mut s = this.session.guard();
            if !s.accept(id) {
                return;
            }
            match result {
                Ok((text, gaps)) => {
                    s.view.phase = Phase::Ready;
                    s.view.text = text;
                    s.view.gaps = if wanted {
                        open_gaps(gaps, &s.view.clarifications)
                    } else {
                        vec![]
                    };
                }
                Err(message) => {
                    s.view.phase = Phase::Error;
                    s.view.error = message.into();
                    s.view.text.clear();
                }
            }
            this.publish(&mut s);
        }));
    }

    /// Runs the same input again with a fresh id, keeping where it goes and how it is rewritten.
    fn rerun(self: &Arc<Self>, s: &mut Session) {
        let input = std::mem::take(&mut s.input);
        let bundle = std::mem::take(&mut s.bundle);
        let v = s.view.clone();
        s.reset();
        s.input = input;
        s.bundle = bundle;
        s.view.replace = v.replace;
        s.view.manual = v.manual;
        s.view.lost = v.lost;
        s.view.profile = v.profile;
        s.view.mode = v.mode;
        s.view.clarifications = v.clarifications;
        s.view.app = v.app;
        self.run(s);
    }

    /// After a mode or destination change: rewrite again if there is a rewrite, else just show it.
    fn refresh(self: &Arc<Self>, s: &mut Session) {
        if matches!(s.view.phase, Phase::Streaming | Phase::Ready | Phase::Error) {
            self.rerun(s);
        } else {
            self.publish(s);
        }
    }

    /// Waits for every request started so far. Tests only.
    #[cfg(test)]
    fn settle(&self) {
        loop {
            // Take the handle in its own statement so the lock is released
            // before waiting: the task needs it to finish.
            let task = self.session.guard().task.take();
            let Some(task) = task else { break };
            let _ = tauri::async_runtime::block_on(task);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{fake::FakeDesktop, Capture, Context};
    use crate::preferences::temp_dir;
    use std::collections::VecDeque;
    use std::sync::mpsc;

    // ---- Session state (no requests) ----

    #[test]
    fn stale_streams_and_actions_are_ignored() {
        let mut s = Session::default();
        s.view.phase = Phase::Streaming;
        s.view.replace = true;
        assert!(s.accept(0));
        assert!(!s.can_edit(0));
        s.view.phase = Phase::Ready;
        assert!(s.can_edit(0));
        s.view.lost = true;
        assert!(!s.can_edit(0));
        s.reset();
        s.view.phase = Phase::Streaming;
        assert!(!s.accept(0));
        assert!(s.accept(1));
    }

    #[test]
    fn a_failed_replace_says_so_and_keeps_the_rewrite() {
        let mut s = Session::default();
        s.view.phase = Phase::Ready;
        s.view.replace = true;
        s.view.text = "Fix it.".into();
        assert!(s.mark_replace_failed(false));
        assert!(s.view.lost && !s.view.replace && !s.can_edit(0));
        assert_eq!(s.view.error, NOT_REPLACED_MESSAGE);
        assert_eq!(s.view.text, "Fix it.");
        assert!(s.mark_replace_failed(true));
        assert_eq!(s.view.error, UNCONFIRMED_MESSAGE);
        // A new request starts clean.
        s.reset();
        assert!(s.view.error.is_empty() && !s.view.lost);
        // Nothing to mark without a finished rewrite, or in a manual session.
        assert!(!s.mark_replace_failed(false));
        s.view.phase = Phase::Ready;
        s.view.manual = true;
        assert!(!s.mark_replace_failed(false));
    }

    #[test]
    fn replace_without_a_target_edits_the_rewrite_in_the_popup() {
        let mut s = Session::default();
        // Nothing to swap until a rewrite has finished.
        s.view.phase = Phase::Streaming;
        s.view.text = "Partial".into();
        assert!(!s.swap_into_input());
        assert_eq!(s.view.phase, Phase::Streaming);
        s.view.phase = Phase::Ready;
        s.view.text = "  ".into();
        assert!(!s.swap_into_input());
        // A finished rewrite becomes a fresh manual prompt, keeping destination and mode.
        s.input = "write something".into();
        s.bundle = "com.example.app".into();
        s.view.text = "Write a launch post.".into();
        s.view.profile = Profile::Coding;
        s.view.mode = Mode::Spec;
        s.view.app = "Cursor".into();
        s.view.lost = true;
        s.view.gaps = vec![Gap {
            label: "A".into(),
            options: vec!["b".into()],
        }];
        s.view.clarifications = vec![Clarification {
            label: "A".into(),
            answer: "b".into(),
        }];
        let id = s.view.id;
        assert!(s.swap_into_input());
        assert_eq!(s.view.id, id + 1);
        assert_eq!(s.view.phase, Phase::Input);
        assert!(s.view.manual && !s.view.replace && !s.view.lost);
        assert_eq!(s.view.text, "Write a launch post.");
        assert_eq!((s.view.profile, s.view.mode), (Profile::Coding, Mode::Spec));
        assert!(
            s.view.app.is_empty() && s.view.gaps.is_empty() && s.view.clarifications.is_empty()
        );
        assert!(s.input.is_empty() && s.bundle.is_empty());
    }

    #[test]
    fn replacement_keeps_surrounding_spacing() {
        // Leading space in the selection survives a trimmed rewrite.
        assert_eq!(fit_spacing(" fix the bug", "Fix it."), " Fix it.");
        // Trailing space too, and both together.
        assert_eq!(fit_spacing("fix the bug ", "Fix it."), "Fix it. ");
        assert_eq!(fit_spacing(" fix the bug ", "Fix it."), " Fix it. ");
        // Extra whitespace or newlines from the model are dropped.
        assert_eq!(fit_spacing("fix the bug", "\n  Fix it.\n"), "Fix it.");
        // Line breaks and tabs around the selection are kept exactly.
        assert_eq!(fit_spacing("\n\tfix\n\n", " Fix it. "), "\n\tFix it.\n\n");
        // Multi-byte text keeps working.
        assert_eq!(
            fit_spacing(" 修正 ", "修正してください"),
            " 修正してください "
        );
        // An empty rewrite is left alone.
        assert_eq!(fit_spacing(" fix ", ""), "");
    }

    #[test]
    fn clarifications_are_validated_and_replaced() {
        let mut list = vec![];
        let add = |list: &mut Vec<Clarification>, label: &str, answer: &str| {
            let value = serde_json::json!({"label":label,"answer":answer}).to_string();
            add_clarification(list, parse_clarification(&value)?)
        };
        assert!(add(&mut list, " Audience ", " customers ").is_ok());
        assert_eq!(
            list,
            [Clarification {
                label: "Audience".into(),
                answer: "customers".into()
            }]
        );
        assert!(add(&mut list, "audience", "investors").is_ok());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].answer, "investors");
        assert!(add(&mut list, "Tone", "   ").is_err());
        assert!(add(&mut list, "Tone", &"a".repeat(201)).is_err());
        assert!(add(&mut list, "", "x").is_err());
        assert!(add(&mut list, &"L".repeat(41), "x").is_err());
        assert!(parse_clarification("not json").is_err());
        assert!(parse_clarification(r#"{"label":"A"}"#).is_err());
        for i in 1..6 {
            assert!(add(&mut list, &format!("Q{i}"), "yes").is_ok());
        }
        assert_eq!(list.len(), 6);
        assert!(add(&mut list, "Q7", "yes").is_err());
        assert!(add(&mut list, "Q1", "no").is_ok());
        assert_eq!(list.len(), 6);
    }

    #[test]
    fn answered_gaps_are_not_asked_again() {
        let gaps = vec![
            Gap {
                label: "Audience".into(),
                options: vec!["a".into()],
            },
            Gap {
                label: "Tone".into(),
                options: vec!["b".into()],
            },
        ];
        let answered = [Clarification {
            label: "audience".into(),
            answer: "x".into(),
        }];
        let left = open_gaps(gaps, &answered);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].label, "Tone");
    }

    #[test]
    fn view_serializes_the_fields_the_popup_reads() {
        let v = serde_json::to_value(View::default()).unwrap();
        for k in [
            "id",
            "revision",
            "phase",
            "text",
            "error",
            "replace",
            "lost",
            "manual",
            "original",
            "profile",
            "mode",
            "gaps",
            "clarifications",
            "app",
        ] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert_eq!(v["phase"], "");
        assert_eq!(v["profile"], "general");
        assert_eq!(v["mode"], "clarify");
        let ready = View {
            phase: Phase::Ready,
            ..Default::default()
        };
        assert_eq!(serde_json::to_value(ready).unwrap()["phase"], "ready");
    }

    #[test]
    fn actions_parse_and_unknown_ones_are_errors() {
        assert_eq!(
            Action::parse("mode", "spec".into()),
            Ok(Action::Mode(Mode::Spec))
        );
        assert_eq!(
            Action::parse("profile", "coding".into()),
            Ok(Action::Profile(Profile::Coding))
        );
        assert_eq!(
            Action::parse("send", "fix it".into()),
            Ok(Action::Send("fix it".into()))
        );
        assert!(Action::parse("mode", "Spec".into()).is_err());
        assert!(Action::parse("profile", "robot".into()).is_err());
        assert!(Action::parse("clarify", "{}".into()).is_err());
        assert_eq!(
            Action::parse("explode", "".into()),
            Err("Unknown action.".into())
        );
    }

    // ---- The whole lifecycle, through the interface, with fakes ----

    enum Script {
        Reply(Vec<&'static str>, Outcome),
        /// Streams `parts`, then waits until the sender is dropped or sends.
        Hold(Vec<&'static str>, mpsc::Receiver<()>, Outcome),
    }

    #[derive(Default)]
    struct FakeRewriter {
        script: Mutex<VecDeque<Script>>,
        calls: Mutex<Vec<Value>>,
    }

    impl Rewriter for FakeRewriter {
        fn rewrite(&self, _key: String, payload: Value, update: Update) -> BoxFuture<Outcome> {
            self.calls.guard().push(payload);
            let next = self
                .script
                .guard()
                .pop_front()
                .unwrap_or(Script::Reply(vec![], Ok(("Rewritten.".into(), vec![]))));
            Box::pin(async move {
                match next {
                    Script::Reply(parts, outcome) => {
                        parts.iter().for_each(|p| update(p));
                        outcome
                    }
                    Script::Hold(parts, gate, outcome) => {
                        parts.iter().for_each(|p| update(p));
                        let _ = tauri::async_runtime::spawn_blocking(move || gate.recv()).await;
                        outcome
                    }
                }
            })
        }
    }

    struct Harness {
        rewrites: Arc<Rewrites>,
        desktop: Arc<FakeDesktop>,
        rewriter: Arc<FakeRewriter>,
        prefs: Arc<Preferences>,
        published: Arc<Mutex<Vec<View>>>,
    }

    impl Harness {
        fn new(name: &str, desktop: Arc<FakeDesktop>) -> Self {
            let prefs = Arc::new(Preferences::default());
            prefs.load(temp_dir(name).join("preferences.json"));
            let rewriter = Arc::new(FakeRewriter::default());
            let published = Arc::new(Mutex::new(vec![]));
            let sink = published.clone();
            let rewrites = Arc::new(Rewrites::new(
                desktop.clone(),
                prefs.clone(),
                rewriter.clone(),
                Arc::new(move |v: &View| sink.guard().push(v.clone())),
            ));
            Harness {
                rewrites,
                desktop,
                rewriter,
                prefs,
                published,
            }
        }
        fn script(&self, s: Script) {
            self.rewriter.script.guard().push_back(s);
        }
        fn act(&self, action: Action) -> Result<Effect, String> {
            let id = self.rewrites.view().id;
            let effect = self.rewrites.apply(id, action);
            self.rewrites.settle();
            effect
        }
        fn phases(&self) -> Vec<Phase> {
            self.published.guard().iter().map(|v| v.phase).collect()
        }
    }

    fn wait_until(done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("timed out waiting");
    }

    fn selection(text: &str, writable: bool) -> Arc<FakeDesktop> {
        let text = text.to_string();
        FakeDesktop::new(move |s| {
            s.capture = Some(Capture {
                text,
                context: Context {
                    bundle: "com.google.Chrome".into(),
                    host: "chatgpt.com".into(),
                    app: "Google Chrome".into(),
                },
                writable,
            })
        })
    }

    #[test]
    fn a_shortcut_streams_a_rewrite_for_the_detected_destination() {
        let h = Harness::new("stream", selection(" fix login ", true));
        h.script(Script::Reply(
            vec!["Fix", "Fix the login"],
            Ok(("Fix the login bug.".into(), vec![])),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        let v = h.rewrites.view();
        assert_eq!(v.phase, Phase::Ready);
        assert_eq!(v.text, "Fix the login bug.");
        assert_eq!((v.profile, v.mode), (Profile::Chat, Mode::Clarify));
        assert_eq!(v.app, "Google Chrome");
        assert_eq!(v.original, " fix login ");
        assert!(v.replace && !v.manual);
        assert_eq!(
            h.phases(),
            [
                Phase::Streaming,
                Phase::Streaming,
                Phase::Streaming,
                Phase::Ready
            ]
        );
        // Revisions only rise within one id.
        let revisions: Vec<u32> = h.published.guard().iter().map(|v| v.revision).collect();
        assert!(revisions.windows(2).all(|w| w[0] < w[1]));
        // The request carries the chosen model and only the captured text.
        let calls = h.rewriter.calls.guard();
        assert_eq!(calls[0]["model"], h.prefs.get().model);
        assert!(!calls[0].to_string().contains("Google Chrome"));
    }

    #[test]
    fn without_a_key_the_popup_says_how_to_add_one() {
        let desktop = selection("fix login", true);
        desktop.state().key = None;
        let h = Harness::new("nokey", desktop);
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        let v = h.rewrites.view();
        assert_eq!((v.phase, v.error.as_str()), (Phase::Error, NO_KEY));
        assert!(h.rewriter.calls.guard().is_empty());
    }

    #[test]
    fn nothing_selected_opens_an_input_box_and_send_rewrites_it() {
        let h = Harness::new("manual", FakeDesktop::new(|_| ()));
        h.rewrites.open(Trigger::Shortcut);
        let v = h.rewrites.view();
        assert_eq!(v.phase, Phase::Input);
        assert!(v.manual && !v.replace);
        assert_eq!(h.desktop.state().clears, 1);
        // Blank input is ignored.
        h.act(Action::Send("   ".into())).unwrap();
        assert_eq!(h.rewrites.view().phase, Phase::Input);
        h.act(Action::Send("draft a post".into())).unwrap();
        let v = h.rewrites.view();
        assert_eq!((v.phase, v.text.as_str()), (Phase::Ready, "Rewritten."));
        // A manual rewrite has no target, so Replace is ignored and Swap edits it in place.
        h.act(Action::Replace).unwrap();
        assert!(h.desktop.state().replaced.is_empty());
        let id = h.rewrites.view().id;
        h.act(Action::Swap).unwrap();
        let v = h.rewrites.view();
        assert_eq!(
            (v.phase, v.text.as_str(), v.id),
            (Phase::Input, "Rewritten.", id + 1)
        );
    }

    #[test]
    fn dismissing_mid_stream_cancels_and_late_chunks_never_show() {
        let h = Harness::new("cancel", selection("fix login", true));
        let (release, gate) = mpsc::channel();
        h.script(Script::Hold(
            vec!["Fix"],
            gate,
            Ok(("Late rewrite.".into(), vec![])),
        ));
        h.rewrites.open(Trigger::Shortcut);
        // Wait until the request is in flight.
        wait_until(|| h.rewriter.calls.guard().len() == 1);
        // Retry is not allowed while streaming.
        let id = h.rewrites.view().id;
        assert_eq!(h.rewrites.apply(id, Action::Retry), Ok(Effect::None));
        assert_eq!(h.rewriter.calls.guard().len(), 1);
        assert_eq!(h.rewrites.apply(id, Action::Dismiss), Ok(Effect::HidePopup));
        let _ = release.send(());
        h.rewrites.settle();
        let v = h.rewrites.view();
        assert_eq!((v.phase, v.id), (Phase::Idle, id + 1));
        assert!(h
            .published
            .guard()
            .iter()
            .all(|v| v.text != "Late rewrite."));
        // An action addressed to the old session is ignored.
        assert_eq!(h.rewrites.apply(id, Action::Copy), Ok(Effect::None));
        assert!(h.desktop.state().copied.is_empty());
    }

    #[test]
    fn retry_after_an_error_runs_the_same_input_under_a_new_id() {
        let h = Harness::new("retry", selection("fix login", true));
        h.script(Script::Reply(
            vec![],
            Err("OpenRouter is busy. Wait a moment and retry."),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        let first = h.rewrites.view();
        assert_eq!(first.phase, Phase::Error);
        h.act(Action::Retry).unwrap();
        let v = h.rewrites.view();
        assert_eq!((v.phase, v.id), (Phase::Ready, first.id + 1));
        assert!(v.replace && v.error.is_empty());
        let calls = h.rewriter.calls.guard();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], calls[1]);
    }

    #[test]
    fn replace_writes_with_spacing_and_closes() {
        let desktop = selection(" fix login ", true);
        desktop.state().replace = ReplaceOutcome::Replaced;
        let h = Harness::new("replace", desktop);
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        assert_eq!(h.act(Action::Replace), Ok(Effect::HidePopup));
        assert_eq!(h.desktop.state().replaced, [" Rewritten. "]);
        assert_eq!(h.rewrites.view().phase, Phase::Idle);
    }

    #[test]
    fn a_failed_or_unconfirmed_replace_keeps_the_rewrite_and_says_why() {
        for (outcome, message) in [
            (ReplaceOutcome::NotReplaced, NOT_REPLACED_MESSAGE),
            (ReplaceOutcome::Unconfirmed, UNCONFIRMED_MESSAGE),
        ] {
            let desktop = selection("fix login", true);
            desktop.state().replace = outcome;
            let h = Harness::new("replace-fail", desktop);
            h.rewrites.open(Trigger::Shortcut);
            h.rewrites.settle();
            assert_eq!(h.act(Action::Replace), Ok(Effect::None));
            let v = h.rewrites.view();
            assert_eq!((v.phase, v.error.as_str()), (Phase::Ready, message));
            assert!(v.lost && !v.replace);
            assert_eq!(v.text, "Rewritten.");
            // A second Replace never writes again.
            h.act(Action::Replace).unwrap();
            assert_eq!(h.desktop.state().replaced.len(), 1);
        }
    }

    #[test]
    fn a_changed_selection_blocks_replace() {
        let h = Harness::new("check", selection("fix login", true));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        h.act(Action::Check).unwrap();
        assert!(!h.rewrites.view().lost);
        h.desktop.state().valid = false;
        h.act(Action::Check).unwrap();
        let v = h.rewrites.view();
        assert!(v.lost && !v.replace);
        h.act(Action::Replace).unwrap();
        assert!(h.desktop.state().replaced.is_empty());
        // Copy still works.
        h.act(Action::Copy).unwrap();
        assert_eq!(h.desktop.state().copied, ["Rewritten."]);
        h.desktop.state().copy_ok = false;
        assert!(h.act(Action::Copy).is_err());
    }

    #[test]
    fn mode_and_destination_changes_are_remembered_and_rerun() {
        let h = Harness::new("mode", selection("fix login", true));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        h.act(Action::Mode(Mode::Spec)).unwrap();
        assert_eq!(h.prefs.get().modes.get(&Profile::Chat), Some(&Mode::Spec));
        assert_eq!(h.rewrites.view().mode, Mode::Spec);
        h.act(Action::Profile(Profile::Coding)).unwrap();
        let o = &h.prefs.get().overrides["com.google.Chrome"];
        assert_eq!(
            (o.profile, o.app.as_str()),
            (Profile::Coding, "Google Chrome")
        );
        let v = h.rewrites.view();
        assert_eq!(
            (v.profile, v.mode, v.phase),
            (Profile::Coding, Mode::Clarify, Phase::Ready)
        );
        assert_eq!(h.rewriter.calls.guard().len(), 3);
        // The next capture from the same app uses the remembered destination.
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        assert_eq!(h.rewrites.view().profile, Profile::Coding);
    }

    #[test]
    fn clarifying_answers_rerun_and_answered_questions_disappear() {
        let h = Harness::new("clarify", selection("write a post", true));
        let gaps = vec![
            Gap {
                label: "Audience".into(),
                options: vec!["customers".into()],
            },
            Gap {
                label: "Tone".into(),
                options: vec!["casual".into()],
            },
        ];
        h.script(Script::Reply(
            vec![],
            Ok(("Write a post.".into(), gaps.clone())),
        ));
        h.script(Script::Reply(
            vec![],
            Ok(("Write a post for customers.".into(), gaps)),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        assert_eq!(h.rewrites.view().gaps.len(), 2);
        let answer = Clarification {
            label: "audience".into(),
            answer: "customers".into(),
        };
        h.act(Action::Clarify(answer)).unwrap();
        let v = h.rewrites.view();
        assert_eq!(v.text, "Write a post for customers.");
        assert_eq!(
            v.gaps.iter().map(|g| g.label.as_str()).collect::<Vec<_>>(),
            ["Tone"]
        );
        assert!(h.rewriter.calls.guard()[1]
            .to_string()
            .contains("customers"));
    }

    #[test]
    fn invalidate_and_settings_and_close() {
        let h = Harness::new("misc", selection("fix login", true));
        // Nothing to invalidate without a session.
        h.rewrites.invalidate();
        assert!(h.published.guard().is_empty());
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        h.rewrites.invalidate();
        assert!(h.rewrites.view().lost);
        assert_eq!(h.act(Action::Settings), Ok(Effect::ShowSettings));
        assert_eq!(h.act(Action::Dismiss), Ok(Effect::HidePopup));
        assert_eq!(h.rewrites.view().phase, Phase::Idle);
    }
}
