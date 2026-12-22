//! Runs capture and Replace against every browser installed on this PC, each with
//! a temporary profile and a local page. It takes over the keyboard focus and
//! clipboard, so it only runs when asked:
//!
//! cargo test --manifest-path src-tauri/Cargo.toml -- --ignored browsers --nocapture
//!
//! Set SPELLCRAFT_REQUIRE=firefox,chrome,… to fail when one of them is missing.
use super::*;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::Command,
    time::Instant,
};
use windows_sys::Win32::System::{DataExchange::*, Memory::*};

const REWRITE: &str = "Investigate the login bug ✨\nand verify the fix.";

struct Case {
    name: &'static str,
    /// Builds the page, focuses the field as `f` and selects text.
    setup: &'static str,
    /// The captured text, or None when nothing may be read.
    text: Option<&'static str>,
    writable: bool,
    /// HTML that must survive a Replace.
    keeps: &'static str,
}

const CASES: &[Case] = &[
    Case {
        name: "textarea selection",
        setup: "put('<textarea id=f rows=5 cols=60>LEFT fix login bug RIGHT</textarea>'); f.focus(); f.setSelectionRange(5,18)",
        text: Some("fix login bug"),
        writable: true,
        keeps: "",
    },
    Case {
        name: "textarea caret only",
        setup: "put('<textarea id=f rows=5 cols=60>fix login bug\\nsecond line</textarea>'); f.focus(); f.setSelectionRange(3,3)",
        text: Some("fix login bug\nsecond line"),
        writable: true,
        keeps: "",
    },
    Case {
        name: "single-line input",
        setup: "put('<input id=f size=60 value=\"LEFT fix login bug RIGHT\">'); f.focus(); f.setSelectionRange(5,18)",
        text: Some("fix login bug"),
        writable: true,
        keeps: "",
    },
    Case {
        name: "rich editor selection",
        setup: "put('<div id=f contenteditable><p><b>LEFT</b> fix login bug RIGHT</p><p>next <i>paragraph</i></p></div>'); f.focus(); pick(f.querySelector('b').nextSibling,1,14)",
        text: Some("fix login bug"),
        writable: true,
        keeps: "<i>paragraph</i>",
    },
    Case {
        name: "rich chat box, caret only",
        setup: "put('<div id=f contenteditable role=textbox aria-multiline=true aria-label=Message><p>fix login bug</p></div>'); f.focus(); pick(f.querySelector('p').firstChild,3,3)",
        text: Some("fix login bug"),
        writable: true,
        keeps: "",
    },
    Case {
        name: "rich editor, two paragraphs",
        setup: "put('<div id=f contenteditable role=textbox><p>fix login bug</p><p>second line</p></div>'); f.focus(); pick(f.querySelector('p').firstChild,3,3)",
        text: Some("fix login bug\nsecond line"),
        writable: true,
        keeps: "",
    },
    Case {
        name: "editor with its own paste handler",
        setup: "put('<div id=f contenteditable role=textbox><p>LEFT fix login bug RIGHT</p></div>'); f.onpaste = e => { e.preventDefault(); document.execCommand('insertText', false, e.clipboardData.getData('text/plain')) }; f.focus(); pick(f.querySelector('p').firstChild,5,18)",
        text: Some("fix login bug"),
        writable: true,
        keeps: "",
    },
    Case {
        name: "editor inside a frame",
        setup: "put('<iframe id=w srcdoc=\"<body contenteditable><p>LEFT fix login bug RIGHT</p>\"></iframe><div id=f></div>'); w.onload = () => { const d = w.contentDocument, n = d.querySelector('p').firstChild; w.contentWindow.focus(); d.body.focus(); d.getSelection().setBaseAndExtent(n,5,n,18); d.oninput = () => { f.textContent = d.body.innerText }; f.textContent = d.body.innerText }",
        text: Some("fix login bug"),
        writable: true,
        keeps: "",
    },
    Case {
        name: "empty rich box with a placeholder",
        setup: "put('<style>#f:before{content:\"Ask anything\"}</style><div id=f contenteditable role=textbox aria-placeholder=\"Ask anything\"><p><br></p></div>'); f.focus()",
        text: None,
        writable: false,
        keeps: "",
    },
    Case {
        name: "empty rich box, placeholder drawn by CSS only",
        setup: "put('<style>#f p:before{content:attr(data-placeholder);float:left;height:0;color:gray}</style><div id=f contenteditable role=textbox><p data-placeholder=\"Ask anything\"><br></p></div>'); f.focus()",
        text: None,
        writable: false,
        keeps: "",
    },
    Case {
        name: "empty textarea with a placeholder",
        setup: "put('<textarea id=f placeholder=\"Ask anything\"></textarea>'); f.focus()",
        text: None,
        writable: false,
        keeps: "",
    },
    Case {
        name: "read-only textarea",
        setup: "put('<textarea id=f readonly rows=5 cols=60>LEFT fix login bug RIGHT</textarea>'); f.focus(); f.setSelectionRange(5,18)",
        text: Some("fix login bug"),
        writable: false,
        keeps: "",
    },
    Case {
        name: "page text",
        setup: "put('<p id=f>LEFT fix login bug RIGHT</p>'); document.activeElement.blur(); pick(f.firstChild,5,18)",
        text: Some("fix login bug"),
        writable: false,
        keeps: "",
    },
    Case {
        name: "page text, nothing selected",
        setup: "put('<p id=f>private page text</p>'); document.activeElement.blur(); getSelection().removeAllRanges()",
        text: None,
        writable: false,
        keeps: "",
    },
    Case {
        name: "password",
        setup: "put('<input id=f type=password value=\"fix login bug\">'); f.focus(); f.select()",
        text: None,
        writable: false,
        keeps: "",
    },
    Case {
        name: "web terminal",
        setup: "put('<div class=xterm><textarea id=f class=xterm-helper-textarea rows=5 cols=60>fix login bug</textarea></div>'); f.focus(); f.setSelectionRange(3,3)",
        text: None,
        writable: false,
        keeps: "",
    },
];

const PAGE: &str = r#"<!doctype html><meta charset=utf-8><title>Spellcraft browser test</title>
<body style="font:18px sans-serif"><main id=root></main><script>
let id = -1;
const put = h => { root.innerHTML = h };
const pick = (n, a, b) => getSelection().setBaseAndExtent(n, a, n, b);
async function sync() {
  const el = document.getElementById('f');
  const text = !el ? '' : 'value' in el ? el.value : el.innerText;
  try {
    const r = await fetch('/sync', { method: 'POST',
      body: [id, document.hasFocus(), text, el ? el.innerHTML : ''].join('\x1f') });
    const [next, js] = (await r.text()).split('\x1f');
    if (+next !== id) { (0, eval)(js); id = +next; }
  } catch (e) { document.title = 'Error: ' + e; }
  setTimeout(sync, 60);
}
sync();
</script>"#;

#[derive(Default, Clone)]
struct Seen {
    id: i32,
    focus: bool,
    text: String,
    html: String,
}
#[derive(Default)]
struct Page {
    case: Mutex<(i32, &'static str)>,
    seen: Mutex<Seen>,
}

fn answer(page: &Page, mut s: TcpStream) -> Option<()> {
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut data = Vec::new();
    let mut chunk = [0; 4096];
    let (head, body) = loop {
        let n = s.read(&mut chunk).ok().filter(|n| *n > 0)?;
        data.extend_from_slice(&chunk[..n]);
        let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
        let len: usize = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .map_or(0, |v| v.trim().parse().unwrap());
        while data.len() < end + 4 + len {
            let n = s.read(&mut chunk).ok().filter(|n| *n > 0)?;
            data.extend_from_slice(&chunk[..n]);
        }
        break (head, String::from_utf8_lossy(&data[end + 4..]).into_owned());
    };
    let reply = if head.starts_with("post /sync") {
        let mut parts = body.splitn(4, '\x1f').map(str::to_owned);
        *page.seen.guard() = Seen {
            id: parts.next()?.parse().ok()?,
            focus: parts.next()? == "true",
            text: parts.next()?,
            html: parts.next()?,
        };
        let (id, js) = *page.case.guard();
        format!("{id}\x1f{js}")
    } else {
        PAGE.to_owned()
    };
    write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    )
    .ok()
}

/// Every known browser that is installed, by name and path.
fn installed() -> Vec<(&'static str, PathBuf)> {
    let roots = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"];
    [
        ("chrome", r"Google\Chrome\Application\chrome.exe"),
        ("edge", r"Microsoft\Edge\Application\msedge.exe"),
        ("firefox", r"Mozilla Firefox\firefox.exe"),
        (
            "brave",
            r"BraveSoftware\Brave-Browser\Application\brave.exe",
        ),
        ("vivaldi", r"Vivaldi\Application\vivaldi.exe"),
        ("opera", r"Programs\Opera\opera.exe"),
    ]
    .into_iter()
    .filter_map(|(name, path)| {
        roots
            .iter()
            .filter_map(std::env::var_os)
            .map(|r| PathBuf::from(r).join(path))
            .find(|p| p.exists())
            .map(|p| (name, p))
    })
    .collect()
}

fn pump() {
    unsafe {
        let mut m = MSG::default();
        while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
fn until(secs: u64, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        pump();
        if done() {
            return true;
        }
        sleep(Duration::from_millis(30));
    }
    false
}

/// The real app may take focus because its shortcut was just pressed. A test has
/// no such right, so it borrows the foreground window's.
pub fn borrow_front(window: HWND) {
    unsafe {
        let me = GetCurrentThreadId();
        let front = GetWindowThreadProcessId(GetForegroundWindow(), null_mut());
        AttachThreadInput(me, front, 1);
        SetForegroundWindow(window);
        AttachThreadInput(me, front, 0);
    }
}

fn bring_forward(window: HWND) -> bool {
    // A new Firefox profile makes Windows ask about the taskbar, and that prompt
    // keeps the front.
    if in_front().contains("Windows.UI.Core.CoreWindow") {
        let _ = decline_pin();
        until(1, || !in_front().contains("Windows.UI.Core.CoreWindow"));
    }
    borrow_front(window);
    until(2, || unsafe { GetForegroundWindow() } == window)
}

fn page_window() -> Option<HWND> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> i32 {
        let mut title = [0u16; 200];
        let n = GetWindowTextW(h, title.as_mut_ptr(), 200);
        if IsWindowVisible(h) != 0
            && String::from_utf16_lossy(&title[..n as usize]).starts_with("Spellcraft browser test")
        {
            *(out as *mut HWND) = h;
            return 0;
        }
        1
    }
    let mut found: HWND = null_mut();
    unsafe { EnumWindows(Some(each), &mut found as *mut HWND as LPARAM) };
    (!found.is_null()).then_some(found)
}

/// Chooses "No, thanks" when Windows asks whether to pin Firefox to the taskbar.
fn decline_pin() -> windows::core::Result<()> {
    use windows::Win32::{Foundation::HWND, System::Com::*, UI::Accessibility::*};
    std::thread::spawn(|| unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let ui: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        let named = |name: &str| {
            ui.CreatePropertyCondition(UIA_NamePropertyId, &windows::core::BSTR::from(name).into())
        };
        let prompt = ui.ElementFromHandle(HWND(GetForegroundWindow()))?;
        prompt.FindFirst(
            TreeScope_Descendants,
            &named("Would you like to pin Firefox to your taskbar?")?,
        )?;
        let buttons = ui.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &UIA_ButtonControlTypeId.0.into(),
        )?;
        prompt
            .FindFirst(
                TreeScope_Descendants,
                &ui.CreateAndCondition(&named("No, thanks")?, &buttons)?,
            )?
            .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?
            .Invoke()
    })
    .join()
    .unwrap()
}

/// The class and program of the window in front. Not its title.
fn in_front() -> String {
    let mut class = [0u16; 200];
    let mut process = 0;
    let n = unsafe {
        let h = GetForegroundWindow();
        GetWindowThreadProcessId(h, &mut process);
        GetClassNameW(h, class.as_mut_ptr(), 200)
    };
    let class = String::from_utf16_lossy(&class[..n as usize]);
    format!("{class:?} of process {process}")
}

/// Presses and releases one key with Ctrl, and Shift if asked.
fn press(letter: u16, shift: bool) {
    let key = |vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let mut keys = vec![key(VK_CONTROL, 0)];
    if shift {
        keys.push(key(VK_SHIFT, 0));
    }
    keys.extend([key(letter, 0), key(letter, KEYEVENTF_KEYUP)]);
    if shift {
        keys.push(key(VK_SHIFT, KEYEVENTF_KEYUP));
    }
    keys.push(key(VK_CONTROL, KEYEVENTF_KEYUP));
    unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) };
}
fn undo() {
    press(VK_Z, false)
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect()
}

fn check(case: &Case, id: i32, page: &Page, root: HWND, popup: HWND) -> Result<String, String> {
    if !bring_forward(root) {
        return Err(format!(
            "the browser did not come to the front of {}",
            in_front()
        ));
    }
    *page.case.guard() = (id, case.setup);
    if !until(5, || page.seen.guard().id == id && page.seen.guard().focus) {
        return Err(format!("the page was not ready: {}", page.seen.guard().id));
    }
    sleep(Duration::from_millis(250));
    let before = page.seen.guard().clone();
    let start = Instant::now();
    let got = capture();
    let took = start.elapsed().as_millis();
    let text = got
        .as_ref()
        .map(|c| c.text.trim_end().replace("\r\n", "\n"));
    if text.as_deref() != case.text {
        return Err(format!("captured {text:?} in {took} ms"));
    }
    let Some(got) = got else {
        return Ok(format!("nothing read, as it should be ({took} ms)"));
    };
    if got.context.host != "127.0.0.1" {
        return Err(format!("site was {:?}", got.context.host));
    }
    if got.writable != case.writable {
        return Err(format!("writable was {}", got.writable));
    }
    if !bring_forward(popup) {
        return Err("the popup did not come to the front".into());
    }
    sleep(Duration::from_millis(300));
    if !valid() {
        return Err("the target was lost while the popup was in front".into());
    }
    if !case.writable {
        return Ok(format!("read only ({took} ms)"));
    }

    let start = Instant::now();
    let outcome = replace(REWRITE);
    let wrote = start.elapsed().as_millis();
    let expected = squash(&before.text).replace(&squash(case.text.unwrap()), &squash(REWRITE));
    let ok = until(2, || squash(&page.seen.guard().text) == expected);
    let after = page.seen.guard().clone();
    if outcome != ReplaceOutcome::Replaced || !ok {
        return Err(format!("{outcome:?}, page has {:?}", after.text));
    }
    if !after.html.contains(case.keeps) {
        return Err(format!("formatting was lost: {}", after.html));
    }
    undo();
    if !until(2, || {
        squash(&page.seen.guard().text) == squash(&before.text)
    }) {
        return Err(format!("one Undo left {:?}", page.seen.guard().text));
    }
    if case
        .text
        .is_none_or(|t| !before.text.contains(&format!("LEFT {t} RIGHT")))
    {
        return Ok(format!("read {took} ms, replaced {wrote} ms, undone"));
    }

    // The instant shortcut: the same edit, with the browser in front throughout.
    clear();
    *page.case.guard() = (id + 1000, case.setup);
    until(5, || {
        page.seen.guard().id == id + 1000 && page.seen.guard().focus
    });
    sleep(Duration::from_millis(250));
    if !capture().is_some_and(|c| c.selected && c.writable) || !valid() {
        return Err("instant: nothing to replace".into());
    }
    let outcome = replace(REWRITE);
    if outcome != ReplaceOutcome::Replaced
        || !until(2, || squash(&page.seen.guard().text) == expected)
    {
        return Err(format!(
            "instant: {outcome:?}, page has {:?}",
            page.seen.guard().text
        ));
    }
    Ok(format!(
        "read {took} ms, replaced {wrote} ms, undone, instant too"
    ))
}

/// The page changes the text while the popup is open: Replace must leave it alone.
fn stale(id: i32, page: &Page, root: HWND, popup: HWND) -> Result<String, String> {
    bring_forward(root);
    *page.case.guard() = (id, CASES[0].setup);
    until(5, || page.seen.guard().id == id && page.seen.guard().focus);
    sleep(Duration::from_millis(250));
    if !capture().is_some_and(|c| c.writable) {
        return Err("nothing captured".into());
    }
    bring_forward(popup);
    *page.case.guard() = (id + 1, "f.value = 'LEFT something new RIGHT'");
    until(5, || page.seen.guard().text.contains("something new"));
    sleep(Duration::from_millis(300));
    let outcome = replace(REWRITE);
    sleep(Duration::from_millis(300));
    let text = page.seen.guard().text.clone();
    if outcome == ReplaceOutcome::NotReplaced && text == "LEFT something new RIGHT" {
        Ok("left alone".into())
    } else {
        Err(format!("{outcome:?}, page has {text:?}"))
    }
}

fn clipboard_text() -> String {
    unsafe {
        // Clipboard history opens it for a moment after every change.
        if !until(2, || OpenClipboard(null_mut()) != 0) {
            return "(held by another program)".into();
        }
        let mem = GetClipboardData(13);
        let mut out = String::new();
        if !mem.is_null() {
            let p = GlobalLock(mem) as *const u16;
            let len = (0..).take_while(|i| *p.add(*i) != 0).count();
            out = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            GlobalUnlock(mem);
        }
        CloseClipboard();
        out
    }
}

fn logger(name: &str) -> impl Fn(String) {
    let log = std::env::temp_dir().join(name);
    let _ = std::fs::remove_file(&log);
    move |line: String| {
        println!("{line}");
        let mut f = std::fs::File::options()
            .create(true)
            .append(true)
            .open(&log)
            .unwrap();
        writeln!(f, "{line}").unwrap();
    }
}

/// Writes the app's own log lines, such as why nothing was captured.
struct Reasons;
impl log::Log for Reasons {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        if r.target().starts_with("spellcraft") {
            let log = std::env::temp_dir().join("spellcraft-browsers.log");
            if let Ok(mut f) = std::fs::File::options().append(true).open(log) {
                let _ = writeln!(f, "      {}", r.args());
            }
        }
    }
    fn flush(&self) {}
}

/// Opens the test page in a browser with a temporary profile.
fn launch(name: &str, exe: &std::path::Path) -> (Arc<Page>, std::process::Child, PathBuf) {
    let page = Arc::new(Page::default());
    page.seen.guard().id = -9;
    *page.case.guard() = (-1, "");
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/", server.local_addr().unwrap().port());
    {
        let page = page.clone();
        std::thread::spawn(move || {
            for s in server.incoming().flatten() {
                let page = page.clone();
                std::thread::spawn(move || answer(&page, s));
            }
        });
    }
    let (child, profile) = open(name, exe, &url);
    (page, child, profile)
}

/// Opens an address in a browser with a temporary profile.
fn open(name: &str, exe: &std::path::Path, url: &str) -> (std::process::Child, PathBuf) {
    let profile =
        std::env::temp_dir().join(format!("spellcraft-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&profile).unwrap();
    let mut command = Command::new(exe);
    if name == "firefox" {
        // A new profile covers the page with welcome screens, which take the focus.
        let quiet = [
            "browser.preonboarding.enabled",
            "browser.aboutwelcome.enabled",
            "browser.shell.checkDefaultBrowser",
            "datareporting.policy.dataSubmissionEnabled",
        ]
        .map(|name| format!("user_pref(\"{name}\", false);\n"));
        std::fs::write(profile.join("user.js"), quiet.concat()).unwrap();
        command.args(["-no-remote", "-new-instance", "-profile"]);
        command.arg(&profile);
    } else {
        command.arg(format!("--user-data-dir={}", profile.display()));
        command.args([
            "--no-first-run",
            "--no-default-browser-check",
            "--new-window",
        ]);
    }
    let child = command.arg(url).spawn().unwrap();
    (child, profile)
}

#[test]
#[ignore = "takes over the screen, keyboard and clipboard"]
fn browsers() {
    let say = logger("spellcraft-browsers.log");
    if log::set_logger(&Reasons).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    watch_firefox();
    let popup = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Spellcraft test popup"),
            WS_POPUP | WS_VISIBLE | WS_BORDER,
            40,
            40,
            220,
            60,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(!popup.is_null());
    TEST_POPUP.store(popup, std::sync::atomic::Ordering::Relaxed);
    // Gives the clipboard back at the end, and refuses to run if it cannot.
    let _kept = clipboard::Saved::new(popup).expect("the clipboard cannot be preserved");

    let found = installed();
    let only = std::env::var("SPELLCRAFT_ONLY").unwrap_or_default();
    let mut failures = Vec::new();
    for name in std::env::var("SPELLCRAFT_REQUIRE")
        .unwrap_or_default()
        .split(',')
        .filter(|n| !n.is_empty())
    {
        if !found.iter().any(|(n, _)| *n == name) {
            failures.push(format!("{name} is not installed"));
        }
    }
    for (name, exe) in found {
        if !only.is_empty() && !only.split(',').any(|o| o == name) {
            continue;
        }
        let (page, mut child, profile) = launch(name, &exe);
        let ready = until(40, || page.seen.guard().id == -1 && page_window().is_some());
        say(format!("== {name} ({})", exe.display()));
        if ready {
            let root = page_window().unwrap();
            // Firefox starts sharing its text when it comes to the front.
            bring_forward(root);
            until(2, || false);
            for (i, case) in CASES.iter().enumerate() {
                clipboard::copy(popup, "user's clipboard");
                let result = check(case, i as i32, &page, root, popup);
                clear();
                let left = clipboard_text();
                let result = result.and_then(|r| {
                    (left == "user's clipboard")
                        .then_some(r)
                        .ok_or(format!("the clipboard now has {left:?}"))
                });
                match result {
                    Ok(how) => say(format!("ok    {}: {how}", case.name)),
                    Err(why) => {
                        say(format!("FAIL  {}: {why}", case.name));
                        failures.push(format!("{name}, {}: {why}", case.name));
                    }
                }
            }
            match stale(100, &page, root, popup) {
                Ok(how) => say(format!("ok    text changed meanwhile: {how}")),
                Err(why) => {
                    say(format!("FAIL  text changed meanwhile: {why}"));
                    failures.push(format!("{name}, text changed meanwhile: {why}"));
                }
            }
            clear();
            unsafe { PostMessageW(root, WM_CLOSE, 0, 0) };
        } else {
            say("FAIL  the page did not open".into());
            failures.push(format!("{name}: the page did not open"));
        }
        until(5, || page_window().is_none());
        let _ = child.kill();
        let _ = child.wait();
        // Helpers can hold files for a moment after the browser closes.
        until(10, || std::fs::remove_dir_all(&profile).is_ok());
    }
    say(format!("done: {} failed", failures.len()));
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Presses the real Ctrl+Shift+U with the installed, running Spellcraft, in a native
/// text box and every browser. Each rewrite is a small paid request.
#[test]
#[ignore = "uses the installed app, takes over the screen and spends credits"]
fn installed_app() {
    let say = logger("spellcraft-installed.log");
    let mut failures = Vec::new();
    let judge = |name: &str, before: &str, now: &dyn Fn() -> String, failures: &mut Vec<String>| {
        press(VK_U, true);
        let start = Instant::now();
        let changed = until(25, || now() != before);
        let took = start.elapsed().as_millis();
        sleep(Duration::from_millis(500));
        // Too late to cancel: this must neither open the popup nor start again.
        let front = unsafe { GetForegroundWindow() };
        press(VK_U, true);
        until(1, || false);
        let undisturbed = unsafe { GetForegroundWindow() } == front;
        let after = now();
        let good = changed
            && undisturbed
            && after.starts_with("LEFT ")
            && after.trim_end().ends_with(" RIGHT")
            && !after.contains("fix login bug pls");
        let mut line = format!("{name}: {took} ms, {after:?}");
        let mut ok = good;
        if good {
            undo();
            if !until(3, || now() == before) {
                ok = false;
                line += &format!("; one Undo left {:?}", now());
            }
        }
        say(format!("{} {line}", if ok { "ok   " } else { "FAIL " }));
        if !ok {
            failures.push(line);
        }
    };
    let before = "LEFT fix login bug pls RIGHT";

    let field = unsafe {
        CreateWindowExW(
            0,
            w!("EDIT"),
            w!("LEFT fix login bug pls RIGHT"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE | (ES_MULTILINE | ES_AUTOVSCROLL) as u32,
            80,
            80,
            700,
            300,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    clipboard::copy(field, "user's clipboard");
    bring_forward(field);
    unsafe {
        SetFocus(field);
        SendMessageW(field, EM_SETSEL, 5, 22);
    }
    let text = || {
        let mut out = [0u16; 4000];
        let n = unsafe { GetWindowTextW(field, out.as_mut_ptr(), 4000) };
        String::from_utf16_lossy(&out[..n as usize])
    };
    until(1, || false);
    // Reading the text box from Spellcraft needs this thread to answer.
    judge("native text box", before, &text, &mut failures);
    unsafe { DestroyWindow(field) };

    for (name, exe) in installed() {
        let (page, mut child, profile) = launch(name, &exe);
        if until(40, || page.seen.guard().id == -1 && page_window().is_some()) {
            let root = page_window().unwrap();
            // Firefox starts sharing its text when it comes to the front.
            bring_forward(root);
            until(2, || false);
            for (i, (kind, setup)) in [
                ("text box", "put('<textarea id=f rows=5 cols=60>LEFT fix login bug pls RIGHT</textarea>'); f.focus(); f.setSelectionRange(5,22)"),
                ("rich editor", "put('<div id=f contenteditable role=textbox><p>LEFT fix login bug pls RIGHT</p></div>'); f.focus(); pick(f.querySelector('p').firstChild,5,22)"),
            ]
            .into_iter()
            .enumerate()
            {
                bring_forward(root);
                *page.case.guard() = (i as i32, setup);
                until(5, || page.seen.guard().id == i as i32 && page.seen.guard().focus);
                sleep(Duration::from_millis(400));
                judge(
                    &format!("{name} {kind}"),
                    before,
                    &|| page.seen.guard().text.trim_end().to_owned(),
                    &mut failures,
                );
            }
            // Pressed twice: cancelled, nothing changes.
            sleep(Duration::from_millis(300));
            press(VK_U, true);
            sleep(Duration::from_millis(250));
            press(VK_U, true);
            until(6, || false);
            let text = page.seen.guard().text.trim_end().to_owned();
            let ok = text == before && unsafe { GetForegroundWindow() } == root;
            say(format!(
                "{} {name} cancel: {text:?}",
                if ok { "ok   " } else { "FAIL " }
            ));
            if !ok {
                failures.push(format!("{name} cancel: {text:?}"));
            }
            unsafe { PostMessageW(root, WM_CLOSE, 0, 0) };
        } else {
            failures.push(format!("{name}: the page did not open"));
        }
        until(5, || page_window().is_none());
        let _ = child.kill();
        let _ = child.wait();
        until(10, || std::fs::remove_dir_all(&profile).is_ok());
    }
    let left = clipboard_text();
    if left != "user's clipboard" {
        failures.push(format!("the clipboard now has {left:?}"));
    }
    say(format!("done: {} failed {failures:?}", failures.len()));
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Public pages with a text box that needs no account. Nothing is ever submitted.
const SITES: &[(&str, &str)] = &[
    ("DuckDuckGo search", "https://duckduckgo.com/"),
    (
        "W3Schools text area",
        "https://www.w3schools.com/tags/tryit.asp?filename=tryhtml_textarea",
    ),
    (
        "Lexical editor",
        "https://playground.lexical.dev/?emptyEditor=true",
    ),
    (
        "CKEditor",
        "https://ckeditor.com/docs/ckeditor5/latest/examples/builds/classic-editor.html",
    ),
    (
        "Tiptap editor",
        "https://tiptap.dev/docs/examples/basics/default-text-editor",
    ),
];

fn windows_shown() -> Vec<usize> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> i32 {
        if IsWindowVisible(h) != 0
            && GetWindowTextLengthW(h) > 0
            && (gecko(&class_name(h)) || class_name(h).starts_with("chrome_widgetwin"))
        {
            (*(out as *mut Vec<usize>)).push(h as usize);
        }
        1
    }
    let mut out: Vec<usize> = Vec::new();
    unsafe { EnumWindows(Some(each), &mut out as *mut _ as LPARAM) };
    out
}

/// The text and focus of the largest text box in the page, focusing it if asked.
fn site_box(root: HWND, focus: bool) -> Option<(String, bool)> {
    use windows::Win32::{Foundation::HWND, System::Com::*, UI::Accessibility::*};
    let root = root as usize;
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let ui: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        let kind = |id: UIA_CONTROLTYPE_ID| {
            ui.CreatePropertyCondition(UIA_ControlTypePropertyId, &id.0.into())
        };
        let pages = ui
            .ElementFromHandle(HWND(root as *mut _))
            .ok()?
            .FindAll(
                TreeScope_Descendants,
                &kind(UIA_DocumentControlTypeId).ok()?,
            )
            .ok()?;
        let edit = ui
            .CreateOrCondition(
                &kind(UIA_EditControlTypeId).ok()?,
                &kind(UIA_ComboBoxControlTypeId).ok()?,
            )
            .ok()?;
        let mut best = None;
        for p in 0..pages.Length().ok()? {
            let Ok(boxes) = pages
                .GetElement(p)
                .and_then(|p| p.FindAll(TreeScope_Descendants, &edit))
            else {
                continue;
            };
            for i in 0..boxes.Length().unwrap_or(0) {
                let Ok(e) = boxes.GetElement(i) else { continue };
                let Ok(r) = e.CurrentBoundingRectangle() else {
                    continue;
                };
                let area = (r.right - r.left) * (r.bottom - r.top);
                if area > best.as_ref().map_or(0, |(a, _)| *a) {
                    best = Some((area, e));
                }
            }
        }
        let e = best?.1;
        if focus {
            let _ = e.SetFocus();
        }
        let text = e
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .and_then(|p| p.DocumentRange()?.GetText(-1))
            .ok()?
            .to_string();
        Some((text, e.CurrentHasKeyboardFocus().is_ok_and(|b| b.as_bool())))
    })
    .join()
    .ok()?
}

fn type_text(text: &str) {
    for unit in text.encode_utf16() {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | flags,
                    ..Default::default()
                },
            },
        };
        let keys = [key(0), key(KEYEVENTF_KEYUP)];
        unsafe { SendInput(2, keys.as_ptr(), size_of::<INPUT>() as i32) };
        sleep(Duration::from_millis(15));
    }
}

fn try_site(root: HWND) -> Result<String, String> {
    let draft = "fix login bug pls";
    if !until(25, || site_box(root, false).is_some()) {
        return Err("no text box found".into());
    }
    until(3, || false);
    bring_forward(root);
    if !until(8, || site_box(root, true).is_some_and(|b| b.1)) {
        return Err(format!(
            "the text box did not take focus; {} in front",
            in_front()
        ));
    }
    let now = || {
        site_box(root, false)
            .unwrap_or_default()
            .0
            .trim()
            .to_owned()
    };
    press(VK_A, false);
    sleep(Duration::from_millis(300));
    type_text(draft);
    if !until(4, || now() == draft) {
        return Err(format!("typing did not work: {} characters", now().len()));
    }
    // Editors group quick edits into one Undo step.
    sleep(Duration::from_millis(1500));
    press(VK_A, false);
    sleep(Duration::from_millis(400));
    press(VK_U, true);
    let start = Instant::now();
    if !until(25, || !now().is_empty() && now() != draft) {
        return Err(format!("not replaced; {} in front", in_front()));
    }
    let took = start.elapsed().as_millis();
    sleep(Duration::from_millis(700));
    let after = now();
    if after.contains(draft) || unsafe { GetForegroundWindow() } != root {
        return Err(format!("wrong result {after:?}; {} in front", in_front()));
    }
    undo();
    if !until(3, || now() == draft) {
        return Err(format!("one Undo left {:?}", now()));
    }
    Ok(format!("{took} ms, {after:?}, undone"))
}

/// Presses the real Ctrl+Shift+U on public websites. Each rewrite is a small paid request.
#[test]
#[ignore = "uses the installed app and public websites, takes over the screen and spends credits"]
fn live_sites() {
    let say = logger("spellcraft-live.log");
    let mut failures = Vec::new();
    for (name, exe) in installed() {
        for (site, url) in SITES {
            let before = windows_shown();
            let (mut child, profile) = open(name, &exe, url);
            let new = || windows_shown().into_iter().find(|h| !before.contains(h));
            until(20, || new().is_some());
            let result = match new() {
                Some(root) => {
                    let root = root as HWND;
                    bring_forward(root);
                    let result = try_site(root);
                    // The page may ask about unsaved text, so end this copy of the browser.
                    unsafe {
                        let process = OpenProcess(PROCESS_TERMINATE, 0, pid(root));
                        TerminateProcess(process, 0);
                        CloseHandle(process);
                    }
                    result
                }
                None => Err("the browser did not open".into()),
            };
            match result {
                Ok(how) => say(format!("ok    {name}, {site}: {how}")),
                Err(why) => {
                    say(format!("FAIL  {name}, {site}: {why}"));
                    failures.push(format!("{name}, {site}: {why}"));
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            until(10, || std::fs::remove_dir_all(&profile).is_ok());
        }
    }
    say(format!("done: {} failed", failures.len()));
    assert!(failures.is_empty(), "{failures:#?}");
}
