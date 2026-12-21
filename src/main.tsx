import { useState, useEffect, useRef, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  CheckCircle2,
  CircleAlert,
  LoaderCircle,
  LockKeyhole,
  RefreshCw,
  Settings as Gear,
  ShieldCheck,
  X,
} from "lucide-react";
import logo from "./mark.svg";
import "./style.css";

type Settings = {
  model: string;
  shortcut: string;
  floating: boolean;
  login: boolean;
  connected: boolean;
  access: boolean;
  onboarded: boolean;
  registered: boolean;
};
type Configure = (action: string, value?: string) => Promise<void>;
type View = {
  id: number;
  revision: number;
  phase: "" | "input" | "streaming" | "ready" | "error";
  text: string;
  error: string;
  manual: boolean;
  replace: boolean;
  lost: boolean;
};
const models: Record<string, string> = {
  "deepseek/deepseek-v4.1-flash-1214": "DeepSeek V4.1 Flash",
  "mistralai/mistral-5-flash": "Mistral 5 Flash",
  "xiaomi/mimo-v2.6-flash": "MiMo V2.6 Flash",
  "mistralai/mistral-5-nano": "Mistral 5 Nano",
  "z-ai/glm-5.3-flash": "GLM-5.3 Flash",
};
function Row({
  title,
  desc,
  children,
}: {
  title: string;
  desc: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="row">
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
  return (
    <button
      role="switch"
      aria-checked={checked}
      aria-label={label}
      onClick={toggle}
    >
      <i />
    </button>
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
  const symbols: Record<string, string> = {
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
function Preferences() {
  const [s, set] = useState<Settings>();
  const [error, fail] = useState("");
  const [custom, setCustom] = useState(false);
  const [model, setModel] = useState("");
  useEffect(() => {
    const refresh = () => {
      invoke<Settings>("settings")
        .then(set)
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
      set(next);
      setCustom(false);
    } catch (e) {
      fail(String(e));
    }
  };
  const setup = s && !s.onboarded;
  useEffect(() => {
    if (setup === undefined) return;
    try {
      void getCurrentWindow()
        .setTitle(setup ? "" : "Spellcraft Settings")
        .catch(() => {});
    } catch {
      // Outside Tauri there is no native window to title.
    }
  }, [setup]);
  if (!s)
    return <main className="waiting">{error || "Opening Spellcraft…"}</main>;
  const key = (
    <Row
      title="OpenRouter API key"
      desc={
        s.connected ? (
          "Saved in your Keychain."
        ) : (
          <>
            Spellcraft uses your own key.{" "}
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
        {s.connected ? "Change Key…" : "Add API Key…"}
      </button>
    </Row>
  );
  const access = (
    <Row
      title="Accessibility access"
      desc={
        s.access
          ? "Spellcraft can read and replace selected text."
          : "Required to read and replace selected text in other apps."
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
      title="Keyboard shortcut"
      desc={
        s.registered ? (
          "Select a prompt in any app, then press this shortcut."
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
    <Row title="Model" desc="Used for every rewrite.">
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
          <option value="custom">Custom Model…</option>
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
              Select a rough prompt in any app, press your shortcut, and get a
              clearer one in its place.
            </p>
          </>
        )}
      </header>
      <div className="form">
        {setup ? (
          <div className="group">
            {key}
            {access}
            {shortcut}
          </div>
        ) : (
          <>
            <div className="group">
              {key}
              {modelRow}
            </div>
            <div className="group">
              {access}
              {shortcut}
              <Row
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
            </div>
            <div className="group">
              <Row
                title="Launch at login"
                desc="Keeps Spellcraft in the menu bar after you sign in."
              >
                <Toggle
                  label="Launch at login"
                  checked={s.login}
                  toggle={() => configure("login", String(!s.login))}
                />
              </Row>
            </div>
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
              ? "Only the text you choose is sent to OpenRouter."
              : "Settings are saved on this Mac."}
          </span>
        )}
        {setup ? (
          <button className="push default" onClick={() => configure("finish")}>
            {s.connected ? "Finish Setup" : "Continue to Settings"}
          </button>
        ) : (
          <button className="push" onClick={() => invoke("manual")}>
            New Prompt…
          </button>
        )}
      </footer>
    </main>
  );
}

function Popup() {
  const [view, set] = useState<View>();
  const [draft, write] = useState("");
  const [copied, copy] = useState(false);
  const [error, fail] = useState("");
  const output = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const focusInput = () => input.current?.focus();
    window.addEventListener("focus", focusInput);
    return () => window.removeEventListener("focus", focusInput);
  }, []);
  useEffect(() => {
    const accept = (v: View) =>
      set((old) =>
        !old || v.id > old.id || (old.id === v.id && v.revision > old.revision)
          ? v
          : old,
      );
    const off = listen<View>("rewrite", (e) => accept(e.payload));
    void off.then(() => invoke<View>("status").then(accept));
    return () => {
      void off.then((f) => f());
    };
  }, []);
  const id = view?.id;
  const action = async (name: string, value = "") => {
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
  useEffect(() => {
    write("");
    copy(false);
    fail("");
    if (id === undefined) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") void action("dismiss");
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
  if (!view?.phase) return null;
  const { phase, replace, lost } = view;
  return (
    <main className="popup">
      <header data-tauri-drag-region>
        <span>Spellcraft</span>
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
            if (e.metaKey && e.key === "Enter" && draft.trim())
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
          {view.text}
          {phase === "streaming" && <span className="cursor" />}
        </div>
      )}
      {(error || (lost && phase === "ready")) && (
        <p role="status" className="lost">
          {error || "The selection changed. Copy the rewrite to use it."}
        </p>
      )}
      <footer>
        {phase === "input" ? (
          <>
            <span className="note">
              <LockKeyhole size={13} />
              Only this text is sent
            </span>
            <button
              className="push default"
              disabled={!draft.trim()}
              onClick={() => action("send", draft)}
            >
              Enhance
              <span className="hint" aria-hidden>
                ⌘↩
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
                {replace && (
                  <button
                    className="push default"
                    onClick={() => action("replace")}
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
