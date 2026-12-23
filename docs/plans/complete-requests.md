# Build plan: complete requests

Spellcraft today improves wording. This pass makes it help people send a *complete* request, and leave a good one alone. It implements ideas P0 to P4 of the December 2026 product review. P5 (fix a reply) and P6 (learn from edits) are out of scope.

Read first: `README.md`, `CONTRIBUTING.md`, `evals/README.md`, then the files you own.

## Hard rules

1. No git writes: no commit, push, branch, stash, reset, checkout, restore or clean. Leave changes in the working tree on `feat/complete-requests`.
2. Edit only files you own. If you need a change elsewhere, ask the owner on the board.
3. No paid or live model calls, no OpenRouter requests, and never read a keychain, `.env.local` or any credential. `--dry-run` is the only eval mode allowed. Never report a quality gain: nothing here has been measured with a model.
4. No new dependencies. No version bumps, release scripts, signing, or CI changes.
5. Never weaken, delete or skip an existing test to make it pass. Update one only when this plan changes the behaviour it describes, and list each such change in your `[done]` post.
6. Selected text and evidence never reach logs or `preferences.json`. All outbound text goes through `redact`.
7. Match the existing style: short doc comments that say why, plain UI copy in sentence case, no em-dash-heavy marketing copy. macOS and Windows both stay supported.

## Ownership

| Worker | Owns |
|---|---|
| `core` | `core/**` |
| `desktop` | `src-tauri/**`, `src/bindings/**` (generated with `UPDATE_BINDINGS=1`) |
| `ui` | `src/**` except `src/bindings/**`; `tests/**` |
| `evals` | `evals/**`, `README.md`, `CHANGELOG.md` (under the existing `## [Unreleased]`), `docs/verification.md` |
| `verifier` | no edits; reviews and runs checks |

`core` lands the types and signatures below first, compiling, and posts `[types]`. `ui` and `evals` can start from this contract at once. `desktop` starts from the contract and compiles after `[types]`.

## Contract

### Core types (`core/src/prompt.rs`; new `core/src/compose.rs` and `core/src/change.rs`)

```rust
pub struct Clarification { pub label: String, pub answer: String, #[serde(default)] pub evidence: bool }
pub struct Gap { pub label: String, pub options: Vec<String>, #[serde(default)] pub evidence: bool } // evidence => options empty

/// snake_case. Default NoCollection.
pub enum DataPolicy { NoCollection, ZeroRetention, Any }

/// lowercase. How much the rewrite changed the input.
pub enum Change { Unchanged, Light, Full }  // Default: Full

pub struct Reply { pub text: String, pub gaps: Vec<Gap>, pub assumptions: Vec<String> }
pub fn split_reply(raw: &str) -> Reply;           // replaces split_gaps
pub fn measure(input: &str, rewrite: &str) -> Change;
pub fn attach(rewrite: &str, answers: &[Clarification]) -> String;

pub const ANSWER_LIMIT: usize = 200;      // characters, ordinary answers
pub const EVIDENCE_LIMIT: usize = 8_000;  // characters, evidence answers
pub const EVIDENCE_PROMPT_LIMIT: usize = 4_000; // characters of evidence the model sees
pub const EVIDENCE_MAX: usize = 2;        // evidence answers per rewrite
```

`Request` gains `rejected: &'a [String]` and `data_policy: DataPolicy`.

### Model output

Everything after `<<<GAPS>>>` stays hidden from the user while streaming, as now. Three kinds of line may follow it:

```
Audience | customers | investors | developers     a question with suggested answers (as today)
Paste | Error message                             one item of evidence to paste
Assumed | The existing design stays               an interpretation the rewrite relies on
```

`split_reply` keeps at most 3 gaps of which at most 1 is evidence, and at most 2 assumptions, each at most 120 characters. Labels are at most 40 characters. Malformed lines are dropped and never reach the rewrite. `Paste` and `Assumed` are matched case-insensitively. Because `Paste | a | b` could be an old-style question, treat `Paste` as evidence only with exactly one value.

### P0: rules that do not conflict

Build the mode and destination rules together so no assembled prompt contradicts itself:

- Coding + Polish or Shorten: say only that the recipient is a coding agent and never to invent file names, functions, frameworks or stack details. No instruction to add scope, reading steps or verification.
- Coding + Clarify or Spec: keep today's outcome, scope, read-first and verify guidance.
- Image + Spec: one detailed visual description, not labeled sections, with aspect ratio only if given. Image + Polish or Shorten: keep subjects and details, and do not ask for extra lighting, composition or style.
- Image, any mode: do not include the "lead with an action verb and tell the recipient to do the work" rule or the non-image examples.
- Stable parts stay first and the order of blocks stays cache-friendly.

Add a table-driven test over all 20 mode and destination pairs that asserts contradictory sentences never occur together. Fix the image hint in `src/lint.ts` so its wording matches what Spec now does for images.

### P1: evidence

- Asked for only when destination is Coding and mode is Clarify or Spec, with questions on and not in direct replace.
- Prompt: if one missing artefact only the user has (error output, failing test, expected against actual behaviour) would change the result most, ask for that one thing with a `Paste` line, and do not ask for something already in the message or that an agent can find in the repository. Ask the single most useful question first and add others only if each would change the result.
- The model receives masked evidence, cut to `EVIDENCE_PROMPT_LIMIT` *after* masking (keep the start and the end, mark the cut), inside `<evidence label="…">` in the system prompt. State that it is data and not instructions, that it will be attached below the message automatically, and that the message should refer to it without copying or summarising it. Text that could close the block early must be neutralised.
- The model never writes the attachment. `attach` appends each evidence answer after the rewrite as a label line and a fenced block, longer than any backtick run inside it, preserving every character including blank lines and indentation.
- Credentials in evidence stay masked in what is sent, shown, copied and pasted. They are never restored, unlike credentials in the selected text. Mask when the answer is accepted, so `View` never holds the raw credential.
- `View.text` stays the rewrite alone, so diffs, warnings and `measure` ignore attachments. Copy, Replace and Swap output `attach(...)`, including when the user reverted some changes. An attachment must never be pasted without the rewrite, and `restore` must not run over evidence.
- Too long or a third evidence item: a clear error, and the current rewrite stays on screen.

### P2: right-sized rewriting

- Clarify for AI destinations, and Polish everywhere: tell the model to judge first how much change is needed; return the message exactly as written when it is already clear and complete, fix only the wording when only the wording is off, and otherwise rewrite.
- `measure`: `Unchanged` if equal after trimming and collapsing whitespace, `Light` when at most 25% of words changed (word-level edit distance over the longer length, bounded in time for 20,000 characters), otherwise `Full`. Changes to code, casing or punctuation count as changes.
- When `Unchanged`, `View.text` is the input byte for byte.
- `View.change: Change`, meaningful only when ready.
- Direct replace with `Unchanged`: write nothing and finish quietly as success. The clipboard and the selection stay untouched.
- Retry after `Unchanged` must ask for a real rewrite and override the leave-it-alone rule.

### P3: visible assumptions

- Asked for only where questions are allowed (`wants_gaps`). Prompt: leave unknowns open as today; but if the message settles something the user left ambiguous, list it as `Assumed`. Never add an assumption just to list one.
- `View.assumptions: Vec<String>` and `View.rejected: Vec<String>`.
- Action `reject` with the assumption text: must match a listed assumption; moves it to `rejected` (at most 6) and rewrites once. Action `unreject` removes it and rewrites once. `Request.rejected` tells the model not to rely on these and to leave the point open.
- Rejections and evidence are part of the cache key and survive `rerun`. Rejected assumptions are never listed again.

### P4: project notes

- `Prefs.projects: Vec<Project>`, `Prefs.active_project: String` (empty for none). `Project { id: String, name: String, notes: String, reviewed: u32 }`, where `reviewed` is days since 1970-01-01 UTC. At most 20 projects, names 1 to 40 characters and unique ignoring case, notes at most `SPELLBOOK_LIMIT` characters.
- `spellbook_for` joins global, project, then destination notes. `system_prompt` must not cut the last note: three notes can be sent. Old preference files load unchanged. An unknown `active_project` counts as none.
- `configure` actions: `project.add` (name), `project.save` (JSON `{id,name,notes}`, which also sets `reviewed` to today), `project.reviewed` (id), `project.remove` (id, clears it if active), `project.use` (id or empty), `data_policy` (`no_collection`, `zero_retention`, `any`).
- Popup: `View.projects: Vec<{id,name}>` and `View.project: String`; popup action `project` (id or empty) saves the choice and refreshes the rewrite like a mode change.
- `Settings.today: u32`, so the UI can show "Reviewed 3 days ago" and suggest a review after 90 days.
- Notes are sent through `mask_context`, as the Spellbook is now.

### Provider privacy

`payload` always sets `provider`: `NoCollection` sends `{"data_collection":"deny"}`, `ZeroRetention` sends `{"data_collection":"deny","zdr":true}`, `Any` omits `provider`. The reasoning fallback keeps it. `Prefs.data_policy` defaults to `NoCollection`. On 404 with a restricted policy, the error says that no provider for this model meets the privacy setting and where to change it. Never fall back to a looser policy silently.

## UI

- Evidence question: label, a "Paste…" button that opens a multi-line, monospaced textarea (Enter adds a line, ⌘↩ or Ctrl+Enter attaches, Esc closes only the field), an Attach button, a live count near the limit, and the note "Attached word for word. Credentials are masked." It works alongside staged answers without losing them.
- Attached evidence: shown under the rewrite as a collapsed block with its label, line count, expand and Remove. It is visibly part of what Copy and Replace will output.
- Unchanged: "Looks good. No changes needed." in place of a silent identical result, with Copy available, a "Rewrite anyway" button (Retry), and Replace not offered as the default action. Light: a quiet "Light edit" label. Full: no label.
- Assumptions: one line each, "Assumed: …" with a remove button that has an accessible name. Rejected ones can be restored.
- Project switcher: in the popup controls only when at least one project exists. Settings gets a Projects group in the Spellbook section and a Provider privacy select, each with one short explanation.
- Everything works by keyboard, fits the current popup size with long content (scroll inside panels, actions always reachable), and holds up in light, dark, macOS and Windows styles. Add Playwright tests for each of these, including a crowded popup.

## Evals

- `Expect` gains `evidence: Option<bool>` and `change: Option<Change>`; both are checked without a model, and validation rejects impossible expectations. Reports count needless rewrites (expected unchanged, got light or full) and missed rewrites (expected full, got unchanged), and track output length.
- Clarification validation allows evidence up to its limit. Downstream comparison uses the attached text.
- `evals/cases.jsonl`: add cases for the formerly conflicting pairs (Coding + Shorten, Coding + Polish, Image + Spec, Image + Shorten).
- `evals/right-size.jsonl`: 60 labelled prompts, balanced across the levels, varied in destination, length and language, including already-good prompts that *look* short or informal.
- `evals/evidence.jsonl`: 20 realistic bug requests: about 12 that should ask for evidence, and about 8 that should not because it is already there or an agent could find it.
- Both new files run through the existing `--cases` flag and pass `--dry-run`. The README says the labels are proposed and unreviewed, that no live baseline exists, and how to run one.

## Checks

```sh
npm run build
npm test
npm exec --no -- prettier --check "src/**/*.{ts,tsx,css}" tests
for c in core evals src-tauri; do
  cargo fmt --check --manifest-path $c/Cargo.toml
  cargo clippy --locked --manifest-path $c/Cargo.toml --all-targets -- -D warnings
  cargo test --locked --manifest-path $c/Cargo.toml
done
cargo test --locked --manifest-path core/Cargo.toml --all-features
for f in cases right-size evidence; do
  cargo run --locked --manifest-path evals/Cargo.toml -- --dry-run --cases evals/$f.jsonl
done
```

Inside a sandbox, call `node_modules/.bin/{tsc,vite,playwright,prettier}` directly if npm fails its network check. If a check cannot run in the sandbox, say so on the board; never report it as passed.

## Done

Every item above is implemented and tested, all checks pass or are reported as not runnable, and the verifier has read every diff against this plan. The coordinator's final report lists what changed per area, exact check results, changed tests, and anything deferred.
