import { Fragment, useEffect, useId, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Folder,
  LoaderCircle,
  LockKeyhole,
  RefreshCw,
  Settings as Gear,
  ShieldCheck,
  X,
} from "lucide-react";
import { Wordmark } from "./components";
import { composeHunks, diffHunks } from "./diff";
import { modeList, modeNames, profileNames } from "./domain";
import { analyzeDraft, type LintHint } from "./lint";
import {
  act,
  getStatus,
  onRewrite,
  type Clarification,
  type Gap,
  type Mode,
  type PopupAction,
  type Profile,
  type ProjectChoice,
  type View,
  type Violation,
} from "./ipc";
import { windows } from "./platform";

const EVIDENCE_LIMIT = 8000;
const EVIDENCE_NEAR = 7200;
// Counts characters as the backend does (code points, not UTF-16 units).
const charCount = (text: string) => [...text].length;
const lineCount = (text: string) =>
  text ? text.split(/\r\n|\r|\n/).length : 0;
const formatLines = (n: number) => `${n} ${n === 1 ? "line" : "lines"}`;

function formatViolation(w: Violation): string {
  switch (w.kind) {
    case "dropped_anchor":
      return `Missing "${w.anchor}"`;
    case "not_shorter":
      return "Not shorter";
    case "polish_over_expanded":
      return "Expanded too much";
    case "disallowed_gaps":
      return "Unexpected questions";
  }
}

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
function ProjectMenu({
  projects,
  project,
  choose,
}: {
  projects: ProjectChoice[];
  project: string;
  choose: (id: string) => void;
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
  const active = projects.find((p) => p.id === project);
  const label = active ? active.name : "No project";
  return (
    <div className="destination project-switcher" ref={box}>
      <button
        ref={button}
        type="button"
        className="menu-button"
        title="Project"
        aria-label={`Project: ${label}`}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
      >
        <Folder size={12} />
        <span className="name">{label}</span>
        <ChevronDown size={12} />
      </button>
      {open && (
        <div
          role="menu"
          aria-label="Project"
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
          <button
            type="button"
            role="menuitemradio"
            aria-checked={!active}
            onClick={() => {
              close();
              if (active) choose("");
            }}
          >
            <span className="check">{!active && <Check size={13} />}</span>
            <span className="menu-label">No project</span>
          </button>
          {projects.map((p) => {
            const selected = p.id === active?.id;
            return (
              <button
                key={p.id}
                type="button"
                role="menuitemradio"
                aria-checked={selected}
                onClick={() => {
                  close();
                  if (!selected) choose(p.id);
                }}
              >
                <span className="check">{selected && <Check size={13} />}</span>
                <span className="menu-label">{p.name}</span>
              </button>
            );
          })}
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
function EvidenceGap({
  label,
  open,
  onOpen,
  onClose,
  onAttach,
}: {
  label: string;
  open: boolean;
  onOpen: () => void;
  onClose: () => void;
  onAttach: (label: string, answer: string) => Promise<boolean>;
}) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const wasOpen = useRef(open);
  const fieldId = useId();
  useEffect(() => {
    if (wasOpen.current && !open) trigger.current?.focus();
    wasOpen.current = open;
  }, [open]);
  const count = charCount(text);
  const over = count > EVIDENCE_LIMIT;
  const near = !over && count >= EVIDENCE_NEAR;
  const key = clip(label);
  const close = () => {
    onClose();
  };
  const submit = async () => {
    if (!text.trim() || busy) return;
    setBusy(true);
    const ok = await onAttach(key, text);
    setBusy(false);
    if (ok) {
      setText("");
      onClose();
    }
  };
  return (
    <div className="gap evidence-gap" role="group" aria-label={label}>
      <span className="gap-label" aria-hidden>
        {label}
      </span>
      {!open && (
        <button
          ref={trigger}
          type="button"
          className="chip"
          aria-expanded={false}
          aria-label={`Paste ${label}`}
          onClick={onOpen}
        >
          Paste…
        </button>
      )}
      {open && (
        <div className="evidence-editor">
          <textarea
            id={fieldId}
            autoFocus
            className="evidence-textarea"
            aria-label={`Evidence for ${label}`}
            aria-invalid={over}
            aria-describedby={`${fieldId}-note ${fieldId}-count`}
            placeholder="Paste output, logs, or code"
            rows={4}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              const mod = windows
                ? e.ctrlKey && !e.metaKey
                : e.metaKey && !e.ctrlKey;
              if (e.key === "Escape") {
                // Closes the field only, not the popup.
                e.stopPropagation();
                close();
              } else if (mod && !e.altKey && !e.shiftKey && e.key === "Enter") {
                // Keeps the window-level staged-apply shortcut from firing.
                e.preventDefault();
                e.stopPropagation();
                void submit();
              }
            }}
          />
          <div className="evidence-foot">
            <div className="evidence-meta">
              <span id={`${fieldId}-note`}>
                Attached word for word. Credentials are masked.
              </span>
              <span
                id={`${fieldId}-count`}
                className={
                  "evidence-count" + (over ? " danger" : near ? " near" : "")
                }
              >
                {count}/{EVIDENCE_LIMIT}
              </span>
            </div>
            <div className="evidence-actions">
              <button type="button" className="push" onClick={close}>
                Cancel
              </button>
              <button
                type="button"
                className="push default"
                disabled={!text.trim() || busy}
                onClick={() => void submit()}
              >
                Attach
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
function Gaps({
  gaps,
  clarifications,
  staged,
  clarify,
  attachEvidence,
  onStage,
  onEditorChange,
}: {
  gaps: Gap[];
  clarifications: Clarification[];
  staged: Record<string, string>;
  clarify: (label: string, answer: string) => void;
  attachEvidence: (label: string, answer: string) => Promise<boolean>;
  onStage: (label: string, answer: string) => void;
  onEditorChange: (open: boolean) => void;
}) {
  const [other, setOther] = useState<string>();
  const [answer, setAnswer] = useState("");
  const [openEvidence, setOpenEvidence] = useState<string>();
  useEffect(() => {
    onEditorChange(openEvidence !== undefined);
  }, [openEvidence, onEditorChange]);
  const batch = gaps.length > 1;
  const applied = (label: string, option: string) =>
    clarifications.some(
      (c) => !c.evidence && c.label === clip(label) && c.answer === option,
    );
  const pick = (label: string, value: string) => {
    const key = clip(label);
    if (batch) onStage(key, value);
    else clarify(key, value);
  };
  return (
    <div className="gaps">
      {gaps.map((g) => {
        if (g.evidence) {
          return (
            <EvidenceGap
              key={g.label}
              label={g.label}
              open={openEvidence === g.label}
              onOpen={() => setOpenEvidence(g.label)}
              onClose={() =>
                setOpenEvidence((cur) => (cur === g.label ? undefined : cur))
              }
              onAttach={attachEvidence}
            />
          );
        }
        const key = clip(g.label);
        const stagedVal =
          batch && Object.hasOwn(staged, key) ? staged[key] : undefined;
        const hasCustomStaged =
          stagedVal !== undefined && !g.options.includes(stagedVal);
        return (
          <div className="gap" key={g.label} role="group" aria-label={g.label}>
            <span className="gap-label" aria-hidden>
              {g.label}
            </span>
            {g.options.map((o) => {
              const isStaged = stagedVal === o;
              const isApplied = applied(g.label, o);
              return (
                <button
                  key={o}
                  className="chip"
                  aria-pressed={isStaged || isApplied}
                  data-staged={isStaged ? "true" : undefined}
                  onClick={() => pick(g.label, o)}
                >
                  {o}
                </button>
              );
            })}
            {hasCustomStaged && (
              <button
                className="chip"
                aria-pressed={true}
                data-staged="true"
                onClick={() => onStage(key, stagedVal)}
              >
                {stagedVal}
              </button>
            )}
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
                    pick(g.label, answer.trim());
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
        );
      })}
    </div>
  );
}
function Attachments({
  items,
  expanded,
  onToggle,
  onRemove,
}: {
  items: Clarification[];
  expanded: ReadonlySet<string>;
  onToggle: (label: string) => void;
  onRemove: (label: string) => void;
}) {
  return (
    <div className="attachments" aria-label="Attached evidence">
      <div className="attachments-caption">
        Included when you copy or replace
      </div>
      {items.map((item, i) => {
        const isOpen = expanded.has(item.label);
        const lines = lineCount(item.answer);
        const bodyId = `attachment-body-${i}`;
        return (
          <div className="attachment" key={`${i}-${item.label}`}>
            <div className="attachment-head">
              <button
                type="button"
                className="attachment-toggle"
                aria-expanded={isOpen}
                aria-controls={bodyId}
                onClick={() => onToggle(item.label)}
              >
                {isOpen ? (
                  <ChevronDown size={12} />
                ) : (
                  <ChevronRight size={12} />
                )}
                <span className="attachment-label">{item.label}</span>
                <span className="attachment-meta">{formatLines(lines)}</span>
              </button>
              <button
                type="button"
                className="attachment-remove"
                aria-label={`Remove ${item.label}`}
                onClick={() => onRemove(item.label)}
              >
                Remove
              </button>
            </div>
            {isOpen && (
              <pre id={bodyId} className="attachment-pre">
                {item.answer}
              </pre>
            )}
          </div>
        );
      })}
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
  const [hint, setHint] = useState<LintHint | null>(null);
  const [rejected, setRejected] = useState<Set<number>>(() => new Set());
  const [staged, setStaged] = useState<Record<string, string>>({});
  const [expandedEvidence, setExpandedEvidence] = useState<Set<string>>(
    () => new Set(),
  );
  const [evidenceOpen, setEvidenceOpen] = useState(false);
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
  const stagedRef = useRef(staged);
  stagedRef.current = staged;
  useEffect(() => {
    const focusInput = () => input.current?.focus();
    window.addEventListener("focus", focusInput);
    return () => window.removeEventListener("focus", focusInput);
  }, []);
  const id = view?.id;
  const action = async (name: PopupAction, value = ""): Promise<boolean> => {
    if (name !== "check") fail("");
    try {
      await act(id, name, value);
      if (name === "copy") {
        copy(true);
        setTimeout(() => copy(false), 1500);
      }
      return true;
    } catch (e) {
      fail(String(e));
      return false;
    }
  };
  // Mode, destination, and project apply in any phase; the backend reruns the
  // rewrite unless the user is still typing.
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
  const chooseProject = (projectId: string) => {
    void action("project", projectId);
    if (current.current?.phase === "input") input.current?.focus();
  };
  const attachEvidence = async (
    label: string,
    answer: string,
  ): Promise<boolean> => {
    const stagedItems = Object.entries(stagedRef.current).map(([l, a]) => ({
      label: l,
      answer: a,
    }));
    if (stagedItems.length > 0) {
      const ok = await action(
        "clarify_batch",
        JSON.stringify([...stagedItems, { label, answer, evidence: true }]),
      );
      if (ok) setStaged({});
      return ok;
    }
    return action("clarify", JSON.stringify({ label, answer, evidence: true }));
  };
  const submitStaged = () => {
    const items = Object.entries(stagedRef.current).map(([label, answer]) => ({
      label,
      answer,
    }));
    if (items.length === 0) return;
    void action("clarify_batch", JSON.stringify(items));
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
      const mod = windows ? e.ctrlKey && !e.metaKey : e.metaKey && !e.ctrlKey;
      if (
        mod &&
        !e.altKey &&
        !e.shiftKey &&
        e.key === "Enter" &&
        current.current?.phase === "ready" &&
        Object.keys(stagedRef.current).length > 0
      ) {
        e.preventDefault();
        submitStaged();
        return;
      }
      const n = Number(e.key);
      if (mod && !e.altKey && !e.shiftKey && n >= 1 && n <= 4) {
        e.preventDefault();
        chooseMode(modeList[n - 1]);
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [id]);
  useEffect(() => {
    setRejected(new Set());
    setStaged({});
    setExpandedEvidence(new Set());
    setEvidenceOpen(false);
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
  // Local pre-flight analysis: secret warnings appear immediately; mode/clarity
  // hints appear once typing pauses and hide as soon as they no longer apply.
  const liveHint = useMemo(
    () =>
      view?.phase === "input"
        ? analyzeDraft(draft, view.profile, view.mode)
        : null,
    [draft, view?.phase, view?.profile, view?.mode],
  );
  useEffect(() => {
    if (!liveHint) {
      setHint(null);
      return;
    }
    if (liveHint.kind === "secret") {
      setHint(liveHint);
      return;
    }
    const timer = setTimeout(() => setHint(liveHint), 400);
    return () => clearTimeout(timer);
  }, [liveHint]);
  const isUnchanged = view?.phase === "ready" && view.change === "unchanged";
  const hasAttached = view?.clarifications.some((c) => c.evidence) ?? false;
  const isUnchangedNoEvidence = isUnchanged && !hasAttached;
  const isLight = view?.phase === "ready" && view.change === "light";
  const canDiff =
    view?.phase === "ready" && !isUnchanged && !!view.original.trim();
  const hunks = useMemo(
    () =>
      canDiff && (changes || rejected.size > 0)
        ? diffHunks(view.original, view.text)
        : null,
    [canDiff, changes, rejected.size, view?.original, view?.text],
  );
  const composed = useMemo(
    () => (hunks && rejected.size > 0 ? composeHunks(hunks, rejected) : ""),
    [hunks, rejected],
  );
  if (!view?.phase) return null;
  // The rewrite goes straight into the app. The popup takes over if it cannot.
  if (view.direct)
    return (
      <main className="indicator" role="status">
        <LoaderCircle size={15} className="spin" />
        Rewriting…
      </main>
    );
  const {
    phase,
    replace,
    lost,
    gaps,
    clarifications,
    warnings,
    assumptions,
    rejected: rejectedAssumptions,
    projects,
    project,
  } = view;
  const attached = clarifications.filter((c) => c.evidence);
  const appliedAnswers = clarifications.filter((c) => !c.evidence);
  const showGaps = phase === "ready" && gaps.length > 0;
  const showPills =
    phase !== "input" && phase !== "error" && appliedAnswers.length > 0;
  const showAttachments =
    phase !== "input" && phase !== "error" && attached.length > 0;
  const showAssumptions = phase === "ready" && assumptions.length > 0;
  const showRejected = phase === "ready" && rejectedAssumptions.length > 0;
  const showExtras = showGaps || showPills || showAssumptions || showRejected;
  const stagedCount = Object.keys(staged).length;
  const hasWarnings = phase === "ready" && warnings.length > 0;
  const hasSecrets = phase === "ready" && view.masked_secrets > 0;
  const hasReverted = phase === "ready" && rejected.size > 0 && hunks !== null;
  const showMeta =
    hasWarnings || hasSecrets || hasReverted || isUnchanged || isLight;
  const toggleEvidence = (label: string) => {
    setExpandedEvidence((prev) => {
      const next = new Set(prev);
      if (next.has(label)) next.delete(label);
      else next.add(label);
      return next;
    });
  };
  const toggleHunk = (hunkId: number) => {
    setRejected((prev) => {
      const next = new Set(prev);
      if (next.has(hunkId)) next.delete(hunkId);
      else next.add(hunkId);
      return next;
    });
  };
  const stageAnswer = (label: string, answer: string) => {
    setStaged((prev) => {
      const next = { ...prev };
      if (next[label] === answer) delete next[label];
      else next[label] = answer;
      return next;
    });
  };
  const toggleChanges = () => {
    const next = !changes;
    showChanges(next);
    try {
      localStorage.setItem(DIFF_KEY, String(next));
    } catch {
      // The choice then lasts only while the popup is open.
    }
  };
  const streamStatus =
    phase === "streaming" && !view.text
      ? view.stream_phase === "thinking"
        ? "Thinking…"
        : view.stream_phase === "gaps"
          ? "Finding questions…"
          : null
      : null;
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
        {projects.length > 0 && (
          <ProjectMenu
            projects={projects}
            project={project}
            choose={chooseProject}
          />
        )}
      </div>
      {showMeta && (
        <div className="meta-bar">
          {isUnchanged && (
            <span className="badge change unchanged" role="status">
              <CheckCircle2 size={11} />
              {hasAttached
                ? "Looks good. Evidence attached."
                : "Looks good. No changes needed."}
            </span>
          )}
          {isLight && <span className="badge change">Light edit</span>}
          {hasWarnings && (
            <div className="warnings" role="status">
              {warnings.map((w, i) => (
                <span className="badge warning" key={i}>
                  <AlertTriangle size={11} />
                  {formatViolation(w)}
                </span>
              ))}
              <button
                type="button"
                className="meta-action"
                onClick={() => void action("repair", "")}
              >
                Fix
              </button>
            </div>
          )}
          {hasSecrets && (
            <span className="badge secret">
              <ShieldCheck size={11} />
              {view.masked_secrets} secret
              {view.masked_secrets === 1 ? "" : "s"} masked · Copy restores
              placeholders
            </span>
          )}
          {hasReverted && (
            <div className="reverted-bar">
              <span className="reverted-count">{rejected.size} reverted</span>
              <button
                type="button"
                className="meta-action"
                onClick={() => setRejected(new Set())}
              >
                Reset
              </button>
            </div>
          )}
        </div>
      )}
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
          {changes && hunks ? (
            hunks.map((h) => {
              if (h.kind === "same") {
                return <Fragment key={h.id}>{h.after}</Fragment>;
              }
              const isReverted = rejected.has(h.id);
              return (
                <button
                  key={h.id}
                  type="button"
                  className="hunk"
                  aria-pressed={!isReverted}
                  data-reverted={isReverted ? "true" : undefined}
                  title={
                    isReverted
                      ? "Click to restore change"
                      : "Click to revert change"
                  }
                  onClick={() => toggleHunk(h.id)}
                >
                  {h.before && <del>{h.before}</del>}
                  {h.after && <ins>{h.after}</ins>}
                </button>
              );
            })
          ) : composed ? (
            composed
          ) : streamStatus ? (
            <span className="stream-status">{streamStatus}</span>
          ) : (
            view.text
          )}
          {phase === "streaming" && !streamStatus && (
            <span className="cursor" />
          )}
          {showAttachments && (
            <Attachments
              items={attached}
              expanded={expandedEvidence}
              onToggle={toggleEvidence}
              onRemove={(label) => void action("unclarify", label)}
            />
          )}
        </div>
      )}
      {showExtras && (
        // Answers, open questions, and assumptions share one scrolling panel below the rewrite.
        <section
          className={"extras" + (evidenceOpen && showGaps ? " has-editor" : "")}
          aria-label="Clarifying questions"
        >
          {showPills && (
            <ul className="pills" aria-label="Applied answers">
              {appliedAnswers.map((c) => (
                <li key={c.label}>
                  <span className="pill-text">
                    {c.label}: {c.answer}
                  </span>
                  <button
                    type="button"
                    className="pill-remove"
                    aria-label={`Remove ${c.label}`}
                    onClick={() => void action("unclarify", c.label)}
                  >
                    ×
                  </button>
                </li>
              ))}
            </ul>
          )}
          {showGaps && (
            <Gaps
              key={id}
              gaps={gaps}
              clarifications={clarifications}
              staged={staged}
              clarify={(label, answer) =>
                void action("clarify", JSON.stringify({ label, answer }))
              }
              attachEvidence={attachEvidence}
              onStage={stageAnswer}
              onEditorChange={setEvidenceOpen}
            />
          )}
          {(showAssumptions || showRejected) && (
            <ul className="assumptions" aria-label="Assumptions">
              {showAssumptions &&
                assumptions.map((a, i) => (
                  <li className="assumption" key={`a-${i}-${a}`}>
                    <span className="assumption-text" title={`Assumed: ${a}`}>
                      Assumed: {a}
                    </span>
                    <button
                      type="button"
                      className="pill-remove assumption-remove"
                      aria-label={`Remove assumption: ${a}`}
                      onClick={() => void action("reject", a)}
                    >
                      ×
                    </button>
                  </li>
                ))}
              {showRejected &&
                rejectedAssumptions.map((r, i) => (
                  <li className="assumption is-rejected" key={`r-${i}-${r}`}>
                    <span className="assumption-text" title={r}>
                      {r}
                    </span>
                    <button
                      type="button"
                      className="meta-action assumption-restore"
                      aria-label={`Restore assumption: ${r}`}
                      onClick={() => void action("unreject", r)}
                    >
                      Restore
                    </button>
                  </li>
                ))}
            </ul>
          )}
        </section>
      )}
      {phase === "input" && hint && !error && (
        <div
          className={
            hint.kind === "secret" ? "lost lint-bar secret" : "lost lint-bar"
          }
          role="status"
        >
          <span className="lint-message">{hint.message}</span>
          {hint.action?.mode && (
            <button
              type="button"
              className="lint-action"
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => chooseMode(hint.action!.mode!)}
            >
              {hint.action.label}
            </button>
          )}
        </div>
      )}
      {(error || (lost && phase === "ready")) && (
        <p
          role={error ? "alert" : "status"}
          className={error ? "lost action-error" : "lost"}
        >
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
              {view.text && view.stream_phase === "gaps"
                ? "Finding questions…"
                : "Enhancing…"}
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
                {isUnchanged ? "Rewrite anyway" : "Retry"}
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
                {phase === "ready" && stagedCount > 0 && (
                  <button
                    className="push default"
                    title={`Apply ${stagedCount} staged answer${stagedCount === 1 ? "" : "s"} (${windows ? "Ctrl+Enter" : "⌘↩"})`}
                    onClick={submitStaged}
                  >
                    Apply {stagedCount}
                  </button>
                )}
                <button
                  className={
                    stagedCount > 0
                      ? "push"
                      : isUnchangedNoEvidence || !replace
                        ? "push default"
                        : "push"
                  }
                  onClick={() => action("copy", composed)}
                >
                  {copied ? "Copied" : "Copy"}
                </button>
                {phase === "ready" && (
                  // In place when Spellcraft has a safe target; otherwise the
                  // rewrite replaces the prompt in this popup for further editing.
                  <button
                    className={
                      stagedCount > 0 || isUnchangedNoEvidence
                        ? "push"
                        : replace
                          ? "push default"
                          : "push"
                    }
                    title={
                      replace
                        ? "Replace the selected text with this rewrite"
                        : "Replace your prompt here with this rewrite to keep editing"
                    }
                    onClick={() =>
                      action(replace ? "replace" : "swap", composed)
                    }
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
