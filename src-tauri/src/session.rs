//! The Rewrite session: one popup's worth of state, from Capture through the
//! streamed Rewrite to Replace.
//!
//! Callers use `open`, `apply`, `invalidate`, `close` and `view`. The phase
//! machine, request ids, cancellation, Retry, and the Replace fallbacks stay
//! inside. The OS sits behind `Desktop` and OpenRouter behind `Rewriter`, so
//! tests drive the whole lifecycle with fakes and no Tauri app.

use crate::desktop::{Desktop, ReplaceOutcome};
use crate::locks::Lock;
use crate::preferences::{override_key, Override, Preferences};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use spellcraft_core::{
    change::{self, Change},
    compose,
    prompt::{
        self, Clarification, DataPolicy, Gap, Mode, Profile, Reply, RetryContext, RetryDirective,
    },
    redact::{self, SecretVault},
    sse::StreamPhase,
    verify::{self, Violation},
};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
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

/// Minimal project entry sent to the popup switcher; notes stay in Settings.
#[derive(Serialize, Clone, Debug, PartialEq, Eq, TS)]
pub struct ProjectChoice {
    pub id: String,
    pub name: String,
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
    /// The rewrite goes straight into the app. Only a small indicator shows.
    pub direct: bool,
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
    // Deterministic post-rewrite warnings (dropped anchors, mode violations).
    pub warnings: Vec<Violation>,
    // Number of distinct secrets redacted before sending to the model.
    pub masked_secrets: u32,
    // Current streaming phase while `phase == Phase::Streaming`; `Idle` otherwise.
    pub stream_phase: StreamPhase,
    /// How much the rewrite changed the input; meaningful only when ready.
    pub change: Change,
    /// Assumptions the rewrite relies on; non-empty only when ready.
    pub assumptions: Vec<String>,
    /// Assumptions the user rejected for this session.
    pub rejected: Vec<String>,
    /// Saved projects available in the popup switcher.
    pub projects: Vec<ProjectChoice>,
    /// Active project id; empty means none.
    pub project: String,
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
    Repair,
    Mode(Mode),
    Profile(Profile),
    Project(String),
    Clarify(Clarification),
    ClarifyBatch(Vec<Clarification>),
    Unclarify(String),
    Reject(String),
    Unreject(String),
    Copy(Option<String>),
    Replace(Option<String>),
    /// Replace without a writable target: edit the rewrite in the popup.
    Swap(Option<String>),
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
            "repair" => Action::Repair,
            "mode" => Action::Mode(parse_name(&value).ok_or("Unknown mode.")?),
            "profile" => Action::Profile(parse_name(&value).ok_or("Unknown destination.")?),
            "project" => Action::Project(value.trim().to_owned()),
            "clarify" => Action::Clarify(parse_clarification(&value)?),
            "clarify_batch" => Action::ClarifyBatch(parse_clarification_batch(&value)?),
            "unclarify" => Action::Unclarify(parse_unclarify(&value)?),
            "reject" => Action::Reject(parse_assumption(&value)?),
            "unreject" => Action::Unreject(parse_assumption(&value)?),
            "copy" => Action::Copy(non_empty(value)),
            "replace" => Action::Replace(non_empty(value)),
            "swap" => Action::Swap(non_empty(value)),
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

/// How a direct replacement ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Finish {
    /// Cancelled, or already finished.
    Stale,
    /// The app holds the rewrite.
    Replaced,
    /// The input needed no changes; nothing was written and clipboard/selection stayed untouched.
    Unchanged,
    /// Nothing was replaced, or that could not be confirmed. Show the popup, with
    /// keyboard focus only when the user is still where they pressed the shortcut.
    Review { focus: bool },
}

/// What opened the popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Shortcut,
    /// The shortcut that replaces the selection without a popup.
    Direct,
    /// The floating Enhance button.
    Button,
    /// New Prompt: no capture.
    Manual,
}

pub type Outcome = Result<Reply, &'static str>;
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
/// Receives the visible rewrite so far and the current stream phase.
pub type Update = Box<dyn Fn(&str, StreamPhase) + Send + Sync>;
pub type Publish = Arc<dyn Fn(&View) + Send + Sync>;

/// Produces one streamed rewrite.
pub trait Rewriter: Send + Sync {
    fn rewrite(
        &self,
        key: String,
        payload: Value,
        fallback_without_reasoning: Option<Value>,
        update: Update,
    ) -> BoxFuture<Outcome>;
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

fn non_empty(value: String) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

fn chosen_text<'a>(override_text: &'a Option<String>, fallback: &'a str) -> &'a str {
    override_text
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(fallback)
}

/// Builds Copy/Replace/Swap output: restores placeholders only inside the
/// rewrite, never over evidence, and never emits an attachment without a rewrite.
fn output_text(
    override_text: &Option<String>,
    rewrite: &str,
    vault: &SecretVault,
    clarifications: &[Clarification],
) -> Option<String> {
    let chosen = chosen_text(override_text, rewrite);
    if chosen.trim().is_empty() {
        return None;
    }
    let restored = redact::restore(chosen, vault).text;
    if restored.trim().is_empty() {
        return None;
    }
    Some(compose::attach(&restored, clarifications))
}

fn validate_clarification(c: Clarification) -> Result<Clarification, String> {
    let label = c.label.trim();
    if label.is_empty() || label.chars().count() > 40 {
        return Err("Questions need a label under 40 characters.".into());
    }
    if c.evidence {
        if c.answer.trim().is_empty() {
            return Err("Paste the evidence before attaching.".into());
        }
        if c.answer.chars().count() > prompt::EVIDENCE_LIMIT {
            return Err("Evidence must be 8,000 characters or fewer.".into());
        }
        // Preserve indentation and blank lines; mask credentials before View stores it.
        return Ok(Clarification {
            label: redact::mask_context(label),
            answer: redact::mask_context(&c.answer),
            evidence: true,
        });
    }
    let answer = c.answer.trim();
    if answer.is_empty() || answer.chars().count() > prompt::ANSWER_LIMIT {
        return Err("Answers must be 1 to 200 characters.".into());
    }
    Ok(Clarification {
        label: redact::mask_context(label),
        answer: redact::mask_context(answer),
        evidence: false,
    })
}

/// Reads and checks the user's answer to an open question.
fn parse_clarification(value: &str) -> Result<Clarification, String> {
    let c: Clarification = serde_json::from_str(value).map_err(|_| "Invalid answer.")?;
    validate_clarification(c)
}

/// Reads and checks a JSON array of answers to open questions.
fn parse_clarification_batch(value: &str) -> Result<Vec<Clarification>, String> {
    let items: Vec<Clarification> = serde_json::from_str(value).map_err(|_| "Invalid answer.")?;
    items.into_iter().map(validate_clarification).collect()
}

/// Reads a clarification label to remove.
fn parse_unclarify(value: &str) -> Result<String, String> {
    let label = value.trim();
    if label.is_empty() || label.chars().count() > 40 {
        return Err("Questions need a label under 40 characters.".into());
    }
    Ok(label.into())
}

/// Reads an assumption text to reject or restore.
fn parse_assumption(value: &str) -> Result<String, String> {
    let text = value.trim();
    if text.is_empty() {
        return Err("Invalid assumption.".into());
    }
    Ok(text.into())
}

/// Adds an answer, replacing an earlier answer to the same question.
fn add_clarification(list: &mut Vec<Clarification>, next: Clarification) -> Result<(), String> {
    let mut candidate = list.clone();
    if let Some(existing) = candidate
        .iter_mut()
        .find(|c| c.label.eq_ignore_ascii_case(&next.label))
    {
        *existing = next;
    } else if candidate.len() >= 6 {
        return Err("You can answer up to 6 questions.".into());
    } else {
        candidate.push(next);
    }
    if candidate.iter().filter(|c| c.evidence).count() > prompt::EVIDENCE_MAX {
        return Err("You can attach up to 2 evidence items.".into());
    }
    *list = candidate;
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

/// Assumptions the user already rejected are never listed again.
fn open_assumptions(assumptions: Vec<String>, rejected: &[String]) -> Vec<String> {
    assumptions
        .into_iter()
        .filter(|a| {
            let t = a.trim();
            !t.is_empty() && !rejected.iter().any(|r| r.trim().eq_ignore_ascii_case(t))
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

#[derive(Clone, PartialEq, Eq)]
struct CacheKey {
    profile: Profile,
    mode: Mode,
    clarifications: Vec<Clarification>,
    rejected: Vec<String>,
    model: String,
    spellbook: String,
    gaps_enabled: bool,
    data_policy: DataPolicy,
}

#[derive(Clone)]
struct CacheEntry {
    text: String,
    change: Change,
    gaps: Vec<Gap>,
    assumptions: Vec<String>,
    warnings: Vec<Violation>,
}

// The view holds profile, mode, clarifications and app; `bundle`, `host`,
// `vault`, retry state, and transient memoization cache stay private to Rust.
#[derive(Default)]
struct Session {
    view: View,
    input: String,
    bundle: String,
    host: String,
    vault: SecretVault,
    last_rewrite: String,
    last_warnings: Vec<Violation>,
    cache: Vec<(CacheKey, CacheEntry)>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
    /// When the last direct replacement was written (or finished unchanged).
    replaced: Option<Instant>,
    /// When the last direct replacement returned `Unchanged`, and a hash of its input,
    /// so a late cancel press on the same selection does not start another paid rewrite.
    unchanged: Option<(Instant, u64)>,
}

fn input_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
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
        self.host.clear();
        self.vault = SecretVault::default();
        self.last_rewrite.clear();
        self.last_warnings.clear();
        self.cache.clear();
    }
    fn cache_get(&self, key: &CacheKey) -> Option<&CacheEntry> {
        self.cache.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    fn cache_put(&mut self, key: CacheKey, entry: CacheEntry) {
        if let Some((_, existing)) = self.cache.iter_mut().find(|(k, _)| k == &key) {
            *existing = entry;
        } else {
            self.cache.push((key, entry));
        }
    }
    fn cache_evict(&mut self, key: &CacheKey) {
        self.cache.retain(|(k, _)| k != key);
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
    fn swap_into_input(&mut self, text: String) -> bool {
        if self.view.phase != Phase::Ready || text.trim().is_empty() {
            return false;
        }
        let (profile, mode) = (self.view.profile, self.view.mode);
        self.reset();
        self.view.phase = Phase::Input;
        self.view.stream_phase = StreamPhase::Idle;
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

    fn sync_projects(&self, s: &mut Session) {
        let (projects, project) = self.prefs.read(|p| {
            let list = p
                .projects
                .iter()
                .map(|proj| ProjectChoice {
                    id: proj.id.clone(),
                    name: proj.name.clone(),
                })
                .collect();
            (list, p.active_project_id().to_owned())
        });
        s.view.projects = projects;
        s.view.project = project;
    }

    fn allows_evidence(&self, s: &Session) -> bool {
        s.view.profile == Profile::Coding
            && matches!(s.view.mode, Mode::Clarify | Mode::Spec)
            && !s.view.direct
            && self.prefs.read(|p| p.gaps)
    }

    /// Starts a session: captures text and rewrites it, or waits for input.
    /// False when the press only came too late to cancel a direct replacement.
    pub fn open(self: &Arc<Self>, trigger: Trigger) -> bool {
        let capture = match trigger {
            Trigger::Manual => None,
            Trigger::Shortcut | Trigger::Direct => self.desktop.capture(false),
            Trigger::Button => self.desktop.capture(true),
        }
        .filter(|c| !c.text.trim().is_empty());
        let mut s = self.session.guard();
        // A caret follows a finished replacement, and an unchanged selection stays selected.
        // In either case, ignore a late press meant to cancel; a new selection starts fresh.
        let late_replace = !capture.as_ref().is_some_and(|c| c.selected)
            && s.replaced
                .is_some_and(|at| at.elapsed() < Duration::from_millis(1500));
        let late_unchanged = capture.as_ref().is_some_and(|c| {
            let h = input_hash(&c.text);
            s.unchanged
                .is_some_and(|(at, prev)| prev == h && at.elapsed() < Duration::from_millis(1500))
        });
        if trigger == Trigger::Direct && (late_replace || late_unchanged) {
            log::info!("Ignored a press right after a direct replacement");
            self.desktop.clear();
            return false;
        }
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
                s.host = c.context.host;
                s.view.app = c.context.app;
                s.view.replace = c.writable;
                // Without a selection to replace, show the rewrite before anything changes.
                s.view.direct = trigger == Trigger::Direct && c.writable && c.selected;
                self.sync_projects(&mut s);
                self.run(&mut s, None);
            }
            None => {
                self.desktop.clear();
                s.view.profile = Profile::General;
                s.view.mode = self.prefs.read(|p| p.mode_for(Profile::General));
                s.view.phase = Phase::Input;
                s.view.stream_phase = StreamPhase::Idle;
                s.view.manual = true;
                self.sync_projects(&mut s);
                self.publish(&mut s);
            }
        }
        true
    }

    /// Ends the session, cancelling any request.
    pub fn close(&self) {
        self.desktop.clear();
        let mut s = self.session.guard();
        s.reset();
        self.publish(&mut s);
    }

    /// Whether a direct replacement is under way.
    pub fn direct(&self) -> bool {
        self.session.guard().view.direct
    }

    /// Finishes direct replacement `id` once its request has ended: writes the
    /// rewrite over the selection, or turns the session into an ordinary popup.
    pub fn finish_direct(self: &Arc<Self>, id: u32) -> Finish {
        let mut s = self.session.guard();
        if s.view.id != id || !s.view.direct || s.view.phase == Phase::Streaming {
            return Finish::Stale;
        }
        if s.view.phase == Phase::Ready && s.view.change == Change::Unchanged {
            // Write nothing and leave selection and clipboard untouched.
            let hash = input_hash(&s.input);
            drop(s);
            self.close();
            let now = Instant::now();
            let mut s = self.session.guard();
            s.replaced = Some(now);
            s.unchanged = Some((now, hash));
            return Finish::Unchanged;
        }
        s.view.direct = false;
        self.publish(&mut s);
        // Nobody has read this rewrite yet. If it lost a link, a number or a
        // masked credential, let the user look at it first.
        let dropped = s
            .view
            .warnings
            .iter()
            .any(|w| matches!(w, Violation::DroppedAnchor { .. }));
        let write = s.view.phase == Phase::Ready && !dropped;
        let lost = s.view.lost;
        drop(s);
        if lost || !self.desktop.valid() {
            self.desktop.clear();
            self.invalidate();
            return Finish::Review { focus: false };
        }
        if write && self.apply(id, Action::Replace(None)) == Ok(Effect::HidePopup) {
            let mut s = self.session.guard();
            s.replaced = Some(Instant::now());
            s.unchanged = None;
            return Finish::Replaced;
        }
        Finish::Review { focus: true }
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
                    s.cache.clear();
                    s.last_rewrite.clear();
                    s.last_warnings.clear();
                    self.run(&mut s, None);
                }
            }
            Action::Retry => {
                if (s.view.phase == Phase::Ready && !s.view.lost) || s.view.phase == Phase::Error {
                    let key = self.cache_key(&s);
                    s.cache_evict(&key);
                    let directive = if s.last_rewrite.is_empty() {
                        None
                    } else {
                        Some(RetryDirective::AlternateAngle)
                    };
                    self.rerun(&mut s, directive);
                }
            }
            Action::Repair => {
                if s.view.phase == Phase::Ready && !s.last_rewrite.is_empty() {
                    let key = self.cache_key(&s);
                    s.cache_evict(&key);
                    self.rerun(&mut s, Some(RetryDirective::Repair));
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
                let (bundle, host, app) = (s.bundle.clone(), s.host.clone(), s.view.app.clone());
                drop(s);
                let key = override_key(&bundle, &host);
                if !key.is_empty() {
                    let label = if host.is_empty() {
                        app
                    } else if app.is_empty() {
                        host
                    } else {
                        format!("{app} ({host})")
                    };
                    self.prefs.update(|p| {
                        p.overrides.insert(
                            key,
                            Override {
                                profile,
                                app: label,
                            },
                        );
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
            Action::Project(project_id) => {
                drop(s);
                self.prefs.update(|p| p.use_project(&project_id))?;
                let mut s = self.session.guard();
                if s.view.id == id {
                    self.sync_projects(&mut s);
                    self.refresh(&mut s);
                }
            }
            Action::Clarify(answer) => {
                if s.view.phase == Phase::Ready {
                    if answer.evidence && !self.allows_evidence(&s) {
                        return Err(
                            "Evidence can only be attached for Coding in Clarify or Spec mode with questions on."
                                .into(),
                        );
                    }
                    add_clarification(&mut s.view.clarifications, answer)?;
                    self.rerun(&mut s, None);
                }
            }
            Action::ClarifyBatch(answers) => {
                if s.view.phase == Phase::Ready && !answers.is_empty() {
                    if answers.iter().any(|a| a.evidence) && !self.allows_evidence(&s) {
                        return Err(
                            "Evidence can only be attached for Coding in Clarify or Spec mode with questions on."
                                .into(),
                        );
                    }
                    let mut next = s.view.clarifications.clone();
                    for answer in answers {
                        add_clarification(&mut next, answer)?;
                    }
                    s.view.clarifications = next;
                    self.rerun(&mut s, None);
                }
            }
            Action::Unclarify(label) => {
                if s.view.phase == Phase::Ready {
                    let before = s.view.clarifications.len();
                    s.view
                        .clarifications
                        .retain(|c| !c.label.eq_ignore_ascii_case(&label));
                    if s.view.clarifications.len() != before {
                        self.rerun(&mut s, None);
                    }
                }
            }
            Action::Reject(text) => {
                if s.view.phase == Phase::Ready {
                    let Some(pos) = s.view.assumptions.iter().position(|a| a.trim() == text) else {
                        return Err("That assumption isn’t listed for this rewrite.".into());
                    };
                    if s.view.rejected.len() >= 6 {
                        return Err("You can reject up to 6 assumptions.".into());
                    }
                    let assumption = s.view.assumptions.remove(pos);
                    if !s
                        .view
                        .rejected
                        .iter()
                        .any(|r| r.trim().eq_ignore_ascii_case(assumption.trim()))
                    {
                        s.view.rejected.push(assumption);
                    }
                    self.rerun(&mut s, None);
                }
            }
            Action::Unreject(text) => {
                if s.view.phase == Phase::Ready {
                    let before = s.view.rejected.len();
                    s.view
                        .rejected
                        .retain(|r| !r.trim().eq_ignore_ascii_case(&text));
                    if s.view.rejected.len() != before {
                        self.rerun(&mut s, None);
                    }
                }
            }
            Action::Copy(override_text) => {
                if s.view.phase == Phase::Ready {
                    let Some(out) = output_text(
                        &override_text,
                        &s.view.text,
                        &s.vault,
                        &s.view.clarifications,
                    ) else {
                        return Err("There is no rewrite to copy.".into());
                    };
                    if !self.desktop.copy(&out) {
                        return Err("Could not copy this rewrite.".into());
                    }
                }
            }
            Action::Replace(override_text) => {
                if s.can_edit(id) {
                    let Some(out) = output_text(
                        &override_text,
                        &s.view.text,
                        &s.vault,
                        &s.view.clarifications,
                    ) else {
                        return Ok(Effect::None);
                    };
                    let text = fit_spacing(&s.input, &out);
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
            Action::Swap(override_text) => {
                if !s.can_edit(id) {
                    if let Some(out) = output_text(
                        &override_text,
                        &s.view.text,
                        &s.vault,
                        &s.view.clarifications,
                    ) {
                        if s.swap_into_input(out) {
                            self.sync_projects(&mut s);
                            self.desktop.clear();
                            self.publish(&mut s);
                        }
                    }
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

    fn cache_key(&self, s: &Session) -> CacheKey {
        self.prefs.read(|p| CacheKey {
            profile: s.view.profile,
            mode: s.view.mode,
            clarifications: s.view.clarifications.clone(),
            rejected: s.view.rejected.clone(),
            model: p.model.clone(),
            spellbook: redact::mask_context(&p.spellbook_for(s.view.profile)),
            // Nobody sees the questions when the rewrite goes straight into the app.
            gaps_enabled: p.gaps && !s.view.direct,
            data_policy: p.data_policy,
        })
    }

    /// Starts streaming a rewrite of `s.input` under the current id.
    fn run(self: &Arc<Self>, s: &mut Session, retry_directive: Option<RetryDirective>) {
        self.sync_projects(s);
        let (redacted_input, vault) = redact::redact(&s.input);
        s.vault = vault;
        s.view.masked_secrets = s.vault.len() as u32;
        let previous = redact::mask_context(&s.last_rewrite);
        let retry_ctx = retry_directive.and_then(|directive| {
            if s.last_rewrite.is_empty() {
                None
            } else {
                Some(RetryContext {
                    previous_rewrite: &previous,
                    violations: &s.last_warnings,
                    directive,
                })
            }
        });
        let profile = s.view.profile;
        let mode = s.view.mode;
        let cache_key = self.cache_key(s);
        let clarifications: Vec<_> = cache_key
            .clarifications
            .iter()
            .map(|c| Clarification {
                label: redact::mask_context(&c.label),
                answer: redact::mask_context(&c.answer),
                evidence: c.evidence,
            })
            .collect();
        let rejected: Vec<String> = cache_key
            .rejected
            .iter()
            .map(|r| redact::mask_context(r))
            .collect();
        let gaps_enabled = cache_key.gaps_enabled;
        let data_policy = cache_key.data_policy;
        let reasoning_effort = prompt::default_reasoning_effort(mode);
        let request = prompt::Request {
            profile,
            mode,
            spellbook: &cache_key.spellbook,
            clarifications: &clarifications,
            gaps: gaps_enabled,
            rejected: &rejected,
            data_policy,
            retry: retry_ctx,
            reasoning_effort,
            ..prompt::Request::new(&redacted_input)
        };
        let wanted = request.wants_gaps();
        let wants_evidence = request.wants_evidence();
        let payload = prompt::payload(&cache_key.model, &request);
        let fallback =
            reasoning_effort.map(|_| prompt::payload_without_reasoning(&cache_key.model, &request));
        let id = s.view.id;
        s.view.original = redacted_input.clone();
        s.view.phase = Phase::Streaming;
        s.view.stream_phase = StreamPhase::Idle;
        s.view.text.clear();
        s.view.error.clear();
        s.view.gaps.clear();
        s.view.assumptions.clear();
        s.view.warnings.clear();
        s.view.change = Change::Full;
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
                    let update: Update = Box::new(move |part, stream_phase| {
                        let mut s = to.session.guard();
                        if s.accept(id) {
                            s.view.text = part.into();
                            s.view.stream_phase = stream_phase;
                            to.publish(&mut s);
                        }
                    });
                    this.rewriter.rewrite(key, payload, fallback, update).await
                }
            };
            let mut s = this.session.guard();
            if !s.accept(id) {
                return;
            }
            match result {
                Ok(reply) => {
                    let change = change::measure(&redacted_input, &reply.text);
                    // Keep secrets redacted in View; Copy/Replace/Swap restore them verbatim.
                    let text = if change == Change::Unchanged {
                        redacted_input.clone()
                    } else {
                        reply.text
                    };
                    let verify_req = prompt::Request {
                        profile,
                        mode,
                        gaps: gaps_enabled,
                        rejected: &rejected,
                        data_policy,
                        ..prompt::Request::new(&redacted_input)
                    };
                    let mut warnings = verify::verify(&verify_req, &text, &reply.gaps);
                    for placeholder in s.vault.missing_from(&text) {
                        let warning = Violation::DroppedAnchor {
                            anchor: placeholder.into(),
                        };
                        if !warnings.contains(&warning) {
                            warnings.push(warning);
                        }
                    }
                    let view_gaps = if wanted {
                        open_gaps(reply.gaps, &s.view.clarifications)
                            .into_iter()
                            .filter(|g| wants_evidence || !g.evidence)
                            .collect()
                    } else {
                        vec![]
                    };
                    let view_assumptions = if wanted {
                        open_assumptions(reply.assumptions, &s.view.rejected)
                    } else {
                        vec![]
                    };
                    s.view.phase = Phase::Ready;
                    s.view.stream_phase = StreamPhase::Idle;
                    s.view.text = text.clone();
                    s.view.change = change;
                    s.view.gaps = view_gaps.clone();
                    s.view.assumptions = view_assumptions.clone();
                    s.view.warnings = warnings.clone();
                    s.last_rewrite = text.clone();
                    s.last_warnings = warnings.clone();
                    s.cache_put(
                        cache_key,
                        CacheEntry {
                            text,
                            change,
                            gaps: view_gaps,
                            assumptions: view_assumptions,
                            warnings,
                        },
                    );
                }
                Err(message) => {
                    s.view.phase = Phase::Error;
                    s.view.stream_phase = StreamPhase::Idle;
                    s.view.error = message.into();
                    s.view.text.clear();
                    s.view.gaps.clear();
                    s.view.assumptions.clear();
                    s.view.warnings.clear();
                    s.view.change = Change::Full;
                }
            }
            this.publish(&mut s);
        }));
    }

    /// Runs the same input again with a fresh id, keeping where it goes and how it is rewritten.
    fn rerun(self: &Arc<Self>, s: &mut Session, retry_directive: Option<RetryDirective>) {
        let input = std::mem::take(&mut s.input);
        let bundle = std::mem::take(&mut s.bundle);
        let host = std::mem::take(&mut s.host);
        let cache = std::mem::take(&mut s.cache);
        let last_rewrite = std::mem::take(&mut s.last_rewrite);
        let last_warnings = std::mem::take(&mut s.last_warnings);
        let v = s.view.clone();
        s.reset();
        s.input = input;
        s.bundle = bundle;
        s.host = host;
        s.cache = cache;
        s.last_rewrite = last_rewrite;
        s.last_warnings = last_warnings;
        s.view.replace = v.replace;
        s.view.manual = v.manual;
        s.view.lost = v.lost;
        s.view.profile = v.profile;
        s.view.mode = v.mode;
        s.view.clarifications = v.clarifications;
        s.view.rejected = v.rejected;
        s.view.app = v.app;
        s.view.projects = v.projects;
        s.view.project = v.project;
        self.run(s, retry_directive);
    }

    /// After a mode, destination, or project change: serve a transient cache hit immediately,
    /// rewrite again if there is a rewrite, else just show it.
    fn refresh(self: &Arc<Self>, s: &mut Session) {
        self.sync_projects(s);
        if matches!(s.view.phase, Phase::Streaming | Phase::Ready | Phase::Error) {
            let key = self.cache_key(s);
            if let Some(entry) = s.cache_get(&key).cloned() {
                if let Some(t) = s.task.take() {
                    t.abort();
                }
                s.view.id = s.view.id.wrapping_add(1);
                s.view.revision = 0;
                s.view.phase = Phase::Ready;
                s.view.stream_phase = StreamPhase::Idle;
                s.view.error.clear();
                s.view.text = entry.text.clone();
                s.view.change = entry.change;
                s.view.gaps = entry.gaps;
                s.view.assumptions = entry.assumptions;
                s.view.warnings = entry.warnings.clone();
                s.last_rewrite = entry.text;
                s.last_warnings = entry.warnings;
                self.publish(s);
            } else {
                self.rerun(s, None);
            }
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
        assert!(!s.swap_into_input("Partial".into()));
        assert_eq!(s.view.phase, Phase::Streaming);
        s.view.phase = Phase::Ready;
        s.view.text = "  ".into();
        assert!(!s.swap_into_input("  ".into()));
        // A finished rewrite becomes a fresh manual prompt, keeping destination and mode.
        s.input = "write something".into();
        s.bundle = "com.example.app".into();
        s.host = "example.com".into();
        s.view.text = "Write a launch post.".into();
        s.view.profile = Profile::Coding;
        s.view.mode = Mode::Spec;
        s.view.app = "Cursor".into();
        s.view.lost = true;
        s.view.gaps = vec![Gap {
            label: "A".into(),
            options: vec!["b".into()],
            evidence: false,
        }];
        s.view.clarifications = vec![Clarification {
            label: "A".into(),
            answer: "b".into(),
            evidence: false,
        }];
        let id = s.view.id;
        assert!(s.swap_into_input("Write a launch post.".into()));
        assert_eq!(s.view.id, id + 1);
        assert_eq!(s.view.phase, Phase::Input);
        assert_eq!(s.view.stream_phase, StreamPhase::Idle);
        assert!(s.view.manual && !s.view.replace && !s.view.lost);
        assert_eq!(s.view.text, "Write a launch post.");
        assert_eq!((s.view.profile, s.view.mode), (Profile::Coding, Mode::Spec));
        assert!(
            s.view.app.is_empty() && s.view.gaps.is_empty() && s.view.clarifications.is_empty()
        );
        assert!(s.input.is_empty() && s.bundle.is_empty() && s.host.is_empty());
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
                answer: "customers".into(),
                evidence: false,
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
                evidence: false,
            },
            Gap {
                label: "Tone".into(),
                options: vec!["b".into()],
                evidence: false,
            },
        ];
        let answered = [Clarification {
            label: "audience".into(),
            answer: "x".into(),
            evidence: false,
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
            "warnings",
            "masked_secrets",
            "stream_phase",
            "change",
            "assumptions",
            "rejected",
            "projects",
            "project",
        ] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert_eq!(v["phase"], "");
        assert_eq!(v["profile"], "general");
        assert_eq!(v["mode"], "clarify");
        assert_eq!(v["warnings"], serde_json::json!([]));
        assert_eq!(v["masked_secrets"], 0);
        assert_eq!(v["stream_phase"], "idle");
        assert_eq!(v["change"], "full");
        assert_eq!(v["assumptions"], serde_json::json!([]));
        assert_eq!(v["rejected"], serde_json::json!([]));
        assert_eq!(v["projects"], serde_json::json!([]));
        assert_eq!(v["project"], "");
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
        assert_eq!(Action::parse("repair", "".into()), Ok(Action::Repair));
        assert_eq!(
            Action::parse(
                "clarify_batch",
                r#"[{"label":"Audience","answer":"devs"},{"label":"Tone","answer":"terse"}]"#
                    .into()
            ),
            Ok(Action::ClarifyBatch(vec![
                Clarification {
                    label: "Audience".into(),
                    answer: "devs".into(),
                    evidence: false,
                },
                Clarification {
                    label: "Tone".into(),
                    answer: "terse".into(),
                    evidence: false,
                },
            ]))
        );
        assert_eq!(
            Action::parse("unclarify", " Audience ".into()),
            Ok(Action::Unclarify("Audience".into()))
        );
        assert_eq!(
            Action::parse("project", " p-1 ".into()),
            Ok(Action::Project("p-1".into()))
        );
        assert_eq!(
            Action::parse("project", "".into()),
            Ok(Action::Project("".into()))
        );
        assert_eq!(
            Action::parse("reject", " Keep old layout ".into()),
            Ok(Action::Reject("Keep old layout".into()))
        );
        assert_eq!(
            Action::parse("unreject", " Keep old layout ".into()),
            Ok(Action::Unreject("Keep old layout".into()))
        );
        assert!(Action::parse("reject", "   ".into()).is_err());
        assert!(Action::parse("unreject", "".into()).is_err());
        assert_eq!(Action::parse("copy", "".into()), Ok(Action::Copy(None)));
        assert_eq!(
            Action::parse("copy", "custom".into()),
            Ok(Action::Copy(Some("custom".into())))
        );
        assert_eq!(
            Action::parse("replace", "   ".into()),
            Ok(Action::Replace(None))
        );
        assert_eq!(
            Action::parse("replace", "edited".into()),
            Ok(Action::Replace(Some("edited".into())))
        );
        assert_eq!(Action::parse("swap", "".into()), Ok(Action::Swap(None)));
        assert_eq!(
            Action::parse("swap", "edited".into()),
            Ok(Action::Swap(Some("edited".into())))
        );
        assert!(Action::parse("mode", "Spec".into()).is_err());
        assert!(Action::parse("profile", "robot".into()).is_err());
        assert!(Action::parse("clarify", "{}".into()).is_err());
        assert!(Action::parse("clarify_batch", "not json".into()).is_err());
        assert!(Action::parse("unclarify", "   ".into()).is_err());
        assert_eq!(
            Action::parse("explode", "".into()),
            Err("Unknown action.".into())
        );
    }

    // ---- The whole lifecycle, through the interface, with fakes ----

    enum Script {
        Reply(Vec<(&'static str, StreamPhase)>, Outcome),
        /// Streams `parts`, then waits until the sender is dropped or sends.
        Hold(
            Vec<(&'static str, StreamPhase)>,
            mpsc::Receiver<()>,
            Outcome,
        ),
    }

    #[derive(Default)]
    struct FakeRewriter {
        script: Mutex<VecDeque<Script>>,
        calls: Mutex<Vec<Value>>,
        fallbacks: Mutex<Vec<Option<Value>>>,
    }

    fn reply(text: &str, gaps: Vec<Gap>) -> Outcome {
        Ok(Reply {
            text: text.into(),
            gaps,
            assumptions: vec![],
        })
    }

    impl Rewriter for FakeRewriter {
        fn rewrite(
            &self,
            _key: String,
            payload: Value,
            fallback_without_reasoning: Option<Value>,
            update: Update,
        ) -> BoxFuture<Outcome> {
            self.calls.guard().push(payload);
            self.fallbacks.guard().push(fallback_without_reasoning);
            let next = self
                .script
                .guard()
                .pop_front()
                .unwrap_or(Script::Reply(vec![], reply("Rewritten.", vec![])));
            Box::pin(async move {
                match next {
                    Script::Reply(parts, outcome) => {
                        parts.iter().for_each(|(p, ph)| update(p, *ph));
                        outcome
                    }
                    Script::Hold(parts, gate, outcome) => {
                        parts.iter().for_each(|(p, ph)| update(p, *ph));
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
                selected: true,
                writable,
            })
        })
    }

    #[test]
    fn a_shortcut_streams_a_rewrite_for_the_detected_destination() {
        let h = Harness::new("stream", selection(" fix login ", true));
        h.script(Script::Reply(
            vec![
                ("", StreamPhase::Thinking),
                ("Fix", StreamPhase::Writing),
                ("Fix the login", StreamPhase::Writing),
            ],
            reply("Fix the login bug.", vec![]),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        let v = h.rewrites.view();
        assert_eq!(v.phase, Phase::Ready);
        assert_eq!(v.stream_phase, StreamPhase::Idle);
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
                Phase::Streaming,
                Phase::Ready
            ]
        );
        let stream_phases: Vec<StreamPhase> =
            h.published.guard().iter().map(|v| v.stream_phase).collect();
        assert_eq!(
            stream_phases,
            [
                StreamPhase::Idle,
                StreamPhase::Thinking,
                StreamPhase::Writing,
                StreamPhase::Writing,
                StreamPhase::Idle,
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
        h.act(Action::Replace(None)).unwrap();
        assert!(h.desktop.state().replaced.is_empty());
        let id = h.rewrites.view().id;
        h.act(Action::Swap(None)).unwrap();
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
            vec![("Fix", StreamPhase::Writing)],
            gate,
            reply("Late rewrite.", vec![]),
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
        assert_eq!(h.rewrites.apply(id, Action::Copy(None)), Ok(Effect::None));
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
        assert_eq!(h.act(Action::Replace(None)), Ok(Effect::HidePopup));
        assert_eq!(h.desktop.state().replaced, [" Rewritten. "]);
        assert_eq!(h.rewrites.view().phase, Phase::Idle);
    }

    fn direct(name: &str, desktop: Arc<FakeDesktop>) -> (Harness, Finish) {
        let h = Harness::new(name, desktop);
        h.rewrites.open(Trigger::Direct);
        assert!(h.rewrites.direct());
        let id = h.rewrites.view().id;
        h.rewrites.settle();
        let finish = h.rewrites.finish_direct(id);
        assert!(!h.rewrites.direct());
        assert_eq!(h.rewrites.finish_direct(id), Finish::Stale);
        (h, finish)
    }

    #[test]
    fn the_direct_shortcut_replaces_the_selection() {
        let desktop = selection(" fix login ", true);
        desktop.state().replace = ReplaceOutcome::Replaced;
        let (h, finish) = direct("direct", desktop);
        assert_eq!(finish, Finish::Replaced);
        assert_eq!(h.desktop.state().replaced, [" Rewritten. "]);
        assert_eq!(h.rewrites.view().phase, Phase::Idle);
        // One request, which never asks for questions nobody would see.
        let calls = h.rewriter.calls.guard();
        assert_eq!(calls.len(), 1);
        assert!(!calls[0].to_string().contains("<<<GAPS>>>"));
    }

    #[test]
    fn the_direct_shortcut_shows_the_popup_when_it_cannot_replace() {
        for (outcome, message) in [
            (ReplaceOutcome::NotReplaced, NOT_REPLACED_MESSAGE),
            (ReplaceOutcome::Unconfirmed, UNCONFIRMED_MESSAGE),
        ] {
            let desktop = selection("fix login", true);
            desktop.state().replace = outcome;
            let (h, finish) = direct("direct-fail", desktop);
            assert_eq!(finish, Finish::Review { focus: true });
            let v = h.rewrites.view();
            assert_eq!((v.phase, v.error.as_str()), (Phase::Ready, message));
            assert_eq!(v.text, "Rewritten.");
        }
        // No key: the popup explains, and nothing was written.
        let desktop = selection("fix login", true);
        desktop.state().key = None;
        let (h, finish) = direct("direct-key", desktop);
        assert_eq!(finish, Finish::Review { focus: true });
        assert_eq!(h.rewrites.view().error, NO_KEY);
        assert!(h.desktop.state().replaced.is_empty());
    }

    #[test]
    fn the_direct_shortcut_writes_nothing_after_the_user_moves_on() {
        let desktop = selection("fix login", true);
        desktop.state().valid = false;
        let (h, finish) = direct("direct-moved", desktop);
        assert_eq!(finish, Finish::Review { focus: false });
        let v = h.rewrites.view();
        assert!(v.lost && !v.replace && v.text == "Rewritten.");
        assert!(h.desktop.state().replaced.is_empty());
    }

    #[test]
    fn a_direct_rewrite_that_lost_something_waits_for_review() {
        let desktop = selection("see https://example.com/a and fix it", true);
        desktop.state().replace = ReplaceOutcome::Replaced;
        let (h, finish) = direct("direct-lost", desktop);
        assert_eq!(finish, Finish::Review { focus: true });
        assert!(h.desktop.state().replaced.is_empty());
        // The user can still choose Replace.
        assert_eq!(h.act(Action::Replace(None)), Ok(Effect::HidePopup));
    }

    #[test]
    fn without_a_replaceable_selection_the_direct_shortcut_opens_the_popup() {
        let caret = selection("the whole text box", true);
        caret.state().capture.as_mut().unwrap().selected = false;
        for desktop in [
            caret,
            selection("read only", false),
            FakeDesktop::new(|_| ()),
        ] {
            let h = Harness::new("direct-popup", desktop);
            h.rewrites.open(Trigger::Direct);
            assert!(!h.rewrites.direct());
            let id = h.rewrites.view().id;
            h.rewrites.settle();
            assert_eq!(h.rewrites.finish_direct(id), Finish::Stale);
            assert!(h.desktop.state().replaced.is_empty());
        }
    }

    #[test]
    fn a_press_too_late_to_cancel_does_nothing_but_a_new_selection_works() {
        let desktop = selection("fix login", true);
        desktop.state().replace = ReplaceOutcome::Replaced;
        let (h, finish) = direct("direct-late", desktop);
        assert_eq!(finish, Finish::Replaced);
        h.desktop.state().capture.as_mut().unwrap().selected = false;
        assert!(!h.rewrites.open(Trigger::Direct));
        assert_eq!(h.rewrites.view().phase, Phase::Idle);
        assert_eq!(h.rewriter.calls.guard().len(), 1);
        h.desktop.state().capture.as_mut().unwrap().selected = true;
        assert!(h.rewrites.open(Trigger::Direct) && h.rewrites.direct());
        // The main shortcut always answers.
        h.desktop.state().capture.as_mut().unwrap().selected = false;
        assert!(h.rewrites.open(Trigger::Shortcut));
    }

    #[test]
    fn cancelling_a_direct_replacement_writes_nothing() {
        let h = Harness::new("direct-cancel", selection("fix login", true));
        let (_gate, held) = mpsc::channel();
        h.script(Script::Hold(vec![], held, reply("Late.", vec![])));
        h.rewrites.open(Trigger::Direct);
        let id = h.rewrites.view().id;
        assert_eq!(h.rewrites.finish_direct(id), Finish::Stale);
        assert!(h.rewrites.direct());
        h.rewrites.close();
        assert!(!h.rewrites.direct());
        assert_eq!(h.rewrites.finish_direct(id), Finish::Stale);
        assert!(h.desktop.state().replaced.is_empty());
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
            assert_eq!(h.act(Action::Replace(None)), Ok(Effect::None));
            let v = h.rewrites.view();
            assert_eq!((v.phase, v.error.as_str()), (Phase::Ready, message));
            assert!(v.lost && !v.replace);
            assert_eq!(v.text, "Rewritten.");
            // A second Replace never writes again.
            h.act(Action::Replace(None)).unwrap();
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
        h.act(Action::Replace(None)).unwrap();
        assert!(h.desktop.state().replaced.is_empty());
        // Copy still works.
        h.act(Action::Copy(None)).unwrap();
        assert_eq!(h.desktop.state().copied, ["Rewritten."]);
        h.desktop.state().copy_ok = false;
        assert!(h.act(Action::Copy(None)).is_err());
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
        let o = &h.prefs.get().overrides["com.google.Chrome@chatgpt.com"];
        assert_eq!(
            (o.profile, o.app.as_str()),
            (Profile::Coding, "Google Chrome (chatgpt.com)")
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
                evidence: false,
            },
            Gap {
                label: "Tone".into(),
                options: vec!["casual".into()],
                evidence: false,
            },
        ];
        h.script(Script::Reply(vec![], reply("Write a post.", gaps.clone())));
        h.script(Script::Reply(
            vec![],
            reply("Write a post for customers.", gaps),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        assert_eq!(h.rewrites.view().gaps.len(), 2);
        let answer = Clarification {
            label: "audience".into(),
            answer: "customers".into(),
            evidence: false,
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

    #[test]
    fn secrets_are_redacted_outbound_and_restored_on_copy_replace_and_swap() {
        let secret = "sk-proj-1234567890abcdefghij1234";
        let input = format!(" use {secret} to call api ");
        let desktop = selection(&input, true);
        desktop.state().replace = ReplaceOutcome::Replaced;
        let h = Harness::new("redact", desktop);
        h.script(Script::Reply(
            vec![],
            reply("Authenticate with <API_KEY_1> to call the API.", vec![]),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();

        // Outbound payload must never contain the raw secret.
        let outbound = h.rewriter.calls.guard()[0].to_string();
        assert!(!outbound.contains(secret));
        assert!(outbound.contains("<API_KEY_1>"));
        let v = h.rewrites.view();
        assert_eq!(v.masked_secrets, 1);

        // Copy restores the secret (and supports surgical override).
        h.act(Action::Copy(None)).unwrap();
        assert_eq!(
            h.desktop.state().copied[0],
            format!("Authenticate with {secret} to call the API.")
        );
        h.act(Action::Copy(Some("Custom <API_KEY_1>".into())))
            .unwrap();
        assert_eq!(h.desktop.state().copied[1], format!("Custom {secret}"));

        // Replace restores the secret before fit_spacing.
        assert_eq!(
            h.act(Action::Replace(Some("Use <API_KEY_1> now.".into()))),
            Ok(Effect::HidePopup)
        );
        assert_eq!(h.desktop.state().replaced, [format!(" Use {secret} now. ")]);
        // Close clears the vault and masked_secrets.
        assert_eq!(h.rewrites.view().masked_secrets, 0);

        // Swap on a non-writable target restores the secret into manual input.
        let h2 = Harness::new("redact-swap", selection(&input, false));
        h2.script(Script::Reply(
            vec![],
            reply("Call API with <API_KEY_1>.", vec![]),
        ));
        h2.rewrites.open(Trigger::Shortcut);
        h2.rewrites.settle();
        h2.act(Action::Swap(None)).unwrap();
        let v2 = h2.rewrites.view();
        assert_eq!(v2.phase, Phase::Input);
        assert_eq!(v2.text, format!("Call API with {secret}."));
        assert_eq!(v2.masked_secrets, 0);
    }

    #[test]
    fn context_and_diff_do_not_expose_credentials_and_missing_placeholders_warn() {
        let key = "sk-proj-1234567890abcdefghij1234";
        let h = Harness::new("context-mask", selection(&format!("use {key}"), true));
        h.prefs
            .update(|p| {
                p.spellbook = key.into();
                Ok(())
            })
            .unwrap();
        for _ in 0..2 {
            h.script(Script::Reply(vec![], reply("Use the key.", vec![])));
        }
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        assert_eq!(h.rewrites.view().original, "use <API_KEY_1>");
        assert_eq!(
            h.rewrites.view().warnings,
            vec![Violation::DroppedAnchor {
                anchor: "<API_KEY_1>".into()
            }]
        );
        h.act(Action::Clarify(Clarification {
            label: "Where".into(),
            answer: key.into(),
            evidence: false,
        }))
        .unwrap();
        let calls = h.rewriter.calls.guard();
        assert_eq!(calls.len(), 2);
        assert!(!calls.iter().any(|p| p.to_string().contains(key)));
        assert_eq!(calls[1].to_string().matches("[redacted]").count(), 2);
    }

    #[test]
    fn verifier_warnings_and_contrastive_retry_and_repair() {
        let h = Harness::new(
            "verify-retry",
            selection("fix `auth_token` on POST /api/v1/login", true),
        );
        // First rewrite drops the backtick anchor `auth_token`.
        h.script(Script::Reply(
            vec![],
            reply("Fix the login issue on POST /api/v1/login.", vec![]),
        ));
        // Repair fixes it.
        h.script(Script::Reply(
            vec![],
            reply("Fix `auth_token` handling on POST /api/v1/login.", vec![]),
        ));
        // AlternateAngle retry produces a fresh rewrite.
        h.script(Script::Reply(
            vec![],
            reply(
                "Investigate `auth_token` failures on POST /api/v1/login.",
                vec![],
            ),
        ));

        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        let v = h.rewrites.view();
        assert_eq!(
            v.warnings,
            vec![Violation::DroppedAnchor {
                anchor: "auth_token".into()
            }]
        );

        // 1-click Repair sends RetryDirective::Repair with temperature 0.1 and violation details.
        h.act(Action::Repair).unwrap();
        let v = h.rewrites.view();
        assert!(v.warnings.is_empty());
        {
            let calls = h.rewriter.calls.guard();
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[1]["temperature"], serde_json::json!(0.1));
            let sys = calls[1]["messages"][0]["content"].as_str().unwrap();
            assert!(sys.contains("<previous_attempt>"));
            assert!(sys.contains("auth_token"));
        }

        // Retry evicts cache and sends AlternateAngle with temperature 0.45.
        h.act(Action::Retry).unwrap();
        {
            let calls = h.rewriter.calls.guard();
            assert_eq!(calls.len(), 3);
            assert_eq!(calls[2]["temperature"], serde_json::json!(0.45));
            let sys = calls[2]["messages"][0]["content"].as_str().unwrap();
            assert!(sys.contains("fresh angle"));
        }
    }

    #[test]
    fn transient_mode_memoization_and_reasoning_effort() {
        let h = Harness::new("memo", selection("fix login bug", true));
        h.script(Script::Reply(vec![], reply("Clarified login fix.", vec![])));
        h.script(Script::Reply(vec![], reply("Polished login fix.", vec![])));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        assert_eq!(h.rewriter.calls.guard().len(), 1);
        // Clarify mode leaves reasoning unset (no fallback needed).
        assert!(h.rewriter.calls.guard()[0].get("reasoning").is_none());
        assert!(h.rewriter.fallbacks.guard()[0].is_none());

        // Switch to Polish -> calls Rewriter with reasoning.effort = "none" and builds fallback.
        h.act(Action::Mode(Mode::Polish)).unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 2);
        assert_eq!(
            h.rewriter.calls.guard()[1]["reasoning"]["effort"],
            serde_json::json!("none")
        );
        assert!(h.rewriter.fallbacks.guard()[1].is_some());
        assert!(h.rewriter.fallbacks.guard()[1]
            .as_ref()
            .unwrap()
            .get("reasoning")
            .is_none());

        // Switch back to Clarify -> served from transient cache, NO new Rewriter call!
        h.act(Action::Mode(Mode::Clarify)).unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 2);
        assert_eq!(h.rewrites.view().phase, Phase::Ready);
        assert_eq!(h.rewrites.view().text, "Clarified login fix.");

        // Retry evicts the Clarify cache entry and calls Rewriter.
        h.script(Script::Reply(
            vec![],
            reply("Alternate clarified login fix.", vec![]),
        ));
        h.act(Action::Retry).unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 3);
        assert_eq!(h.rewrites.view().text, "Alternate clarified login fix.");
    }

    #[test]
    fn batched_and_reversible_clarifications_trigger_one_rewrite_each() {
        let h = Harness::new("clarify-batch", selection("write release notes", true));
        h.script(Script::Reply(vec![], reply("Draft release notes.", vec![])));
        h.script(Script::Reply(
            vec![],
            reply("Draft terse release notes for developers.", vec![]),
        ));
        h.script(Script::Reply(
            vec![],
            reply("Draft release notes for developers.", vec![]),
        ));

        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        assert_eq!(h.rewriter.calls.guard().len(), 1);

        // Batch of 2 clarifications triggers exactly 1 rewrite.
        h.act(Action::ClarifyBatch(vec![
            Clarification {
                label: "Audience".into(),
                answer: "developers".into(),
                evidence: false,
            },
            Clarification {
                label: "Tone".into(),
                answer: "terse".into(),
                evidence: false,
            },
        ]))
        .unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 2);
        assert_eq!(h.rewrites.view().clarifications.len(), 2);

        // Unclarify removes 1 label (case-insensitive) and triggers 1 rewrite.
        h.act(Action::Unclarify("tone".into())).unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 3);
        assert_eq!(h.rewrites.view().clarifications.len(), 1);
        assert_eq!(h.rewrites.view().clarifications[0].label, "Audience");

        // Unclarify on a missing label is a no-op.
        h.act(Action::Unclarify("nonexistent".into())).unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 3);
    }

    fn coding_selection(text: &str, writable: bool) -> Arc<FakeDesktop> {
        let text = text.to_string();
        FakeDesktop::new(move |s| {
            s.capture = Some(Capture {
                text,
                context: Context {
                    bundle: "com.microsoft.VSCode".into(),
                    host: "".into(),
                    app: "Visual Studio Code".into(),
                },
                selected: true,
                writable,
            })
        })
    }

    #[test]
    fn evidence_validates_masks_filters_and_survives_cache_and_rerun() {
        let h = Harness::new("evidence", coding_selection("fix the crash", true));
        let evidence_gap = Gap {
            label: "Error message".into(),
            options: vec![],
            evidence: true,
        };
        h.script(Script::Reply(
            vec![],
            reply("Investigate the crash.", vec![evidence_gap.clone()]),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        let v = h.rewrites.view();
        assert_eq!(v.profile, Profile::Coding);
        assert_eq!(v.gaps.len(), 1);
        assert!(v.gaps[0].evidence);

        // Blank and oversized evidence fail while keeping the current rewrite on screen.
        let blank = serde_json::json!({"label":"Error message","answer":"   \n ","evidence":true})
            .to_string();
        assert!(Action::parse("clarify", blank).is_err());
        let too_long = serde_json::json!({
            "label": "Error message",
            "answer": "x".repeat(prompt::EVIDENCE_LIMIT + 1),
            "evidence": true
        })
        .to_string();
        assert!(Action::parse("clarify", too_long).is_err());
        assert_eq!(h.rewrites.view().text, "Investigate the crash.");

        // Indentation, blank lines and masking on accept.
        let secret = "sk-proj-1234567890abcdefghij1234";
        let raw_ev = format!("  line 1\n\n    key={secret}");
        let payload = serde_json::json!({
            "label": "Error message",
            "answer": raw_ev,
            "evidence": true
        })
        .to_string();
        let parsed = Action::parse("clarify", payload).unwrap();
        h.script(Script::Reply(
            vec![],
            reply("Investigate the crash using the attached error.", vec![]),
        ));
        h.act(parsed).unwrap();
        let v = h.rewrites.view();
        assert_eq!(v.text, "Investigate the crash using the attached error.");
        assert_eq!(v.clarifications.len(), 1);
        assert!(v.clarifications[0].evidence);
        assert_eq!(v.clarifications[0].answer, "  line 1\n\n    key=[redacted]");
        assert!(!h.rewriter.calls.guard()[1].to_string().contains(secret));

        // Second evidence item works; third fails while keeping current rewrite.
        h.script(Script::Reply(
            vec![],
            reply("Investigate using both attachments.", vec![]),
        ));
        h.act(Action::Clarify(Clarification {
            label: "Failing test".into(),
            answer: "cargo test fail".into(),
            evidence: true,
        }))
        .unwrap();
        let err = h.act(Action::Clarify(Clarification {
            label: "Logs".into(),
            answer: "panic".into(),
            evidence: true,
        }));
        assert!(err.is_err());
        assert_eq!(
            h.rewrites.view().text,
            "Investigate using both attachments."
        );
        assert_eq!(h.rewrites.view().clarifications.len(), 2);

        // Removing one evidence item rewrites and drops it from View; mode switch cache keeps evidence.
        h.script(Script::Reply(
            vec![],
            reply("Investigate with one attachment.", vec![]),
        ));
        h.act(Action::Unclarify("Failing test".into())).unwrap();
        assert_eq!(h.rewrites.view().clarifications.len(), 1);
        assert!(h.rewrites.view().clarifications[0].evidence);

        // Evidence gaps are dropped outside Coding + Clarify/Spec.
        h.script(Script::Reply(
            vec![],
            reply("Fix the crash.", vec![evidence_gap]),
        ));
        h.act(Action::Mode(Mode::Polish)).unwrap();
        assert!(h.rewrites.view().gaps.is_empty());
        assert!(h
            .act(Action::Clarify(Clarification {
                label: "Another".into(),
                answer: "trace".into(),
                evidence: true,
            }))
            .is_err());

        // Switching back to Clarify serves cache with evidence intact.
        let calls_before = h.rewriter.calls.guard().len();
        h.act(Action::Mode(Mode::Clarify)).unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), calls_before);
        assert_eq!(h.rewrites.view().clarifications.len(), 1);
    }

    #[test]
    fn copy_replace_and_swap_attach_evidence_without_restoring_over_evidence() {
        let secret = "sk-proj-1234567890abcdefghij1234";
        let ev_secret = "ghp_1234567890abcdefghijklmnopqrstuvwxyz";
        let desktop = coding_selection(&format!(" fix crash with {secret} "), true);
        desktop.state().replace = ReplaceOutcome::Replaced;
        let h = Harness::new("attach-no-restore", desktop);
        h.script(Script::Reply(
            vec![],
            reply("Fix the crash using <API_KEY_1>.", vec![]),
        ));
        h.script(Script::Reply(
            vec![],
            reply(
                "Fix the crash using <API_KEY_1> and attached trace.",
                vec![],
            ),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        let ev_action = Action::parse(
            "clarify",
            serde_json::json!({
                "label": "Error",
                "answer": format!("  saw <API_KEY_1>\n```\ncode\n```\n  token={ev_secret}"),
                "evidence": true
            })
            .to_string(),
        )
        .unwrap();
        h.act(ev_action).unwrap();
        assert_eq!(
            h.rewrites.view().text,
            "Fix the crash using <API_KEY_1> and attached trace."
        );

        // Copy restores <API_KEY_1> in the rewrite, keeps literal <API_KEY_1> and [redacted] in evidence,
        // and uses a fence longer than the triple backticks inside the evidence.
        h.act(Action::Copy(Some("Reverted <API_KEY_1>.".into())))
            .unwrap();
        let copied = h.desktop.state().copied[0].clone();
        assert!(copied.starts_with(&format!("Reverted {secret}.")));
        assert!(copied.contains("  saw <API_KEY_1>\n```\ncode\n```\n  token=[redacted]"));
        assert!(copied.contains("\n````\n"));
        assert!(!copied.contains(ev_secret));

        // Blank override falls back to rewrite so attachment is never copied alone.
        h.act(Action::Copy(Some("   ".into()))).unwrap();
        assert!(h.desktop.state().copied[1]
            .starts_with(&format!("Fix the crash using {secret} and attached trace.")));

        // Replace attaches evidence and keeps selection spacing.
        assert_eq!(
            h.act(Action::Replace(Some("Use <API_KEY_1>.".into()))),
            Ok(Effect::HidePopup)
        );
        let replaced = h.desktop.state().replaced[0].clone();
        assert!(replaced.starts_with(&format!(" Use {secret}.")));
        assert!(replaced.contains("  saw <API_KEY_1>\n```\ncode\n```\n  token=[redacted]"));
        assert!(!replaced.contains(ev_secret));
        assert!(replaced.ends_with(' '));

        // Swap puts attached output into manual input without restoring over evidence.
        let h2 = Harness::new(
            "attach-swap",
            coding_selection(&format!("use {secret}"), false),
        );
        h2.script(Script::Reply(vec![], reply("Use <API_KEY_1>.", vec![])));
        h2.script(Script::Reply(vec![], reply("Use <API_KEY_1>.", vec![])));
        h2.rewrites.open(Trigger::Shortcut);
        h2.rewrites.settle();
        let ev_action = Action::parse(
            "clarify",
            serde_json::json!({
                "label": "Trace",
                "answer": "literal <API_KEY_1>",
                "evidence": true
            })
            .to_string(),
        )
        .unwrap();
        h2.act(ev_action).unwrap();
        h2.act(Action::Swap(None)).unwrap();
        let v2 = h2.rewrites.view();
        assert_eq!(v2.phase, Phase::Input);
        assert!(v2.clarifications.is_empty());
        assert!(v2.text.starts_with(&format!("Use {secret}.")));
        assert!(v2.text.contains("literal <API_KEY_1>"));
    }

    #[test]
    fn unchanged_preserves_input_and_direct_replace_writes_nothing() {
        let desktop = selection("  Keep   this exact text. ", true);
        desktop.state().replace = ReplaceOutcome::Replaced;
        let h = Harness::new("unchanged", desktop);
        h.script(Script::Reply(
            vec![],
            reply("Keep this exact text.", vec![]),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        let v = h.rewrites.view();
        assert_eq!(v.change, Change::Unchanged);
        assert_eq!(v.text, "  Keep   this exact text. ");

        // Retry after Unchanged sends AlternateAngle directive overriding leave-it-alone.
        h.script(Script::Reply(
            vec![],
            reply("Please preserve this exact wording without edits.", vec![]),
        ));
        h.act(Action::Retry).unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 2);
        assert!(h.rewriter.calls.guard()[1]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("fresh angle"));

        // Direct replace with Unchanged writes nothing and finishes quietly.
        let desktop2 = selection("already clear", true);
        desktop2.state().replace = ReplaceOutcome::Replaced;
        let h2 = Harness::new("unchanged-direct", desktop2);
        h2.script(Script::Reply(vec![], reply("already clear", vec![])));
        h2.rewrites.open(Trigger::Direct);
        let id = h2.rewrites.view().id;
        h2.rewrites.settle();
        assert_eq!(h2.rewrites.finish_direct(id), Finish::Unchanged);
        assert!(h2.desktop.state().replaced.is_empty());
        assert!(h2.desktop.state().copied.is_empty());
        assert_eq!(h2.rewrites.view().phase, Phase::Idle);

        // Late second direct press meant to cancel does not start another paid rewrite,
        // whether the selection collapsed to a caret or stayed selected unchanged.
        assert!(!h2.rewrites.open(Trigger::Direct));
        assert_eq!(h2.rewriter.calls.guard().len(), 1);
        h2.desktop.state().capture.as_mut().unwrap().selected = false;
        assert!(!h2.rewrites.open(Trigger::Direct));
        assert_eq!(h2.rewriter.calls.guard().len(), 1);
        // Selecting different text (or pressing the main shortcut) still starts fresh.
        h2.desktop.state().capture.as_mut().unwrap().selected = true;
        h2.desktop.state().capture.as_mut().unwrap().text = "new selection".into();
        assert!(h2.rewrites.open(Trigger::Direct) && h2.rewrites.direct());
        h2.rewrites.settle();
        assert_eq!(h2.rewriter.calls.guard().len(), 2);
    }

    #[test]
    fn assumptions_reject_unreject_cache_and_never_relist() {
        let h = Harness::new("assumptions", selection("redesign checkout", true));
        h.script(Script::Reply(
            vec![],
            Ok(Reply {
                text: "Redesign checkout.".into(),
                gaps: vec![],
                assumptions: vec![
                    "The existing layout stays".into(),
                    "Mobile is in scope".into(),
                ],
            }),
        ));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        assert_eq!(
            h.rewrites.view().assumptions,
            ["The existing layout stays", "Mobile is in scope"]
        );

        // Rejecting an unlisted assumption fails without rewriting.
        assert!(h.act(Action::Reject("Not listed".into())).is_err());
        assert_eq!(h.rewriter.calls.guard().len(), 1);

        // Rejecting a listed assumption moves it to rejected, rewrites once, and filters re-listing.
        h.script(Script::Reply(
            vec![],
            Ok(Reply {
                text: "Redesign checkout with layout open.".into(),
                gaps: vec![],
                assumptions: vec![
                    "the existing layout stays".into(),
                    "Keep existing copy".into(),
                ],
            }),
        ));
        h.act(Action::Reject("The existing layout stays".into()))
            .unwrap();
        let v = h.rewrites.view();
        assert_eq!(h.rewriter.calls.guard().len(), 2);
        assert_eq!(v.rejected, ["The existing layout stays"]);
        assert_eq!(v.assumptions, ["Keep existing copy"]);
        assert!(h.rewriter.calls.guard()[1]
            .to_string()
            .contains("existing layout stays"));

        // Unreject removes it and rewrites once; missing text is a no-op.
        h.script(Script::Reply(
            vec![],
            Ok(Reply {
                text: "Redesign checkout.".into(),
                gaps: vec![],
                assumptions: vec!["The existing layout stays".into()],
            }),
        ));
        h.act(Action::Unreject("missing".into())).unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 2);
        h.act(Action::Unreject("the existing layout stays".into()))
            .unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 3);
        assert!(h.rewrites.view().rejected.is_empty());
        assert_eq!(h.rewrites.view().assumptions, ["The existing layout stays"]);

        // Max 6 rejections enforced cleanly.
        let many: Vec<String> = (1..=7).map(|i| format!("Assumption {i}")).collect();
        h.script(Script::Reply(
            vec![],
            Ok(Reply {
                text: "With many.".into(),
                gaps: vec![],
                assumptions: many,
            }),
        ));
        h.act(Action::Retry).unwrap();
        for i in 1..=6 {
            h.script(Script::Reply(
                vec![],
                Ok(Reply {
                    text: format!("Step {i}."),
                    gaps: vec![],
                    assumptions: vec![format!("Assumption {}", i + 1)],
                }),
            ));
            h.act(Action::Reject(format!("Assumption {i}"))).unwrap();
        }
        assert_eq!(h.rewrites.view().rejected.len(), 6);
        assert!(h.act(Action::Reject("Assumption 7".into())).is_err());
        assert_eq!(h.rewrites.view().rejected.len(), 6);
    }

    #[test]
    fn project_switcher_saves_masks_notes_and_caches() {
        let secret = "sk-proj-1234567890abcdefghij1234";
        let h = Harness::new("projects", coding_selection("fix auth", true));
        let pid = h
            .prefs
            .update(|p| {
                p.spellbook = "Global rule.".into();
                p.notes.insert(Profile::Coding, "Dest rule.".into());
                p.add_project("Web", 20_000)?;
                let id = p.projects[0].id.clone();
                p.save_project(&id, "Web", format!("Project rule {secret}."), 20_000)?;
                Ok(id)
            })
            .unwrap();

        h.script(Script::Reply(vec![], reply("No project.", vec![])));
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        let v = h.rewrites.view();
        assert_eq!(
            v.projects,
            [ProjectChoice {
                id: pid.clone(),
                name: "Web".into(),
            }]
        );
        assert_eq!(v.project, "");

        // Unknown project id returns error.
        assert!(h.act(Action::Project("missing".into())).is_err());

        // Switching project saves active_project, joins + masks all 3 notes, and rewrites once.
        h.script(Script::Reply(vec![], reply("With project.", vec![])));
        h.act(Action::Project(pid.clone())).unwrap();
        assert_eq!(h.prefs.get().active_project, pid);
        assert_eq!(h.rewrites.view().project, pid);
        assert_eq!(h.rewriter.calls.guard().len(), 2);
        let outbound = h.rewriter.calls.guard()[1].to_string();
        assert!(!outbound.contains(secret));
        assert!(outbound.contains("Global rule."));
        assert!(outbound.contains("Project rule [redacted]."));
        assert!(outbound.contains("Dest rule."));

        // Switching back to none serves cache without a new call.
        h.act(Action::Project("".into())).unwrap();
        assert_eq!(h.rewriter.calls.guard().len(), 2);
        assert_eq!(h.rewrites.view().text, "No project.");
        assert_eq!(h.rewrites.view().project, "");
    }

    #[test]
    fn provider_privacy_flows_through_payload_and_reasoning_fallback() {
        let h = Harness::new("privacy", selection("polish this line", true));
        assert_eq!(h.prefs.get().data_policy, DataPolicy::NoCollection);
        h.rewrites.open(Trigger::Shortcut);
        h.rewrites.settle();
        assert_eq!(
            h.rewriter.calls.guard()[0]["provider"],
            serde_json::json!({"data_collection":"deny"})
        );

        // Polish enables reasoning fallback, which must keep `provider`.
        h.act(Action::Mode(Mode::Polish)).unwrap();
        assert_eq!(
            h.rewriter.calls.guard()[1]["provider"],
            serde_json::json!({"data_collection":"deny"})
        );
        assert_eq!(
            h.rewriter.fallbacks.guard()[1].as_ref().unwrap()["provider"],
            serde_json::json!({"data_collection":"deny"})
        );

        // ZeroRetention sets zdr: true.
        h.prefs
            .update(|p| {
                p.data_policy = DataPolicy::ZeroRetention;
                Ok(())
            })
            .unwrap();
        h.act(Action::Retry).unwrap();
        assert_eq!(
            h.rewriter.calls.guard()[2]["provider"],
            serde_json::json!({"data_collection":"deny","zdr":true})
        );

        // Any omits provider.
        h.prefs
            .update(|p| {
                p.data_policy = DataPolicy::Any;
                Ok(())
            })
            .unwrap();
        h.act(Action::Retry).unwrap();
        assert!(h.rewriter.calls.guard()[3].get("provider").is_none());
    }
}
