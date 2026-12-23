// Instant local check of a typed draft. Runs in the popup only; nothing is sent.

import type { Mode } from "./bindings/Mode";
import type { Profile } from "./bindings/Profile";

export const LINT_TIP =
  "Short or vague prompts work better in Spec mode or with clarifying questions.";

export interface LintHint {
  kind: "secret" | "mode" | "clarity";
  message: string;
  action?: { label: string; mode?: Mode };
}

// References that only make sense with context the rewriter cannot see.
const vague = /\b(fix it|do this|the thing|again)\b/i;

/** True when the draft is under 4 words or leans on an unresolved reference. */
export function needsTip(draft: string): boolean {
  const text = draft.trim();
  if (!text) return false;
  return text.split(/\s+/).length < 4 || vague.test(text);
}

interface SecretPattern {
  kind: string;
  regex: RegExp;
  validate?: (match: RegExpExecArray) => boolean;
}

const PLAIN_WORD = /^[A-Z]?[a-z]+$/;

const SECRET_PATTERNS: readonly SecretPattern[] = [
  {
    kind: "pem_private_key",
    regex: /-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----/g,
  },
  {
    kind: "api_key",
    regex:
      /(?<![A-Za-z0-9_-])sk-(?:or-v1-[A-Za-z0-9_-]{16,}|[A-Za-z0-9_-]{20,})(?![A-Za-z0-9_-])/g,
  },
  {
    kind: "github_token",
    regex:
      /(?<![A-Za-z0-9_])(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})(?![A-Za-z0-9_])/g,
  },
  {
    kind: "aws_access_key",
    regex: /(?<![A-Za-z0-9])(?:AKIA|ASIA)[0-9A-Z]{16}(?![A-Za-z0-9])/g,
  },
  {
    kind: "jwt",
    regex:
      /(?<![A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?![A-Za-z0-9_-])/g,
  },
  {
    kind: "url_credentials",
    regex: /[a-zA-Z][a-zA-Z0-9+.-]*:\/\/[^:\s/@]+:[^@\s/]+@[^\s/]+/g,
  },
  {
    kind: "bearer_token",
    regex: /\bBearer[ \t]+([A-Za-z0-9._~+/=-]{16,})(?![A-Za-z0-9._~+/=-])/g,
    validate: (m) => !PLAIN_WORD.test(m[1]),
  },
];

/**
 * Fast deterministic detection for canonical secret formats (API keys, GitHub
 * tokens, AWS keys, JWTs, Bearer tokens, PEM private keys, URL credentials).
 */
export function detectSecrets(
  text: string,
): { kind: string; count: number } | null {
  if (!text) return null;

  const spans: Array<{ start: number; end: number; kind: string }> = [];

  for (const { kind, regex, validate } of SECRET_PATTERNS) {
    regex.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = regex.exec(text)) !== null) {
      if (validate && !validate(match)) continue;
      const start = match.index;
      const end = start + match[0].length;
      const overlaps = spans.some((s) => start < s.end && end > s.start);
      if (!overlaps) {
        spans.push({ start, end, kind });
      }
    }
  }

  if (spans.length === 0) return null;
  return { kind: spans[0].kind, count: spans.length };
}

const STACK_TRACE_PATTERNS = [
  /^\s*at\s+\S+.*:\d+/m,
  /^\s*at\s+[\w$.<>]+\s*\(/m,
  /Traceback \(most recent call last\):/i,
  /^\s*File "[^"]+", line \d+/m,
  /thread '[^']+' panicked at/i,
  /^\s*(?:[A-Z]\w*(?:Error|Exception)|error\[E\d+\]|panic|FATAL):/m,
];

const STACK_LINE =
  /^\s*(?:at\s+\S+|File "[^"]+", line \d+|Traceback \(most recent call last\):|thread '[^']+' panicked at|[A-Z]\w*(?:Error|Exception):|error\[E\d+\]:|Caused by:)/i;

const CODE_LINE =
  /^\s*(?:```|(?:import|export|const|let|var|function|async\s+function|class|interface|type|def|fn|pub|struct|enum|impl|use|mod|package|func|return|if|else|for|while|switch|try|catch|finally|throw|raise|SELECT|INSERT|UPDATE|DELETE|CREATE|FROM|WHERE)\b)|(?:[{};]|=>|\):)\s*$|(?:\b(?:=>|::|!==|===|&&|\|\||->)\b|<\/[A-Za-z])/;

const TASK_VERB =
  /\b(?:fix|explain|refactor|rewrite|add|remove|delete|update|change|convert|optimize|optimise|debug|review|test|write|implement|create|make|find|check|why|how|what|help|simplify|improve|migrate|rename|extract|replace|prevent|handle|resolve|diagnose|summarize|summarise|document|port|clean)\b/i;

const LEADING_TASK_VERB =
  /^\s*(?:(?:please|can you|could you|help me)\s+)*(?:fix|explain|refactor|rewrite|add|remove|delete|update|change|convert|optimize|optimise|debug|review|test|write|implement|create|make|find|check|why|how|what|help|simplify|improve|migrate|rename|extract|replace|prevent|handle|resolve|diagnose|summarize|summarise|document|port|clean)\b/i;

const IMAGE_FILLER =
  /\b(?:please|(?:can|could|would)\s+you(?:\s+(?:draw|generate|make|create|render|paint|illustrate))?|i\s+(?:want|would like)\s+you\s+to)\b/i;

function looksLikeCodeOrStackTrace(text: string): boolean {
  if (STACK_TRACE_PATTERNS.some((p) => p.test(text))) return true;
  const lines = text.split(/\r?\n/).filter((l) => l.trim().length > 0);
  if (lines.length < 2) return false;
  if (text.includes("```")) return true;
  let codeLines = 0;
  for (const line of lines) {
    if (CODE_LINE.test(line)) codeLines++;
  }
  return codeLines >= 2;
}

function hasCodingTaskVerb(text: string): boolean {
  if (LEADING_TASK_VERB.test(text)) return true;
  const lines = text.split(/\r?\n/);
  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    if (STACK_LINE.test(trimmed) || CODE_LINE.test(trimmed)) continue;
    if (TASK_VERB.test(trimmed)) return true;
  }
  return false;
}

/**
 * Returns the highest-priority local hint for a draft given the active
 * `profile` and `mode`, or `null` when no hint applies.
 */
export function analyzeDraft(
  draft: string,
  profile: Profile,
  mode: Mode,
): LintHint | null {
  const text = draft.trim();
  if (!text) return null;

  if (detectSecrets(text)) {
    return {
      kind: "secret",
      message: "Secret detected — will be masked automatically before sending.",
    };
  }

  if (profile === "general" || profile === "chat") {
    if (mode !== "spec" && needsTip(text)) {
      return {
        kind: "mode",
        message: "Vague prompt — try Spec mode to draw out details.",
        action: { label: "Use Spec", mode: "spec" },
      };
    }
    return null;
  }

  if (profile === "coding") {
    if (looksLikeCodeOrStackTrace(text) && !hasCodingTaskVerb(text)) {
      return {
        kind: "clarity",
        message: "Add what you want changed, fixed, or explained.",
      };
    }
    return null;
  }

  if (profile === "human") {
    const wordCount = text.split(/\s+/).length;
    if (mode !== "shorten" && wordCount > 150) {
      return {
        kind: "mode",
        message: "Long draft — Shorten can tighten it.",
        action: { label: "Shorten", mode: "shorten" },
      };
    }
    return null;
  }

  if (profile === "image") {
    if (mode === "polish" && IMAGE_FILLER.test(text)) {
      return {
        kind: "mode",
        message:
          "Spec mode writes one detailed visual description, without labeled sections (aspect ratio only if given).",
        action: { label: "Use Spec", mode: "spec" },
      };
    }
    return null;
  }

  return null;
}
