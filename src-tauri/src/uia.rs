//! Reads text in browsers and other apps through Windows UI Automation, and
//! checks the web text boxes that Replace may write to.
//!
//! Chrome, Edge, Brave, Opera, Vivaldi and Firefox all implement the same
//! interface. `web_window` knows the two browser engines, because they build
//! their text tree after the first request. `with_breaks` is for Firefox.
//!
//! UI Automation objects live on one worker thread. A browser that hangs can
//! then delay a call only until its deadline.
use std::{
    sync::{mpsc, Mutex, OnceLock},
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    core::Interface,
    Win32::{Foundation::HWND, System::Com::*, UI::Accessibility::*},
};

use crate::locks::Lock;

const MAX_TEXT: usize = 20000;
/// A browser's first answer can take this long, while it builds its text tree.
const FIRST_ANSWER: Duration = Duration::from_millis(3000);

pub struct Found {
    pub text: String,
    /// The page's host, or empty outside a web page.
    pub host: String,
    /// False when only a caret was in the text box.
    pub selected: bool,
    pub writable: bool,
}

/// The text box a rewrite may go back into.
struct Target {
    field: IUIAutomationElement,
    pattern: IUIAutomationTextPattern,
    range: IUIAutomationTextRange,
    whole: bool,
    picked: String,
    before: String,
    after: String,
}

struct Worker {
    automation: IUIAutomation,
    target: Option<Target>,
}

type Job = Box<dyn FnOnce(&mut Worker) + Send>;

/// Windows owned by Chromium (including Electron apps) or Gecko.
pub fn web_window(class: &str) -> bool {
    class.starts_with("chrome_widgetwin_") || class == "mozillawindowclass"
}

/// The lowercase host of a web address. Other schemes have none.
fn host_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => host.split(':').next()?,
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Editors report line breaks, no-break spaces and placeholders differently,
/// and Firefox omits the breaks between paragraphs. Compare everything else.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{fffc}' | '\u{200b}' | '\u{feff}'))
        .collect()
}

fn run(jobs: mpsc::Receiver<Job>) {
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
        let Ok(automation) =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        else {
            return;
        };
        if let Ok(limits) = automation.cast::<IUIAutomation2>() {
            let _ = limits.SetConnectionTimeout(1000);
            let _ = limits.SetTransactionTimeout(1000);
        }
        let mut worker = Worker {
            automation,
            target: None,
        };
        for job in jobs {
            job(&mut worker);
        }
    }
}

fn send(job: Job) -> Option<()> {
    static JOBS: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || run(rx));
        Mutex::new(tx)
    });
    jobs.guard().send(job).ok()
}

/// Runs `job` on the worker. None when it does not finish in time. A job that
/// has not started by its deadline never runs.
fn ask<T: Send + 'static>(
    limit: Duration,
    job: impl FnOnce(&mut Worker) -> T + Send + 'static,
) -> Option<T> {
    let deadline = Instant::now() + limit;
    let (tx, rx) = mpsc::channel();
    let job: Job = Box::new(move |worker| {
        if Instant::now() < deadline {
            let _ = tx.send(job(worker));
        }
    });
    send(job)?;
    rx.recv_timeout(limit).ok()
}

pub fn clear() {
    ask(Duration::from_millis(100), |w| w.target = None);
}

/// Reads the selection, or the whole web text box when only a caret is in it.
/// Never infers a whole document from an empty selection.
pub fn capture(process: u32, web: bool, gecko: bool) -> Option<Found> {
    let wait = if web { FIRST_ANSWER } else { Duration::ZERO };
    let found = ask(wait + Duration::from_secs(2), move |w| {
        let start = Instant::now();
        w.target = None;
        loop {
            match w.read(process, gecko) {
                Read::Text(found) => return Ok(found),
                Read::NotReady if start.elapsed() < wait => sleep(Duration::from_millis(80)),
                Read::NotReady => return Err("the app shares no text"),
                Read::Nothing(why) => return Err(why),
            }
        }
    });
    match found {
        Some(Ok(found)) => return Some(found),
        // Only the reason. Never the text.
        Some(Err(why)) => log::info!("Nothing captured: {why}"),
        None => log::warn!("Nothing captured: the app did not answer in time"),
    }
    None
}

/// Makes a browser start sharing its text. Does not wait, and reads none of it.
pub fn wake(window: isize) {
    send(Box::new(move |w| unsafe {
        let _ = w.automation.ElementFromHandle(HWND(window as *mut _));
        let _ = w.automation.GetFocusedElement();
    }));
}

/// Whether the captured text box still holds the same text and selection.
/// Reads the box itself, so it also works while the popup is in front.
pub fn unchanged() -> bool {
    ask(Duration::from_millis(1500), |w| {
        w.target.as_ref().is_some_and(|t| t.unchanged())
    }) == Some(true)
}

/// Call with the browser in front. Waits for focus to return to the text box,
/// then makes sure that exactly the captured text is selected.
pub fn select_again() -> bool {
    ask(Duration::from_secs(3), |w| {
        for attempt in 0..30 {
            if w.focused() {
                return w.target.as_ref().is_some_and(|t| t.select());
            }
            // The window is in front, but the page did not take focus back.
            if attempt == 12 {
                if let Some(t) = &w.target {
                    let _ = unsafe { t.field.SetFocus() };
                }
            }
            sleep(Duration::from_millis(40));
        }
        false
    }) == Some(true)
}

/// One last look right before Paste: same focus, same selected text.
pub fn ready() -> bool {
    ask(Duration::from_millis(1000), |w| {
        w.focused() && w.target.as_ref().is_some_and(|t| t.selected() == t.picked)
    }) == Some(true)
}

/// Waits until the text box shows the rewrite in place of the captured text.
pub fn confirm(rewrite: &str) -> bool {
    let rewrite = rewrite.to_owned();
    ask(Duration::from_secs(4), move |w| {
        let Some(t) = &w.target else { return false };
        let expected = squash(&format!("{}{rewrite}{}", t.before, t.after));
        for _ in 0..50 {
            sleep(Duration::from_millis(40));
            if t.full().is_some_and(|text| squash(&text) == expected) {
                return true;
            }
        }
        false
    }) == Some(true)
}

enum Read {
    Text(Found),
    /// No text tree yet. A browser may still be building it.
    NotReady,
    Nothing(&'static str),
}

fn text_of(range: &IUIAutomationTextRange) -> Option<String> {
    let text = unsafe { range.GetText(-1) }.ok()?;
    String::from_utf16(&text).ok()
}

/// The text with the breaks between paragraphs, which Firefox leaves out. None
/// when it cannot be split without changing anything else.
fn with_breaks(range: &IUIAutomationTextRange) -> Option<String> {
    let end = Instant::now() + Duration::from_millis(400);
    let mut out = String::new();
    unsafe {
        let rest = range.Clone().ok()?;
        let before = |a: &IUIAutomationTextRange, at, b: &IUIAutomationTextRange, bt| {
            a.CompareEndpoints(at, b, bt).map(|order| order < 0)
        };
        use TextPatternRangeEndpoint_End as END;
        use TextPatternRangeEndpoint_Start as START;
        while before(&rest, START, &rest, END).ok()? {
            let part = rest.Clone().ok()?;
            part.MoveEndpointByRange(END, &rest, START).ok()?;
            part.ExpandToEnclosingUnit(TextUnit_Paragraph).ok()?;
            part.MoveEndpointByRange(START, &rest, START).ok()?;
            if before(&rest, END, &part, END).ok()? {
                part.MoveEndpointByRange(END, &rest, END).ok()?;
            }
            if !before(&rest, START, &part, END).ok()? || Instant::now() > end {
                return None;
            }
            let text = text_of(&part)?;
            if !out.is_empty() && !out.ends_with('\n') && !text.starts_with('\n') {
                out.push('\n');
            }
            out.push_str(&text);
            rest.MoveEndpointByRange(START, &part, END).ok()?;
        }
    }
    (squash(&out) == squash(&text_of(range)?)).then_some(out)
}

/// The one selected range. None for several, or none at all.
fn selection_of(pattern: &IUIAutomationTextPattern) -> Option<IUIAutomationTextRange> {
    unsafe {
        let ranges = pattern.GetSelection().ok()?;
        (ranges.Length().ok()? == 1)
            .then(|| ranges.GetElement(0).ok())
            .flatten()
    }
}

/// Rich editors have no value of their own in Firefox, so ask the text whether
/// it is read-only first, and fall back to the value of a plain text box.
fn editable(field: &IUIAutomationElement, range: &IUIAutomationTextRange) -> bool {
    unsafe {
        if let Some(read_only) = range
            .GetAttributeValue(UIA_IsReadOnlyAttributeId)
            .ok()
            .and_then(|v| bool::try_from(&v).ok())
        {
            return !read_only;
        }
        field
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|v| v.CurrentIsReadOnly())
            .is_ok_and(|read_only| !read_only.as_bool())
    }
}

/// Terminals in web apps take input through an editable helper field.
fn terminal(node: &IUIAutomationElement) -> bool {
    unsafe {
        [node.CurrentClassName(), node.CurrentAutomationId()]
            .into_iter()
            .flatten()
            .any(|s| {
                let s = s.to_string().to_ascii_lowercase();
                s.contains("xterm") || s.contains("terminal")
            })
    }
}

impl Worker {
    fn read(&mut self, process: u32, gecko: bool) -> Read {
        unsafe {
            let Ok(field) = self.automation.GetFocusedElement() else {
                return Read::NotReady;
            };
            if field.CurrentProcessId().ok() != Some(process as i32) {
                return Read::NotReady;
            }
            // Unknown counts as a password.
            if !field.CurrentIsPassword().is_ok_and(|p| !p.as_bool()) {
                return Read::Nothing("password field");
            }

            // The page and its host are above the field. So is the text, when
            // focus is on something like a link inside the selection.
            let mut host = None;
            let mut pattern: Option<IUIAutomationTextPattern> = None;
            let mut own_text = false;
            let mut in_terminal = false;
            let mut in_page = false;
            let end = Instant::now() + Duration::from_millis(600);
            let walker = self.automation.RawViewWalker().ok();
            let mut node = Some(field.clone());
            for depth in 0..80 {
                let Some(el) = node.take().filter(|_| Instant::now() < end) else {
                    break;
                };
                if pattern.is_none() {
                    pattern = el.GetCurrentPatternAs(UIA_TextPatternId).ok();
                    own_text = depth == 0 && pattern.is_some();
                }
                in_terminal |= depth < 10 && terminal(&el);
                if el.CurrentControlType().ok() == Some(UIA_DocumentControlTypeId) {
                    in_page = true;
                    host = el
                        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                        .and_then(|v| v.CurrentValue())
                        .ok()
                        .and_then(|url| host_of(&url.to_string()));
                    // An editable document (an iframe editor) has no address.
                    if host.is_some() {
                        break;
                    }
                }
                node = walker.as_ref().and_then(|w| w.GetParentElement(&el).ok());
            }

            let Some(pattern) = pattern else {
                return if in_page {
                    Read::Nothing("no text here")
                } else {
                    Read::NotReady
                };
            };
            let Some(range) = selection_of(&pattern) else {
                // A text box with focus has at least a caret, but Firefox answers
                // its first query without one. Asking again gets it.
                let settling = own_text
                    && host.is_some()
                    && pattern
                        .GetSelection()
                        .and_then(|ranges| ranges.Length())
                        .is_ok_and(|count| count < 2)
                    && field.CurrentControlType().ok() != Some(UIA_DocumentControlTypeId)
                    && pattern
                        .DocumentRange()
                        .is_ok_and(|all| editable(&field, &all));
                return if settling {
                    Read::NotReady
                } else {
                    Read::Nothing("no selection, or several")
                };
            };
            let Some(picked) = text_of(&range) else {
                return Read::Nothing("unreadable text");
            };
            let can_edit = own_text && host.is_some() && !in_terminal && editable(&field, &range);
            let whole = picked.is_empty();
            if whole && !can_edit {
                return Read::Nothing("empty selection outside a web text box");
            }
            let caret = range.clone();
            let target = can_edit
                .then(|| Target::new(field, pattern, range, whole, picked.clone()))
                .flatten();
            let (raw, source) = match &target {
                Some(t) => (t.picked.clone(), t.range.clone()),
                None => (picked, caret.clone()),
            };
            let text = gecko.then(|| with_breaks(&source)).flatten().unwrap_or(raw);
            if squash(&text).is_empty() || text.encode_utf16().count() > MAX_TEXT {
                return Read::Nothing("empty or too long");
            }
            if target
                .as_ref()
                .is_some_and(|t| whole && t.placeholder(&caret))
            {
                return Read::Nothing("empty text box");
            }
            let writable = target.is_some();
            self.target = target;
            Read::Text(Found {
                text,
                host: host.unwrap_or_default(),
                selected: !whole,
                writable,
            })
        }
    }

    fn focused(&self) -> bool {
        self.target.as_ref().is_some_and(|t| unsafe {
            self.automation
                .GetFocusedElement()
                .and_then(|now| self.automation.CompareElements(&now, &t.field))
                .is_ok_and(|same| same.as_bool())
        })
    }
}

impl Target {
    /// None when the text around the selection cannot be told apart from it.
    fn new(
        field: IUIAutomationElement,
        pattern: IUIAutomationTextPattern,
        range: IUIAutomationTextRange,
        whole: bool,
        picked: String,
    ) -> Option<Self> {
        unsafe {
            let all = pattern.DocumentRange().ok()?;
            let full = text_of(&all)?;
            if whole {
                return Some(Self {
                    field,
                    pattern,
                    range: all,
                    whole,
                    picked: full,
                    before: String::new(),
                    after: String::new(),
                });
            }
            let side = |keep, end| {
                let part = all.Clone().ok()?;
                part.MoveEndpointByRange(keep, &range, end).ok()?;
                text_of(&part)
            };
            let before = side(TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start)?;
            let after = side(TextPatternRangeEndpoint_Start, TextPatternRangeEndpoint_End)?;
            (squash(&format!("{before}{picked}{after}")) == squash(&full)).then_some(Self {
                field,
                pattern,
                range,
                whole,
                picked,
                before,
                after,
            })
        }
    }

    /// Browsers report the hint in an empty box ("Ask anything") as its text.
    /// Some name it as a hint. The rest is told apart by what a page cannot do
    /// with it: select it. Hints are short, so longer drafts are left alone.
    fn placeholder(&self, caret: &IUIAutomationTextRange) -> bool {
        let text = squash(&self.picked);
        let hint = unsafe { self.field.CurrentHelpText() };
        if hint.is_ok_and(|hint| squash(&hint.to_string()) == text) {
            return true;
        }
        if self.picked.encode_utf16().count() > 200 {
            return false;
        }
        if unsafe { self.range.Select() }.is_err() {
            return false;
        }
        let selectable = (0..12).any(|_| {
            sleep(Duration::from_millis(25));
            !squash(&self.selected()).is_empty()
        });
        let _ = unsafe { caret.Select() };
        !selectable
    }

    fn full(&self) -> Option<String> {
        text_of(&unsafe { self.pattern.DocumentRange() }.ok()?)
    }

    fn selected(&self) -> String {
        selection_of(&self.pattern)
            .and_then(|r| text_of(&r))
            .unwrap_or_default()
    }

    fn unchanged(&self) -> bool {
        let selected = self.selected();
        let full = format!("{}{}{}", self.before, self.picked, self.after);
        (selected == self.picked || (self.whole && selected.is_empty()))
            && self.full().is_some_and(|now| squash(&now) == squash(&full))
    }

    fn select(&self) -> bool {
        if !self.unchanged() {
            return false;
        }
        if self.selected() == self.picked {
            return true;
        }
        if unsafe { self.range.Select() }.is_err() {
            return false;
        }
        (0..12).any(|_| {
            sleep(Duration::from_millis(40));
            self.selected() == self.picked
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_come_only_from_web_addresses() {
        for (url, host) in [
            ("https://ChatGPT.com/c/1?x=y#z", Some("chatgpt.com")),
            ("http://user:pw@127.0.0.1:8080/", Some("127.0.0.1")),
            ("https://[::1]:80/a", Some("::1")),
            ("vscode-file://vscode-app/index.html", None),
            ("about:blank", None),
            ("https:///", None),
            ("", None),
        ] {
            assert_eq!(host_of(url).as_deref(), host, "{url}");
        }
    }

    #[test]
    fn both_browser_engines_are_recognized_by_window_class() {
        for class in [
            "chrome_widgetwin_0",
            "chrome_widgetwin_1",
            "mozillawindowclass",
        ] {
            assert!(web_window(class));
        }
        assert!(!web_window("notepad"));
        assert!(!web_window("consolewindowclass"));
    }

    #[test]
    fn comparison_ignores_only_spacing_and_placeholders() {
        assert_eq!(squash("a\u{a0}b\r\n\u{fffc}c"), squash("a bc"));
        assert_ne!(squash("a b"), squash("a c"));
    }
}
