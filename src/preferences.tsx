import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Accessibility,
  CheckCircle2,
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
  Replace,
  ShieldCheck,
  X,
} from "lucide-react";
import logo from "./mark.svg";
import { AboutPage, AboutRow, UpdateRow, useAbout } from "./about";
import { Row, Toggle, Wordmark } from "./components";
import { isProfile, models, profileNames } from "./domain";
import {
  aboutAction,
  configure as save,
  getCredits,
  getSettings,
  newPrompt,
  onAbout,
  onRefresh,
  type AboutAction,
  type Credits,
  type DataPolicy,
  type Project,
  type SettingAction,
  type Settings,
} from "./ipc";
import { windows } from "./platform";

// Resolves to false when the backend refused the change (the error is shown).
type Configure = (action: SettingAction, value?: string) => Promise<boolean>;
function Shortcut({
  value,
  label,
  action,
  configure,
}: {
  value: string;
  label: string;
  action: "shortcut" | "replace_shortcut";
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
      aria-label={label}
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
        void configure(action, shortcut);
      }}
    >
      {recording
        ? "Type shortcut"
        : value.split("+").map((k) => <kbd key={k}>{symbols[k] || k}</kbd>)}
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
      const next = await getCredits();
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
    const off = onRefresh(() => (latest.current ? void load() : hide()));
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
  action: SettingAction;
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
const REVIEW_DAYS = 90;
const dataPolicyDescriptions: Record<DataPolicy, string> = {
  no_collection:
    "Only uses OpenRouter providers that do not collect your prompts.",
  zero_retention: "Only uses OpenRouter providers with zero data retention.",
  any: "Allows any OpenRouter provider for the selected model.",
};
function formatReviewed(
  reviewed: number,
  today: number,
): { label: string; due: boolean } {
  const days = Math.max(0, today - reviewed);
  const label =
    days === 0
      ? "Reviewed today"
      : days === 1
        ? "Reviewed 1 day ago"
        : `Reviewed ${days} days ago`;
  return { label, due: days > REVIEW_DAYS };
}
function ProjectRow({
  project,
  today,
  configure,
}: {
  project: Project;
  today: number;
  configure: Configure;
}) {
  const [name, setName] = useState(project.name);
  const [notes, setNotes] = useState(project.notes);
  const editing = useRef(false);
  useEffect(() => {
    if (!editing.current) {
      setName(project.name);
      setNotes(project.notes);
    }
  }, [project.name, project.notes]);
  const count = length(notes);
  const over = count > NOTE_LIMIT;
  const dirty = name !== project.name || notes !== project.notes;
  const review = formatReviewed(project.reviewed, today);
  const notesId = `project-${project.id}-notes`;
  const saveProject = async () => {
    const trimmed = name.trim();
    const ok = await configure(
      "project.save",
      JSON.stringify({ id: project.id, name: trimmed, notes }),
    );
    if (ok) {
      editing.current = false;
      setName(trimmed);
    }
  };
  return (
    <div className="project">
      <div className="project-top">
        <input
          aria-label={`Name for ${project.name}`}
          value={name}
          onFocus={() => (editing.current = true)}
          onBlur={() => (editing.current = dirty)}
          onChange={(e) => setName(e.target.value)}
        />
        <span className={"project-review" + (review.due ? " due" : "")}>
          {review.label}
          {review.due ? " · Review suggested" : ""}
        </span>
      </div>
      <textarea
        id={notesId}
        rows={2}
        value={notes}
        placeholder="Example: Uses TypeScript, Vite, and Playwright tests."
        aria-label={`Notes for ${project.name}`}
        aria-invalid={over}
        aria-describedby={`${notesId}-count`}
        onFocus={() => (editing.current = true)}
        onBlur={() => (editing.current = dirty)}
        onChange={(e) => setNotes(e.target.value)}
      />
      <div className="project-foot">
        <span
          id={`${notesId}-count`}
          className={"count " + (over ? "danger" : "")}
        >
          {count}/{NOTE_LIMIT}
        </span>
        <div className="project-actions">
          <button
            type="button"
            className="push"
            aria-label={`Save ${project.name}`}
            disabled={!dirty || !name.trim()}
            onClick={() => void saveProject()}
          >
            Save
          </button>
          <button
            type="button"
            className="push"
            aria-label={`Mark ${project.name} reviewed`}
            onClick={() => void configure("project.reviewed", project.id)}
          >
            Mark reviewed
          </button>
          <button
            type="button"
            className="push"
            aria-label={`Remove ${project.name}`}
            onClick={() => void configure("project.remove", project.id)}
          >
            Remove
          </button>
        </div>
      </div>
    </div>
  );
}
function Projects({
  settings: s,
  configure,
}: {
  settings: Settings;
  configure: Configure;
}) {
  const [newName, setNewName] = useState("");
  const add = async () => {
    const trimmed = newName.trim();
    if (!trimmed) return;
    if (await configure("project.add", trimmed)) setNewName("");
  };
  return (
    <>
      <div className="heading subgroup-head">
        <h3 id="projects-title">Projects</h3>
        <p>
          Extra notes for one project. Pick the active project here or in the
          popup.
        </p>
      </div>
      <div className="group" aria-labelledby="projects-title">
        {s.projects.length > 0 && (
          <Row
            title="Active project"
            desc="Sent after Spellbook notes and before destination notes."
          >
            <select
              aria-label="Active project"
              value={s.active_project}
              onChange={(e) => void configure("project.use", e.target.value)}
            >
              <option value="">No project</option>
              {s.projects.map((p) => (
                <option value={p.id} key={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </Row>
        )}
        <div className="row">
          <form
            className="project-add"
            onSubmit={(e) => {
              e.preventDefault();
              void add();
            }}
          >
            <input
              aria-label="New project name"
              placeholder="Project name"
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
            />
            <button type="submit" className="push" disabled={!newName.trim()}>
              Add project
            </button>
          </form>
        </div>
        {s.projects.map((p) => (
          <ProjectRow
            key={p.id}
            project={p}
            today={s.today}
            configure={configure}
          />
        ))}
      </div>
    </>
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
            action={`note.${p}` as const}
          />
        ))}
      </div>
      <Projects settings={s} configure={configure} />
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
export function Preferences() {
  const [s, set] = useState<Settings>();
  const [error, fail] = useState("");
  const [custom, setCustom] = useState(false);
  const [model, setModel] = useState("");
  // Remounts the credits row when the key changes, so it shows the new key's
  // balance (or nothing, if showing credits is off).
  const [keyChanges, keyChanged] = useState(0);
  const about = useAbout();
  const [showAbout, setShowAbout] = useState(false);
  useEffect(() => {
    const unlisten = onAbout(() => setShowAbout(true));
    return () => void unlisten.then((f) => f());
  }, []);
  const act = (action: AboutAction) => {
    fail("");
    aboutAction(action).catch((e) => fail(String(e)));
  };
  useEffect(() => {
    const refresh = () => {
      getSettings()
        .then(set)
        .catch((e) => fail(String(e)));
    };
    refresh();
    const unlisten = onRefresh(refresh);
    window.addEventListener("focus", refresh);
    return () => {
      void unlisten.then((f) => f());
      window.removeEventListener("focus", refresh);
    };
  }, []);
  const configure: Configure = async (action, value = "") => {
    fail("");
    try {
      set(await save(action, value));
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
  if (about && showAbout)
    return (
      <main className="preferences">
        <header data-tauri-drag-region />
        <div className="form">
          <AboutPage about={about} act={act} />
        </div>
        <footer>
          <span className="note danger" role="alert">
            {error}
          </span>
          <button
            autoFocus
            className="push"
            onClick={() => {
              fail("");
              setShowAbout(false);
            }}
          >
            Done
          </button>
        </footer>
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
          ? "Covers all your apps. Some may not share text or accept edits."
          : s.access_some
            ? "On for chosen apps only. To cover every app, remove Spellcraft with −, add it with +, then click Override System Protections."
            : s.access_scoped
              ? "Add Spellcraft with +, then click Override System Protections, not Choose Apps. You do this once, for every app."
              : "Turn Spellcraft on once to use it in all your apps. Missing from the list, or already on? Remove it with −, then add it with +."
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
      <Shortcut
        value={s.shortcut}
        label="Change keyboard shortcut"
        action="shortcut"
        configure={configure}
      />
    </Row>
  );
  const replaceShortcut = (
    <Row
      icon={Replace}
      title={windows ? "Replace instantly" : "Replace Instantly"}
      desc={
        s.replace_registered ? (
          "Swaps the selected text for its rewrite without opening the popup. Press again to cancel."
        ) : (
          <span className="danger">
            This shortcut is in use. Click it to record another.
          </span>
        )
      }
    >
      <Shortcut
        value={s.replace_shortcut}
        label="Change instant replace shortcut"
        action="replace_shortcut"
        configure={configure}
      />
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
                <Row
                  icon={ShieldCheck}
                  title="Provider privacy"
                  desc={
                    dataPolicyDescriptions[s.data_policy] ??
                    dataPolicyDescriptions.no_collection
                  }
                >
                  <select
                    value={s.data_policy}
                    aria-label="Provider privacy"
                    onChange={(e) =>
                      void configure("data_policy", e.target.value)
                    }
                  >
                    <option value="no_collection">No data collection</option>
                    <option value="zero_retention">Zero data retention</option>
                    <option value="any">Any provider</option>
                  </select>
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
                {replaceShortcut}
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
            {about && (
              <section>
                <h2 className="group-title">
                  {windows ? "Updates and about" : "Updates and About"}
                </h2>
                <div className="group">
                  <UpdateRow about={about} act={act} />
                  {!about.store && (
                    <Row
                      icon={RefreshCw}
                      title="Check automatically"
                      desc="Asks GitHub for the latest version once a day. Nothing installs until you choose."
                    >
                      <Toggle
                        label="Check for updates automatically"
                        checked={s.update_checks}
                        toggle={() =>
                          configure("update_checks", String(!s.update_checks))
                        }
                      />
                    </Row>
                  )}
                  <AboutRow about={about} show={() => setShowAbout(true)} />
                </div>
              </section>
            )}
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
          <button className="push" onClick={() => void newPrompt()}>
            {windows ? "New prompt…" : "New Prompt…"}
          </button>
        )}
      </footer>
    </main>
  );
}
