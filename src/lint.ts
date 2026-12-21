// Instant local check of a typed draft. Runs in the popup only; nothing is sent.

export const LINT_TIP =
  "Short or vague prompts work better in Spec mode or with clarifying questions.";

// References that only make sense with context the rewriter cannot see.
const vague = /\b(fix it|do this|the thing|again)\b/i;

/** True when the draft is under 4 words or leans on an unresolved reference. */
export function needsTip(draft: string): boolean {
  const text = draft.trim();
  if (!text) return false;
  return text.split(/\s+/).length < 4 || vague.test(text);
}
