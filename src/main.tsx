import {
  Fragment,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Accessibility,
  Check,
  CheckCircle2,
  ChevronDown,
  CircleAlert,
  Coins,
  Cpu,
  Eye,
  EyeOff,
  KeyRound,
  Keyboard,
  LoaderCircle,
  LockKeyhole,
  MessageCircleQuestionMark,
  MousePointer2,
  Power,
  RefreshCw,
  Settings as Gear,
  ShieldCheck,
  X,
  type LucideIcon,
} from "lucide-react";
import logo from "./mark.svg";
import { diffWords } from "./diff";
import { LINT_TIP, needsTip } from "./lint";
import "./style.css";
import "./windows.css";

const windows = navigator.platform.startsWith("Win");
if (windows) {
  const root = document.documentElement;
  root.classList.add("windows");
  // WebView2 doesn't consistently expose the user's Fluent accent shades.
  const refreshAccent = async () => {
    try {
      const colors = await invoke<[string, string] | null>("accent_colors");
      if (colors) {
        root.style.setProperty("--accent-light", colors[0]);
        root.style.setProperty("--accent-dark", colors[1]);
      }
    } catch {
      // Keep the Fluent defaults outside the desktop runtime.
    }
  };
  void refreshAccent();
  window.addEventListener("focus", refreshAccent);
}
const nativeSwitch = !windows && "switch" in document.createElement("input");

type Profile = "general" | "chat" | "coding" | "image" | "human";
type Mode = "polish" | "clarify" | "spec" | "shorten";
type Clarification = { label: string; answer: string };
type Gap = { label: string; options: string[] };
const profileNames: Record<Profile, string> = {
  general: "General",
  chat: "Chat assistant",
  coding: "Coding agent",
  image: "Image generator",
  human: "Person",
};
const modeNames: Record<Mode, string> = {
  polish: "Polish",
  clarify: "Clarify",
  spec: "Spec",
  shorten: "Shorten",
};
const isProfile = (p: unknown): p is Profile =>
  typeof p === "string" && Object.hasOwn(profileNames, p);
const isMode = (m: unknown): m is Mode =>
  typeof m === "string" && Object.hasOwn(modeNames, m);
type Settings = {
  model: string;
  shortcut: string;
  floating: boolean;
  login: boolean;
  connected: boolean;
  access: boolean;
  onboarded: boolean;
  registered: boolean;
  gaps: boolean;
  credits: boolean;
  spellbook: string;
  notes: Partial<Record<Profile, string>>;
  modes: Partial<Record<Profile, Mode>>;
  overrides: Record<string, { profile: Profile; app: string }>;
};
// Older backends omit the newer fields.
const withDefaults = (s: Partial<Settings>) =>
  ({
    ...s,
    gaps: s.gaps ?? true,
    credits: s.credits ?? false,
    spellbook: s.spellbook ?? "",
    notes: s.notes ?? {},
    modes: s.modes ?? {},
    overrides: s.overrides ?? {},
  }) as Settings;
// Resolves to false when the backend refused the change (the error is shown).
type Configure = (action: string, value?: string) => Promise<boolean>;
type Credits = { remaining: number; scope: "account" | "key" };
type View = {
  id: number;
  revision: number;
  phase: "" | "input" | "streaming" | "ready" | "error";
  text: string;
  error: string;
  manual: boolean;
  replace: boolean;
  lost: boolean;
  original: string;
  profile: Profile;
  mode: Mode;
  gaps: Gap[];
  clarifications: Clarification[];
  app: string;
};
// Older backends, and the first status call, may omit the newer fields.
const normalize = (v: Partial<View>) =>
  ({
    ...v,
    text: v.text ?? "",
    error: v.error ?? "",
    original: v.original ?? "",
    profile: isProfile(v.profile) ? v.profile : "general",
    mode: isMode(v.mode) ? v.mode : "clarify",
    gaps: Array.isArray(v.gaps) ? v.gaps : [],
    clarifications: Array.isArray(v.clarifications) ? v.clarifications : [],
    app: v.app ?? "",
  }) as View;
const models: Record<string, string> = {
  "deepseek/deepseek-v4.1-flash-1214": "DeepSeek V4.1 Flash",
  "mistralai/mistral-5-flash": "Mistral 5 Flash",
  "xiaomi/mimo-v2.6-flash": "MiMo V2.6 Flash",
  "mistralai/mistral-5-nano": "Mistral 5 Nano",
  "z-ai/glm-5.3-flash": "GLM-5.3 Flash",
};
function Wordmark() {
  return (
    <span className="wordmark">
      <img src={logo} alt="" draggable={false} />
      Spellcraft
    </span>
  );
}

function Row({
  icon: Icon,
  title,
  desc,
  children,
}: {
  icon?: LucideIcon;
  title: string;
  desc: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="row">
      {windows && Icon && <Icon className="row-icon" size={18} aria-hidden />}
      <div className="label">
        <strong>{title}</strong>
        <p>{desc}</p>
      </div>
      {children}
    </section>
  );
}
function Toggle({
  checked,
  label,
  toggle,
}: {
  checked: boolean;
  label: string;
  toggle: () => void;
}) {
  if (nativeSwitch) {
    return (
      <input
        type="checkbox"
        role="switch"
        aria-label={label}
        ref={(node) => {
          node?.setAttribute("switch", "");
        }}
        checked={checked}
        onChange={toggle}
      />
    );
  }
  return (
    <>
      {windows && (
        <span aria-hidden className="switch-label">
          {checked ? "On" : "Off"}
        </span>
      )}
      <button
        role="switch"
        aria-checked={checked}
        aria-label={label}
        onClick={toggle}
      >
        <i />
      </button>
    </>
  );
}
function Shortcut({
  settings: s,
  configure,
}: {
  settings: Settings;
  configure: Configure;
}) {
  const [recording, setRecording] = useState(false);
  const symbols: Record<string, string> = windows
    ? { Command: "Win", Control: "Ctrl" }
    : {
        Command: "⌘",
        Shift: "⇧",
        Control: "⌃",
        Alt: "⌥",
      };
  return (
    <button
      className={"shortcut " + (recording ? "active" : "")}
      aria-label="Change keyboard shortcut"
      onClick={(e) => {
        e.currentTarget.focus();
        setRecording(true);
      }}
      onBlur={() => setRecording(false)}
      onKeyDown={(e) => {
        if (!recording || e.key === "Tab") return;
        e.preventDefault();
        if (e.key === "Escape") {
          setRecording(false);
          return;
        }
        if (!e.metaKey && !e.ctrlKey && !e.altKey) return;
        if (!/^(Key[A-Z]|Digit[0-9]|Space)$/.test(e.code)) return;
        const shortcut = [
          e.ctrlKey && "Control",
          e.altKey && "Alt",
          e.shiftKey && "Shift",
          e.metaKey && "Command",
          e.code.replace(/^(Key|Digit)/, ""),
        ]
          .filter(Boolean)
          .join("+");
        setRecording(false);
        void configure("shortcut", shortcut);
      }}
    >
      {recording
        ? "Type shortcut"
        : s.shortcut
            .split("+")
            .map((k) => <kbd key={k}>{symbols[k] || k}</kbd>)}
    </button>
  );
}
const usd = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
});
// The balance is masked like a password unless the user chooses to see it.
// The eye button saves that choice as a setting: while it is on, a fresh
// balance is fetched each time Settings opens; while it is off, the number is
// neither fetched nor in the page.
function CreditsRow({
  on,
  save,
  fail,
}: {
  on: boolean;
  save: (on: boolean) => Promise<boolean>;
  fail: (message: string) => void;
}) {
  const [credits, setCredits] = useState<Credits>();
  const [loading, setLoading] = useState(false);
  const request = useRef(0);
  const asked = useRef(false);
  const latest = useRef(on);
  latest.current = on;
  const hide = () => {
    request.current++;
    setCredits(undefined);
    setLoading(false);
  };
  const load = async () => {
    const id = ++request.current;
    // A reveal the user just asked for is undone if it fails; a failed lookup
    // when Settings opens leaves their saved choice alone.
    const revert = asked.current;
    asked.current = false;
    setLoading(true);
    fail("");
    try {
      const next = await invoke<Credits>("credits");
      if (id === request.current) setCredits(next);
    } catch (e) {
      if (id !== request.current) return;
      setCredits(undefined);
      // Saving clears the error line, so turn the setting off first.
      if (revert) await save(false);
      fail(String(e));
    } finally {
      if (id === request.current) setLoading(false);
    }
  };
  useEffect(() => {
    if (on) void load();
    else hide();
  }, [on]);
  useEffect(() => {
    // Settings reopened: refresh the balance if it is shown, else keep it out.
    const off = listen("refresh", () =>
      latest.current ? void load() : hide(),
    );
    return () => {
      void off.then((f) => f());
    };
  }, []);
  const toggle = () => {
    asked.current = !on;
    void save(!on);
  };
  const label = on ? "Hide credits" : "Show credits";
  return (
    <Row
      icon={Coins}
      title="Remaining credits"
      desc={
        !credits
          ? on
            ? "Your OpenRouter balance."
            : "Your OpenRouter balance. Click the eye to show it here."
          : credits.scope === "account"
            ? "Your OpenRouter account balance."
            : "Left on this key’s spending limit."
      }
    >
      <output
        className={"credits " + (credits ? "" : "masked")}
        aria-label="Remaining credits"
      >
        {credits ? usd.format(credits.remaining) : "••••••"}
      </output>
      <button
        className="icon"
        title={label}
        aria-label={label}
        aria-pressed={on}
        onClick={toggle}
      >
        {loading ? (
          <LoaderCircle size={15} className="spin" />
        ) : on ? (
          <EyeOff size={15} />
        ) : (
          <Eye size={15} />
        )}
      </button>
    </Row>
  );
}
const NOTE_LIMIT = 600;
// Counts characters as the backend does (code points, not UTF-16 units).
const length = (text: string) => [...text].length;
// One Spellbook note. Edits stay local until the field loses focus; a refresh
// from the backend never overwrites text the user is typing.
function SpellbookNote({
  id,
  label,
  saved,
  placeholder,
  configure,
  action,
}: {
  id: string;
  label: string;
  saved: string;
  placeholder: string;
  configure: Configure;
  action: string;
}) {
  const [text, setText] = useState(saved);
  const editing = useRef(false);
  // Text sent but not yet reflected in `saved`, so a quick refocus does not
  // send it twice.
  const sending = useRef<string>(undefined);
  useEffect(() => {
    sending.current = undefined;
    if (!editing.current) setText(saved);
  }, [saved]);
  const count = length(text);
  const over = count > NOTE_LIMIT;
  return (
    <div className="spell">
      <div className="spell-head">
        <label htmlFor={id}>{label}</label>
        <span id={id + "-count"} className={"count " + (over ? "danger" : "")}>
          {count}/{NOTE_LIMIT}
        </span>
      </div>
      <textarea
        id={id}
        rows={2}
        value={text}
        placeholder={placeholder}
        aria-invalid={over}
        aria-describedby={id + "-count"}
        onFocus={() => (editing.current = true)}
        onChange={(e) => setText(e.target.value)}
        onBlur={async () => {
          editing.current = false;
          if (text === saved || text === sending.current) return;
          sending.current = text;
          if (!(await configure(action, text))) sending.current = undefined;
        }}
      />
    </div>
  );
}
function Spellbook({
  settings: s,
  configure,
}: {
  settings: Settings;
  configure: Configure;
}) {
  const placeholders: Record<string, string> = {
    chat: "Example: Answer in plain language and keep it brief.",
    coding:
      "Example: Rust and TypeScript. Tests use cargo test and Playwright.",
    image: "Example: Flat illustration style, muted colors.",
    human: "Example: Friendly but direct. My team uses first names.",
  };
  return (
    <section aria-labelledby="spellbook-title">
      <div className="heading">
        <h2 id="spellbook-title">Spellbook</h2>
        <p>
          Saved locally. Sent with a rewrite only for the destination it belongs
          to.
        </p>
      </div>
      <div className="group">
        <SpellbookNote
          id="note-all"
          label="All destinations"
          saved={s.spellbook}
          placeholder="Example: I’m a backend engineer. I prefer concise answers."
          configure={configure}
          action="spellbook"
        />
        {(["chat", "coding", "image", "human"] as const).map((p) => (
          <SpellbookNote
            key={p}
            id={"note-" + p}
            label={profileNames[p]}
            saved={s.notes[p] ?? ""}
            placeholder={placeholders[p]}
            configure={configure}
            action={"note." + p}
          />
        ))}
      </div>
    </section>
  );
}
function Destinations({
  settings: s,
  configure,
}: {
  settings: Settings;
  configure: Configure;
}) {
  const apps = Object.entries(s.overrides).sort(([a, x], [b, y]) =>
    (x.app || a).localeCompare(y.app || b),
  );
  if (!apps.length) return null;
  return (
    <section aria-labelledby="destinations-title">
      <div className="heading">
        <h2 id="destinations-title">App destinations</h2>
        <p>
          Chosen in the popup. Forget an app to detect it automatically again.
        </p>
      </div>
      <div className="group">
        {apps.map(([bundle, o]) => (
          <Row
            key={bundle}
            title={o.app || bundle}
            desc={isProfile(o.profile) ? profileNames[o.profile] : o.profile}
          >
            <button
              className="push"
              aria-label={`Forget ${o.app || bundle}`}
              onClick={() => configure("forget", bundle)}
            >
              Forget
            </button>
          </Row>
        ))}
      </div>
    </section>
  );
}
function Preferences() {
  const [s, set] = useState<Settings>();
  const [error, fail] = useState("");
  const [custom, setCustom] = useState(false);
  const [model, setModel] = useState("");
  // Remounts the credits row when the key changes, so it shows the new key's
  // balance (or nothing, if showing credits is off).
  const [keyChanges, keyChanged] = useState(0);
  useEffect(() => {
    const refresh = () => {
      invoke<Settings>("settings")
        .then((next) => set(withDefaults(next)))
        .catch((e) => fail(String(e)));
    };
    refresh();
    const unlisten = listen("refresh", refresh);
    window.addEventListener("focus", refresh);
    return () => {
      void unlisten.then((f) => f());
      window.removeEventListener("focus", refresh);
    };
  }, []);
  const configure: Configure = async (action, value = "") => {
    fail("");
    try {
      const next = await invoke<Settings>("configure", { action, value });
      set(withDefaults(next));
      setCustom(false);
      if (action === "key" || action === "remove") keyChanged((n) => n + 1);
      return true;
    } catch (e) {
      fail(String(e));
      return false;
    }
  };
  const setup = s && !s.onboarded;
  useEffect(() => {
    if (setup === undefined) return;
    try {
      void getCurrentWindow()
        .setTitle(setup && !windows ? "" : "Spellcraft Settings")
        .catch(() => {});
    } catch {
      // Outside Tauri there is no native window to title.
    }
  }, [setup]);
  if (!s)
    return (
      <main className="waiting">
        <Wordmark />
        {error || "Opening…"}
      </main>
    );
  const key = (
    <Row
      icon={KeyRound}
      title="OpenRouter API key"
      desc={
        s.connected ? (
          windows ? (
            "Saved in Windows Credential Manager."
          ) : (
            "Saved in your Keychain."
          )
        ) : (
          <>
            Rewrites use your OpenRouter credits.{" "}
            <button className="link" onClick={() => configure("keys")}>
              Get a key
            </button>
          </>
        )
      }
    >
      {s.connected && (
        <button className="push" onClick={() => configure("remove")}>
          Remove
        </button>
      )}
      <button className="push" onClick={() => configure("key")}>
        {s.connected
          ? windows
            ? "Change key…"
            : "Change Key…"
          : windows
            ? "Add API key…"
            : "Add API Key…"}
      </button>
    </Row>
  );
  const access = !windows && (
    <Row
      icon={Accessibility}
      title="Accessibility access"
      desc={
        s.access
          ? "Spellcraft can read and replace selected text."
          : "Allow Spellcraft to read and replace selected text."
      }
    >
      {s.access ? (
        <span className="status">
          <CheckCircle2 size={14} />
          Allowed
        </span>
      ) : (
        <button className="push" onClick={() => configure("access")}>
          Grant Access…
        </button>
      )}
    </Row>
  );
  const shortcut = (
    <Row
      icon={Keyboard}
      title="Keyboard shortcut"
      desc={
        s.registered ? (
          "Click the keys to record a different shortcut."
        ) : (
          <span className="danger">
            This shortcut is in use. Click it to record another.
          </span>
        )
      }
    >
      <Shortcut settings={s} configure={configure} />
    </Row>
  );
  const modelRow = (
    <Row icon={Cpu} title="Model" desc="Used for every rewrite.">
      {custom ? (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void configure("model", model.trim());
          }}
        >
          <input
            autoFocus
            required
            placeholder="provider/model"
            aria-label="Model identifier"
            value={model}
            onChange={(e) => setModel(e.target.value)}
          />
          <button className="push">Save</button>
          <button
            type="button"
            className="push"
            onClick={() => setCustom(false)}
          >
            Cancel
          </button>
        </form>
      ) : (
        <select
          value={s.model}
          aria-label="AI model"
          onChange={(e) => {
            if (e.target.value === "custom") {
              setCustom(true);
              setModel("");
            } else void configure("model", e.target.value);
          }}
        >
          {Object.entries(models).map(([id, name]) => (
            <option value={id} key={id}>
              {name}
            </option>
          ))}
          {!(s.model in models) && <option value={s.model}>{s.model}</option>}
          <option value="custom">
            {windows ? "Custom model…" : "Custom Model…"}
          </option>
        </select>
      )}
    </Row>
  );
  return (
    <main className={setup ? "setup" : "preferences"}>
      <header data-tauri-drag-region>
        {setup && (
          <>
            <img src={logo} alt="" />
            <h1>Set up Spellcraft</h1>
            <p>
              Select a draft and press your shortcut. Review the rewrite before
              you copy or replace it.
            </p>
          </>
        )}
      </header>
      <div className="form">
        {setup ? (
          <>
            <div className="group">
              {key}
              {access}
              {shortcut}
            </div>
            {windows && (
              <section className="example">
                <h2 className="group-title">Example rewrite</h2>
                <dl>
                  <dt>Draft</dt>
                  <dd>compare these two plans</dd>
                  <dt>Clarify</dt>
                  <dd>
                    Compare the two plans side by side. Highlight differences in
                    cost, features, and limits.
                  </dd>
                </dl>
              </section>
            )}
          </>
        ) : (
          <>
            <section>
              <h2 className="group-title">Rewriting</h2>
              <div className="group">
                {key}
                {s.connected && (
                  <CreditsRow
                    key={keyChanges}
                    on={s.credits}
                    save={(on) => configure("credits", String(on))}
                    fail={fail}
                  />
                )}
                {modelRow}
                <Row
                  icon={MessageCircleQuestionMark}
                  title="Clarifying questions"
                  desc="Offers one-click answers when a prompt leaves something open."
                >
                  <Toggle
                    label="Clarifying questions"
                    checked={s.gaps}
                    toggle={() => configure("gaps", String(!s.gaps))}
                  />
                </Row>
              </div>
            </section>
            <section>
              <h2 className="group-title">
                {windows ? "Shortcuts and startup" : "Shortcuts and Startup"}
              </h2>
              <div className="group">
                {access}
                {shortcut}
                {!windows && (
                  <Row
                    icon={MousePointer2}
                    title="Floating Enhance button"
                    desc={
                      s.floating && !s.access
                        ? "Grant Accessibility access to use this."
                        : "Shows a button next to selected text in supported apps."
                    }
                  >
                    <Toggle
                      label="Floating Enhance button"
                      checked={s.floating}
                      toggle={() => configure("floating", String(!s.floating))}
                    />
                  </Row>
                )}
                <Row
                  icon={Power}
                  title="Launch at login"
                  desc={
                    windows
                      ? "Keeps Spellcraft in the system tray after you sign in."
                      : "Keeps Spellcraft in the menu bar after you sign in."
                  }
                >
                  <Toggle
                    label="Launch at login"
                    checked={s.login}
                    toggle={() => configure("login", String(!s.login))}
                  />
                </Row>
              </div>
            </section>
            <Spellbook settings={s} configure={configure} />
            <Destinations settings={s} configure={configure} />
          </>
        )}
      </div>
      <footer>
        {error ? (
          <span className="note danger" role="alert">
            <CircleAlert size={14} />
            {error}
            <button
              className="icon"
              aria-label="Dismiss error"
              onClick={() => fail("")}
            >
              <X size={14} />
            </button>
          </span>
        ) : (
          <span className="note">
            {setup ? <ShieldCheck size={14} /> : <LockKeyhole size={14} />}
            {setup
              ? "Your prompt goes to OpenRouter. Spellcraft keeps no prompt history."
              : "Settings are saved on this device."}
          </span>
        )}
        {setup ? (
          <button className="push default" onClick={() => configure("finish")}>
            {s.connected
              ? windows
                ? "Finish setup"
                : "Finish Setup"
              : "Continue to Settings"}
          </button>
        ) : (
          <button className="push" onClick={() => invoke("manual")}>
            {windows ? "New prompt…" : "New Prompt…"}
          </button>
        )}
      </footer>
    </main>
  );
}

const modeList = Object.keys(modeNames) as Mode[];
function DestinationMenu({
  profile,
  app,
  choose,
}: {
  profile: Profile;
  app: string;
  choose: (p: Profile) => void;
}) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    box.current?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
    const away = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]);
  const close = () => {
    setOpen(false);
    button.current?.focus();
  };
  const name = profileNames[profile] + (app ? ` · ${app}` : "");
  return (
    <div className="destination" ref={box}>
      <button
        ref={button}
        className="menu-button"
        title="Destination"
        aria-label={`Destination: ${name}`}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
      >
        <span className="name">{profileNames[profile]}</span>
        {app && <span className="app">· {app}</span>}
        <ChevronDown size={12} />
      </button>
      {open && (
        <div
          role="menu"
          aria-label="Destination"
          className="menu"
          onKeyDown={(e) => {
            const items = [
              ...e.currentTarget.querySelectorAll<HTMLElement>(
                "[role=menuitemradio]",
              ),
            ];
            const at = items.indexOf(document.activeElement as HTMLElement);
            if (e.key === "Home" || e.key === "End") {
              e.preventDefault();
              items[e.key === "Home" ? 0 : items.length - 1]?.focus();
            } else if (e.key === "Escape") {
              // Closes the menu only, not the popup.
              e.stopPropagation();
              close();
            } else if (e.key === "Tab") {
              setOpen(false);
            } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              const step = e.key === "ArrowDown" ? 1 : -1;
              items[(at + step + items.length) % items.length]?.focus();
            }
          }}
        >
          {(Object.entries(profileNames) as [Profile, string][]).map(
            ([p, label]) => (
              <button
                key={p}
                role="menuitemradio"
                aria-checked={p === profile}
                onClick={() => {
                  close();
                  if (p !== profile) choose(p);
                }}
              >
                <span className="check">
                  {p === profile && <Check size={13} />}
                </span>
                {label}
              </button>
            ),
          )}
        </div>
      )}
    </div>
  );
}
function Modes({ mode, choose }: { mode: Mode; choose: (m: Mode) => void }) {
  return (
    <div
      className="segmented"
      role="group"
      aria-label="Mode"
      onKeyDown={(e) => {
        // Move focus only. Activating a mode can spend credits.
        if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
        e.preventDefault();
        const buttons = Array.from(e.currentTarget.querySelectorAll("button"));
        const i = buttons.indexOf(e.target as HTMLButtonElement);
        const step = e.key === "ArrowRight" ? 1 : -1;
        buttons[(i + step + buttons.length) % buttons.length]?.focus();
      }}
    >
      {modeList.map((m, i) => (
        <button
          key={m}
          aria-pressed={m === mode}
          title={`${modeNames[m]} (${windows ? "Ctrl+" : "⌘"}${i + 1})`}
          onClick={() => choose(m)}
        >
          {modeNames[m]}
        </button>
      ))}
    </div>
  );
}
// The backend caps clarification labels at 40 characters.
const clip = (label: string) => [...label].slice(0, 40).join("");
function Gaps({
  gaps,
  clarifications,
  clarify,
}: {
  gaps: Gap[];
  clarifications: Clarification[];
  clarify: (label: string, answer: string) => void;
}) {
  const [other, setOther] = useState<string>();
  const [answer, setAnswer] = useState("");
  const applied = (label: string, option: string) =>
    clarifications.some((c) => c.label === clip(label) && c.answer === option);
  return (
    <div className="gaps">
      {gaps.map((g) => (
        <div className="gap" key={g.label} role="group" aria-label={g.label}>
          <span className="gap-label" aria-hidden>
            {g.label}
          </span>
          {g.options.map((o) => (
            <button
              key={o}
              className="chip"
              aria-pressed={applied(g.label, o)}
              onClick={() => clarify(clip(g.label), o)}
            >
              {o}
            </button>
          ))}
          {other === g.label ? (
            <input
              autoFocus
              className="chip-input"
              aria-label={`Other answer for ${g.label}`}
              placeholder="Your answer"
              maxLength={200}
              value={answer}
              onChange={(e) => setAnswer(e.target.value)}
              onBlur={() => !answer.trim() && setOther(undefined)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && answer.trim()) {
                  e.preventDefault();
                  clarify(clip(g.label), answer.trim());
                  setOther(undefined);
                } else if (e.key === "Escape") {
                  // Closes the field only, not the popup.
                  e.stopPropagation();
                  setOther(undefined);
                }
              }}
            />
          ) : (
            <button
              className="chip other"
              aria-label={`Other answer for ${g.label}…`}
              onClick={() => {
                setAnswer("");
                setOther(g.label);
              }}
            >
              Other…
            </button>
          )}
        </div>
      ))}
    </div>
  );
}
const DIFF_KEY = "spellcraft.diff";
function Popup() {
  const [view, set] = useState<View>();
  const [draft, write] = useState("");
  const [copied, copy] = useState(false);
  const [error, fail] = useState("");
  const [tip, setTip] = useState(false);
  const [changes, showChanges] = useState(() => {
    try {
      return localStorage.getItem(DIFF_KEY) === "true";
    } catch {
      return false;
    }
  });
  const output = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const current = useRef<View>(undefined);
  current.current = view;
  useEffect(() => {
    const focusInput = () => input.current?.focus();
    window.addEventListener("focus", focusInput);
    return () => window.removeEventListener("focus", focusInput);
  }, []);
  useEffect(() => {
    const accept = (raw: View) => {
      const v = normalize(raw);
      set((old) =>
        !old || v.id > old.id || (old.id === v.id && v.revision > old.revision)
          ? v
          : old,
      );
    };
    const off = listen<View>("rewrite", (e) => accept(e.payload));
    void off.then(() => invoke<View>("status").then(accept));
    return () => {
      void off.then((f) => f());
    };
  }, []);
  const id = view?.id;
  const action = async (name: string, value = "") => {
    if (name !== "check") fail("");
    try {
      await invoke("act", { action: name, id, value });
      if (name === "copy") {
        copy(true);
        setTimeout(() => copy(false), 1500);
      }
    } catch (e) {
      fail(String(e));
    }
  };
  // Mode and destination apply in any phase; the backend reruns the rewrite
  // unless the user is still typing.
  const chooseMode = (m: Mode) => {
    const v = current.current;
    if (!v || v.mode === m) return;
    void action("mode", m);
    if (v.phase === "input") input.current?.focus();
  };
  const chooseProfile = (p: Profile) => {
    void action("profile", p);
    if (current.current?.phase === "input") input.current?.focus();
  };
  useEffect(() => {
    // A rewrite swapped into the popup (Replace with no target) arrives as an
    // input view that already carries text; start editing from it.
    const v = current.current;
    write(v?.phase === "input" ? v.text : "");
    copy(false);
    fail("");
    if (id === undefined) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") void action("dismiss");
      const n = Number(e.key);
      if (
        (windows ? e.ctrlKey && !e.metaKey : e.metaKey && !e.ctrlKey) &&
        !e.altKey &&
        !e.shiftKey &&
        n >= 1 &&
        n <= 4
      ) {
        e.preventDefault();
        chooseMode(modeList[n - 1]);
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [id]);
  useEffect(() => {
    if (!view?.phase || view.manual || view.lost) return;
    const timer = setInterval(() => action("check"), 800);
    return () => clearInterval(timer);
  }, [id, view?.phase, view?.lost]);
  useEffect(() => {
    if (output.current && view?.phase === "streaming")
      output.current.scrollTop = output.current.scrollHeight;
    if (output.current && view?.phase === "ready") output.current.scrollTop = 0;
  }, [view?.text, view?.phase]);
  // Local lint, shown once typing pauses and hidden as soon as it no longer applies.
  useEffect(() => {
    if (view?.phase !== "input" || !needsTip(draft)) {
      setTip(false);
      return;
    }
    const timer = setTimeout(() => setTip(true), 400);
    return () => clearTimeout(timer);
  }, [draft, view?.phase]);
  const canDiff = view?.phase === "ready" && !!view.original.trim();
  const parts = useMemo(
    () => (canDiff && changes ? diffWords(view.original, view.text) : null),
    [canDiff, changes, view?.original, view?.text],
  );
  if (!view?.phase) return null;
  const { phase, replace, lost, gaps, clarifications } = view;
  const showGaps = phase === "ready" && gaps.length > 0;
  const showPills =
    phase !== "input" && phase !== "error" && clarifications.length > 0;
  const toggleChanges = () => {
    const next = !changes;
    showChanges(next);
    try {
      localStorage.setItem(DIFF_KEY, String(next));
    } catch {
      // The choice then lasts only while the popup is open.
    }
  };
  return (
    <main className="popup">
      <header data-tauri-drag-region>
        <Wordmark />
        <button
          className="icon"
          title="Settings"
          aria-label="Settings"
          onClick={() => action("settings")}
        >
          <Gear size={15} />
        </button>
        <button
          className="icon"
          title="Dismiss (Esc)"
          aria-label="Dismiss"
          onClick={() => action("dismiss")}
        >
          <X size={15} />
        </button>
      </header>
      <div className="controls">
        <DestinationMenu
          profile={view.profile}
          app={view.app}
          choose={chooseProfile}
        />
        <Modes mode={view.mode} choose={chooseMode} />
      </div>
      {phase === "input" ? (
        <textarea
          ref={input}
          autoFocus
          key={id}
          value={draft}
          onChange={(e) => write(e.target.value)}
          aria-label="Prompt"
          placeholder="Type or paste a prompt"
          onKeyDown={(e) => {
            if (
              (windows ? e.ctrlKey : e.metaKey) &&
              e.key === "Enter" &&
              draft.trim()
            )
              void action("send", draft);
          }}
        />
      ) : phase === "error" ? (
        <div className="problem" role="alert">
          <strong>Couldn’t enhance this prompt</strong>
          <p>{view.error}</p>
        </div>
      ) : (
        <div className="output" ref={output}>
          {parts
            ? parts.map((p, i) =>
                p.kind === "add" ? (
                  <ins key={i}>{p.text}</ins>
                ) : p.kind === "del" ? (
                  <del key={i}>{p.text}</del>
                ) : (
                  <Fragment key={i}>{p.text}</Fragment>
                ),
              )
            : view.text}
          {phase === "streaming" && <span className="cursor" />}
        </div>
      )}
      {(showGaps || showPills) && (
        // Answers and open questions share one scrolling panel below the rewrite.
        <section className="extras" aria-label="Clarifying questions">
          {showPills && (
            <ul className="pills" aria-label="Applied answers">
              {clarifications.map((c) => (
                <li key={c.label}>
                  {c.label}: {c.answer}
                </li>
              ))}
            </ul>
          )}
          {showGaps && (
            <Gaps
              key={`${id}.${view.revision}`}
              gaps={gaps}
              clarifications={clarifications}
              clarify={(label, answer) =>
                void action("clarify", JSON.stringify({ label, answer }))
              }
            />
          )}
        </section>
      )}
      {phase === "input" && tip && !error && (
        <p className="lost" role="status">
          {LINT_TIP}
        </p>
      )}
      {(error || (lost && phase === "ready")) && (
        <p role="status" className="lost">
          {error ||
            view.error ||
            "The selection changed. Copy the rewrite, or Replace to keep editing it here."}
        </p>
      )}
      <footer>
        {phase === "input" ? (
          <>
            <span className="note">
              <LockKeyhole size={13} />
              Your prompt goes to OpenRouter
            </span>
            <button
              className="push default"
              disabled={!draft.trim()}
              onClick={() => action("send", draft)}
            >
              Enhance
              <span className="hint" aria-hidden>
                {windows ? "Ctrl+Enter" : "⌘↩"}
              </span>
            </button>
          </>
        ) : phase === "streaming" ? (
          <>
            <span className="note">
              <LoaderCircle size={13} className="spin" />
              Enhancing…
            </span>
            <button className="push" onClick={() => action("dismiss")}>
              Cancel
            </button>
          </>
        ) : (
          <>
            {(!lost || phase === "error") && (
              <button className="retry" onClick={() => action("retry")}>
                <RefreshCw size={13} />
                Retry
              </button>
            )}
            {canDiff && (
              <button
                className="retry"
                aria-pressed={changes}
                onClick={toggleChanges}
              >
                Show changes
              </button>
            )}
            <span className="space" />
            {phase === "error" ? (
              <button
                className="push default"
                onClick={() => action("settings")}
              >
                Open Settings…
              </button>
            ) : (
              <>
                <button
                  className={replace ? "push" : "push default"}
                  onClick={() => action("copy")}
                >
                  {copied ? "Copied" : "Copy"}
                </button>
                {phase === "ready" && (
                  // In place when Spellcraft has a safe target; otherwise the
                  // rewrite replaces the prompt in this popup for further editing.
                  <button
                    className={replace ? "push default" : "push"}
                    title={
                      replace
                        ? "Replace the selected text with this rewrite"
                        : "Replace your prompt here with this rewrite to keep editing"
                    }
                    onClick={() => action(replace ? "replace" : "swap")}
                  >
                    Replace
                  </button>
                )}
              </>
            )}
          </>
        )}
      </footer>
    </main>
  );
}
const popup = new URLSearchParams(location.search).has("popup");
createRoot(document.getElementById("root")!).render(
  popup ? <Popup /> : <Preferences />,
);
