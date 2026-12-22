// Word-level diff between the captured prompt and its rewrite, computed
// locally (no network) for the "Show changes" view.

export type Part = { kind: "same" | "add" | "del"; text: string };

/** Longest input, in words per side, that is diffed. Longer texts are shown plain. */
export const DIFF_LIMIT = 1500;

// Each token is a word followed by the whitespace after it, so the rewrite's
// line breaks survive rendering. Words are compared without that whitespace.
const tokenize = (text: string) => text.trim().match(/\S+\s*/g) ?? [];
const word = (token: string) => token.trimEnd();

/**
 * Returns the parts that turn `before` into `after`, with neighbouring parts
 * of the same kind merged, or `null` when either side has more than
 * DIFF_LIMIT words.
 */
export function diffWords(before: string, after: string): Part[] | null {
  const a = tokenize(before);
  const b = tokenize(after);
  if (a.length > DIFF_LIMIT || b.length > DIFF_LIMIT) return null;

  // Shared ends need no table.
  let start = 0;
  while (
    start < a.length &&
    start < b.length &&
    word(a[start]) === word(b[start])
  )
    start++;
  let endA = a.length;
  let endB = b.length;
  while (
    endA > start &&
    endB > start &&
    word(a[endA - 1]) === word(b[endB - 1])
  ) {
    endA--;
    endB--;
  }

  // Longest common subsequence over the middle, filled from the end so the
  // walk below can go forwards.
  const n = endA - start;
  const m = endB - start;
  const width = m + 1;
  const table = new Uint16Array((n + 1) * width);
  for (let i = n - 1; i >= 0; i--)
    for (let j = m - 1; j >= 0; j--)
      table[i * width + j] =
        word(a[start + i]) === word(b[start + j])
          ? table[(i + 1) * width + j + 1] + 1
          : Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);

  const parts: Part[] = [];
  const push = (kind: Part["kind"], token: string) => {
    // Deleted words keep a plain space, since their own whitespace belongs
    // to text that is no longer there.
    const text = kind === "del" ? word(token) + " " : token;
    const last = parts.at(-1);
    if (last?.kind === kind) last.text += text;
    else parts.push({ kind, text });
  };
  for (let k = 0; k < start; k++) push("same", b[k]);
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (word(a[start + i]) === word(b[start + j])) {
      push("same", b[start + j]);
      i++;
      j++;
    } else if (table[(i + 1) * width + j] >= table[i * width + j + 1]) {
      push("del", a[start + i++]);
    } else {
      push("add", b[start + j++]);
    }
  }
  while (i < n) push("del", a[start + i++]);
  while (j < m) push("add", b[start + j++]);
  for (let k = endB; k < b.length; k++) push("same", b[k]);
  return parts;
}

export interface Hunk {
  id: number;
  kind: "same" | "change";
  before: string;
  after: string;
}

// Lossless tokenization into non-whitespace words, newlines, and horizontal
// whitespace runs so concatenating tokens always reproduces the exact input.
const tokenizeExact = (text: string): string[] =>
  text.match(/\S+|\r\n|\n|\r|[^\S\r\n]+/g) ?? [];

/**
 * Computes whitespace-preserving diff hunks between `before` and `after`,
 * grouping contiguous deletions and insertions into addressable `change` hunks.
 * Returns `null` when either side exceeds `DIFF_LIMIT` tokens.
 */
export function diffHunks(before: string, after: string): Hunk[] | null {
  const a = tokenizeExact(before);
  const b = tokenizeExact(after);
  if (a.length > DIFF_LIMIT || b.length > DIFF_LIMIT) return null;

  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;

  let endA = a.length;
  let endB = b.length;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA--;
    endB--;
  }

  const n = endA - start;
  const m = endB - start;
  const width = m + 1;
  const table = new Uint16Array((n + 1) * width);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      table[i * width + j] =
        a[start + i] === b[start + j]
          ? table[(i + 1) * width + j + 1] + 1
          : Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);
    }
  }

  const hunks: Hunk[] = [];
  const pushSame = (token: string) => {
    const last = hunks.at(-1);
    if (last?.kind === "same") {
      last.before += token;
      last.after += token;
    } else {
      hunks.push({
        id: hunks.length,
        kind: "same",
        before: token,
        after: token,
      });
    }
  };
  const pushDel = (token: string) => {
    const last = hunks.at(-1);
    if (last?.kind === "change") {
      last.before += token;
    } else {
      hunks.push({
        id: hunks.length,
        kind: "change",
        before: token,
        after: "",
      });
    }
  };
  const pushAdd = (token: string) => {
    const last = hunks.at(-1);
    if (last?.kind === "change") {
      last.after += token;
    } else {
      hunks.push({
        id: hunks.length,
        kind: "change",
        before: "",
        after: token,
      });
    }
  };

  for (let k = 0; k < start; k++) pushSame(b[k]);
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[start + i] === b[start + j]) {
      pushSame(b[start + j]);
      i++;
      j++;
    } else if (table[(i + 1) * width + j] >= table[i * width + j + 1]) {
      pushDel(a[start + i++]);
    } else {
      pushAdd(b[start + j++]);
    }
  }
  while (i < n) pushDel(a[start + i++]);
  while (j < m) pushAdd(b[start + j++]);
  for (let k = endB; k < b.length; k++) pushSame(b[k]);

  return hunks;
}

/**
 * Reconstructs text from diff hunks, substituting `before` for any `change`
 * hunk whose `id` is in `rejected` and `after` otherwise.
 */
export function composeHunks(
  hunks: readonly Hunk[],
  rejected: ReadonlySet<number>,
): string {
  let out = "";
  for (const hunk of hunks) {
    out +=
      hunk.kind === "change" && rejected.has(hunk.id)
        ? hunk.before
        : hunk.after;
  }
  return out;
}
