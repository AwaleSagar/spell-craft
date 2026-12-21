import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  LoaderCircle,
  LockKeyhole,
  RefreshCw,
  Settings as Gear,
  X,
} from "lucide-react";
import { Wordmark } from "./components";
import { diffWords } from "./diff";
import { modeList, modeNames, profileNames } from "./domain";
import { LINT_TIP, needsTip } from "./lint";
import {
  act,
  getStatus,
  onRewrite,
  type Clarification,
  type Gap,
  type Mode,
  type PopupAction,
  type Profile,
  type View,
} from "./ipc";
import { windows } from "./platform";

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
// The popup's view of the session: the latest view the backend published,
// ignoring anything older than what is already shown.
function usePopupSession() {
  const [view, set] = useState<View>();
  useEffect(() => {
    const accept = (v: View) =>
      set((old) =>
        !old || v.id > old.id || (old.id === v.id && v.revision > old.revision)
          ? v
          : old,
      );
    const off = onRewrite(accept);
    void off.then(() => getStatus().then(accept));
    return () => {
      void off.then((f) => f());
    };
  }, []);
  return view;
}

export function Popup() {
  const view = usePopupSession();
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
  const id = view?.id;
  const action = async (name: PopupAction, value = "") => {
    if (name !== "check") fail("");
    try {
      await act(id, name, value);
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
