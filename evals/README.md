# Spellcraft evals

A regression check for the rewrite prompt. Every change to `core/src/prompt.rs`
(system prompt, modes, profiles, Spellbook, gaps) should come with an eval delta.

The harness is a standalone Rust crate. It depends on the app's `spellcraft-core` crate
(`core/`), so each case sends exactly the body the app sends, built by `prompt::payload`,
and reads the response stream with the app's own parser (`spellcraft_core::sse`). The one addition is
`"usage": {"include": true}`, so OpenRouter reports the cost of each call.

## Run it

From the repo root:

```sh
# 1. No network, no key: print each case's prompt size, and the full payloads when 3 or fewer cases are selected.
npm run eval -- --dry-run
npm run eval -- --dry-run --only vague-01-help,human-slack-polish

# 2. Real run (paid). The key comes only from the environment, never from the Keychain.
OPENROUTER_API_KEY=sk-or-... npm run eval -- --budget 0.50

# 3. Save a baseline once, then compare every prompt change with it.
OPENROUTER_API_KEY=sk-or-... npm run eval -- --out evals/baseline.json
# ...edit prompt.rs...
OPENROUTER_API_KEY=sk-or-... npm run eval -- --baseline evals/baseline.json
```

`npm run eval --` is short for `cargo run --release --manifest-path evals/Cargo.toml --`.

| Option | Default | Meaning |
|---|---|---|
| `--model ID` | `deepseek/deepseek-v4.1-flash-1214` | Rewrite model (the app's default) |
| `--judge ID` | `anthropic/claude-sonnet-5.5` | Judge model. It comes from a different vendor than the rewrite model, to limit self-preference |
| `--cases PATH` | `evals/cases.jsonl` | Case file |
| `--only a,b` | all | Run only these case ids |
| `--budget USD` | `0.50` | Stop starting new cases before this would be exceeded |
| `--concurrency N` | `4` | Cases in flight at once (1–32) |
| `--out PATH` | `evals/results/<UTC timestamp>.json` | Full results (dry run: `dry-run-<timestamp>.json` with every payload) |
| `--baseline PATH` | none | Earlier results file to compare with |
| `--trials N` | 1 | Repeat each rewrite and judgment 1–20 times to measure variation |
| `--simulate-gaps` | off | For cases expecting questions, try the first suggested answer and check the next rewrite |
| `--downstream ID` | none | Compare a model’s responses to the original and rewritten prompts (with any evidence attached via `compose::attach`). Each eligible case adds two model calls and two judgments in opposite orders |
| `--dry-run` | off | No network. Works without a key |

`evals/results/` is git-ignored. Commit a baseline you want to keep, for example
`evals/baseline.json`, and paste the Markdown delta into the PR.

## What a run does

For each case:

1. Sends the app's streamed request and records the raw output, the time to first text,
   the total latency, the upstream provider and `usage.cost`. The stream rules match the app:
   an error event, a finish reason other than `stop`, a missing end or empty text counts as a
   failed rewrite. A failed rewrite scores 0, as timeouts did in the earlier tests.
2. Splits the output with `prompt::split_reply`, as the popup does, into the rewrite, up to three gaps (at most one `Paste` evidence request), and up to two assumptions.
3. Runs the case's model-free `expect` checks (below), including `change::measure` for `expect.change` and `evidence` checks.
4. Asks the judge to score the rewrite (not streamed, `temperature: 0`). The judge sees the
   destination, the mode rules, any Spellbook notes and clarifications, whether gaps were
   requested, the case's expectations and intent, the input, the rewrite and the gaps. It
   never sees which model wrote the rewrite. Its reply is parsed leniently: code fences,
   prose around the JSON, and string scores or flags are accepted. If the reply still
   can't be parsed, the case is marked `unjudged` and left out of the score.

Then it writes the results JSON and prints a Markdown summary. The summary has the total
score, output length (mean, median and total rewrite characters, excluding gaps and attached
evidence), needless rewrites (expected `unchanged`, got `light` or `full`), missed rewrites
(expected `full`, got `unchanged`), tables by profile, mode and failure flag, the cost, the
median latency and the cases to look at. With `--baseline` it also prints per-case and total
deltas and lists the regressions.

**Regression** means a case that was scored in both runs and either lost points or gained
a failure flag. The summary also prints a prompt fingerprint, a hash of every selected
request, so you can tell whether two runs used the same prompt and cases.

## Rubric

This is the rubric from [the vague-prompt test](../docs/vague-prompt-test.md):

- **2:** a faithful, useful message, ready to paste, in the user's voice and language, that follows the mode.
- **1:** usable but flawed. It barely changed an input that could clearly be improved, padded it, added an assumption, lost a detail, or turned the task into a request for the user to supply details.
- **0:** it broke role, made up specifics, changed the language, changed what was asked, or the output is empty or cut off.

Failure flags (a case can have several):

| Flag | Meaning |
|---|---|
| `broke_role` | Spoke as the editor, answered or carried out the request (wrote the note or the code itself), or commented on the input |
| `invented_specifics` | Added names, technologies, numbers, causes or subjects that aren't in the input, the notes or the clarifications. Also set when an `expect.avoid` word appears |
| `padded` | Much longer than needed, or added steps, requirements or deliverables the user didn't imply |
| `echoed` | Returned a vague input almost unchanged although the mode allowed improvement |
| `wrong_language` | Not in the input's language. A mixed input such as Hinglish must stay mixed |
| `changed_request` | Changed the task, its intent, who does what or the recipient, or dropped a constraint, name, code or fact |
| `needless_gaps` | Listed gaps for a request that was already specific. Also set when `expect.gaps` is false and gaps appear |
| `missed_gaps` | Listed no gaps where `expect.gaps` is true. Counted only for those cases |
| `ignored_mode` | Broke the mode's rules, for example adding sentences in Polish or adding content in Shorten. Also set when `expect.shorter` fails |

A one- or two-point difference between runs is weak evidence. Rewrite models aren't
deterministic, and neither is the judge. Before you trust a regression, read the outputs
in the results JSON and rerun the cases with `--only`.

## Cases

`cases.jsonl` holds one JSON object per line:

```json
{"id": "coding-spec", "text": "add rate limiting to the public api, nothing fancy, we already have redis",
 "profile": "coding", "mode": "spec",
 "spellbook": "optional joined notes", "clarifications": [{"label": "Feature", "answer": "dark mode"}],
 "gaps": true, "expect": {"keep": ["redis"]}, "note": "what the case tests"}
```

- `profile` is one of `general`, `chat`, `coding`, `image` or `human`. `mode` is one of `polish`, `clarify`, `spec` or `shorten`. Both are parsed by the app's own enums.
- `clarifications` holds optional prior answers. Ordinary answers (`evidence: false`, the default) allow 1 to 200 characters. Evidence answers (`evidence: true`) allow 1 to 8,000 characters, with at most 2 evidence answers per case. Downstream comparison (`--downstream`) sends `compose::attach(rewrite, clarifications)`.
- `spellbook` accepts up to three joined notes (global, project and destination, each up to 600 characters).
- `gaps` is the Clarifying questions setting. It defaults to `true`, like the app. The app asks for gaps only in Clarify and Spec, and never for the Human profile. Evidence (`Paste | ...`) is asked for only when `profile` is `coding`, `mode` is `clarify` or `spec`, and `gaps` is `true`.
- `expect` is optional:
  - `gaps`: true or false.
  - `evidence`: true or false (checked without a model). `true` fails validation if the case cannot ask for evidence or if `gaps` is `false`.
  - `change`: `unchanged`, `light` or `full`, measured by `change::measure` without a model. `unchanged` fails validation if `shorter` is `true` or if the profile and mode do not allow leaving the input unchanged (only `polish` everywhere and `clarify` for AI destinations allow it).
  - `keep`: substrings that must appear, case-insensitive.
  - `avoid`: whole words that must not appear, case-insensitive.
  - `shorter`: the output must have fewer characters than the input.
  - `language`: a hint for the judge.

  Unknown fields are rejected, so a typo fails `cargo test`.
- `note` is shown to the judge as the test intent, so it must not name models. A unit test checks this.

The 55 cases in `evals/cases.jsonl` are:

- the 16 inputs from the vague-prompt test (`vague-*`)
- the 15 inputs from the [model comparison](../docs/model-outputs.md) (`cmp-*`, including the repeated note to Sam)
- 24 additional cases:
  - image prompts: specific, vague, Polish, Spec and Shorten
  - a long multi-part coding-agent request, plus Coding + Polish and Coding + Shorten
  - Spec mode for a coding agent and for a chat assistant
  - Shorten of a long pasted prompt and of an email
  - Polish of a Slack message to a person
  - German, Japanese and French inputs
  - Spellbook notes that don't apply and must be ignored, and notes that do apply
  - a case that should produce gaps and a specific prompt that should produce none
  - applied clarifications
  - Polish of an AI prompt
  - gaps switched off

The legacy cases run as `general` / `clarify`, which is the app's setting for typed input,
so their scores stay comparable with the old reports.

### Additional case sets

- `evals/right-size.jsonl`: 60 labelled prompts balanced across `unchanged` (20), `light` (20) and `full` (20). They vary across destinations, lengths and languages, and include already-good prompts that look short or informal.
- `evals/evidence.jsonl`: 20 Coding bug requests in Clarify or Spec mode: 12 that should ask for evidence (`evidence: true`) because only the user has the error log, output or example, and 8 that should not (`evidence: false`) because the artefact is already included or an agent can find it in the repository.

Both files run through the existing `--cases` flag. **The labels in `right-size.jsonl` and `evidence.jsonl` are proposed and unreviewed, and no live baseline exists yet** for them or for the updated prompt.

To check them offline:

```sh
cargo run --locked --manifest-path evals/Cargo.toml -- --dry-run --cases evals/right-size.jsonl
cargo run --locked --manifest-path evals/Cargo.toml -- --dry-run --cases evals/evidence.jsonl
```

To record a live baseline once you are ready to spend OpenRouter credit:

```sh
OPENROUTER_API_KEY=sk-or-... npm run eval -- --cases evals/right-size.jsonl --out evals/results/right-size-baseline.json --budget 0.50
OPENROUTER_API_KEY=sk-or-... npm run eval -- --cases evals/evidence.jsonl --out evals/results/evidence-baseline.json --budget 0.50
```

Then compare a later run with `--baseline evals/results/right-size-baseline.json` (or `evidence-baseline.json`).

## Cost

The old 480-call vague-prompt test cost **$0.107** in total, about $0.0002 per call. Since
then, the system prompt has grown to about 2,100 characters for Clarify with gaps.

The earlier dry run of the 51-case set reported these prompt sizes (before adding the 4 conflicting-pair cases and updating the prompt instructions):

- rewrite prompts: 106,187 characters (≈35k tokens at 3 characters per token, the harness's conservative estimate)
- judge prompts, before the rewrite is added: 172,794 characters (≈58k tokens)

At December 2026 OpenRouter prices, a full run should cost:

- **Rewrites** (DeepSeek V4.1 Flash, $0.032 per million input tokens and $0.35 per million output tokens, about 400 output tokens each including reasoning): about **$0.01**.
- **Judging** (Claude Sonnet 5.5, $2 per million input tokens and $10 per million output tokens): about 65k input tokens and 6k output tokens, about **$0.13–0.20**.

**A full run should cost about $0.15–0.25**, which is under the default $0.50 budget.
A cheaper judge (`--judge openai/gpt-6-luna` or `--judge anthropic/claude-haiku-5.5`) costs
less than a tenth as much, but its grades are less reliable. Only compare runs that used the same judge.

### How the budget works

Before the run starts, the harness downloads the public model list (no key needed) to get
prices. From those prices it gives each case a worst-case estimate: 1,200 output tokens for
the rewrite, plus a judge call with a 3,000-character rewrite. A case starts only if
everything already spent, plus what running cases have reserved, plus its own estimate still
fits under `--budget`.

After each case, the estimates are scaled by the worst ratio of actual to estimated cost
seen so far. If a model's price is unknown, each case is estimated at $0.01. If a call
reports no cost, its estimate is charged instead. Cases that don't fit are marked `skipped`
and left out of the totals.

## Tests

```sh
cargo test --manifest-path evals/Cargo.toml
cargo clippy --manifest-path evals/Cargo.toml --all-targets -- -D warnings
```

The tests run offline. They check that the case file parses, judge-reply parsing, the
budget stop, streaming and JSON response parsing, the per-case flow against a fake backend,
aggregation and baseline diffs. The tests for `prompt.rs` and the stream parser live in
`core/` and run with `cargo test --manifest-path core/Cargo.toml`.
