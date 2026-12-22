# Prompt enhancement: research and proposals for Spellcraft

21 Dec 2026. A record of the research and proposals from that day. Destinations, modes, Spellbook and clarifying questions have since shipped, and the prompt code moved from `router.rs` to [prompt.rs](../core/src/prompt.rs).

**Main finding: missing information, not wording, limits Spellcraft's rewrites.** The [live test](live-test-report.md) shows this clearly. `fix this its not working properly` became a cleaner sentence, but both answers still asked for the code. A rewriter that sees only the selected text can reorder and clarify it. It can't add facts the user never wrote down. The research below points the same way. The ideas with the most impact either supply context automatically or help the user supply it quickly. Better phrasing matters less.

Spellcraft already applies several standard techniques. The original single prompt, `INSTRUCTION`, sets a role and fixes the speaker and recipient. It bans answering the prompt, keeps simple requests short, and gives two examples. The next gains come from three sources: what the rewriter knows about the destination, what it knows about the user, and what it can learn from them.

## Part 1: What the research says

### 1. Underspecification is the core problem, and fixing it by rule is fragile

- [Yang et al. (2025), *What Prompts Don't Say*](https://arxiv.org/abs/2505.13360): models guess unstated requirements correctly only 41.1% of the time. Underspecified prompts are **2× as likely to regress** when the model or prompt changes, with accuracy drops above 20%. Spelling out every requirement does not reliably help either. Models follow a limited number of instructions, and requirements can conflict. The authors recommend **proactive requirements discovery** and requirements-aware optimization, which gained 4.8% on average.
- [Su & Cardie (2026), *Knowing but Not Showing*](https://arxiv.org/abs/2605.25284): models can recognize an ambiguous query when explicitly asked, with roughly 60–80% accuracy. In normal use they still answer directly almost every time. Adding context makes them *more* confident and *less* likely to ask. The practical lesson: ask for an ambiguity judgment as its own task, separate from the main answer.
- [Sarkar et al. (2025)](https://arxiv.org/abs/2503.16789) studied rewrites of real chatbot prompts. Rewriting weak prompts produced better answers without changing intent, and **rewrites got better as more conversation context was available**. Rewriters must make plausible assumptions about goals.

**For Spellcraft:** assumptions should be visible and easy to correct, not silently built into the rewrite. Context from the surrounding work is the main lever for quality.

### 2. Shorter, focused instructions beat long ones

- The [*Curse of Instructions*](https://openreview.net/pdf/848f1332e941771aa491f036f6350af2effe0513.pdf) study found that the chance a model follows *all* instructions drops roughly as p<sup>n</sup> as instructions are added.
- Anthropic's [context engineering guidance](https://www.anthropic.com/research/effective-context-engineering-for-ai-agents) recommends "the smallest possible set of high-signal tokens". It warns against both brittle rule lists and vague prompts that "falsely assume shared context". It also recommends a few diverse, typical examples instead of a long list of edge cases.
- Spellcraft's own [vague-prompt test](vague-prompt-test.md) found the same failure: GPT‑5 Mini turned `why is it slow` into a ten-item infrastructure checklist.

**For Spellcraft:** a rewrite should add structure in proportion to the task. Every addition to the system prompt (modes, profiles, memory) should be short and included only when relevant.

### 3. Clear, contextual, structured prompts work across vendors

Anthropic's [prompting best practices](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices) recommend the following:

- **Be explicit about the desired output and scope.** Their example shows that "Create an analytics dashboard" gets a minimal result unless the prompt asks for more.
- **Give the reason behind a constraint.** The model generalizes from the reason. "Never use ellipses" works better as "this is read aloud by text-to-speech, so…".
- **Use 3–5 relevant, diverse examples**, tagged so they are separate from the instructions.
- **Separate instructions, context and input with tags.** This matters most when a prompt mixes them.
- **Apply a colleague test:** would a capable person with no background on the task understand the prompt?

For agent work, the same guide recommends breaking long tasks into steps, tracking state, and setting explicit checks to verify the result.

**For Spellcraft:** the "why" and the success check are the most useful things a rewrite can add when the user implied them. Prompts for coding agents need different scaffolding than chat questions.

### 4. Spec-driven development: the prompt becomes a document that drives the work

GitHub's [Spec Kit](https://blog.github.com/ai-and-ml/generative-ai/spec-driven-development-with-ai-get-started-with-a-new-open-source-toolkit/) splits agent work into **Specify** (who, what, why, what success looks like), **Plan** (stack, constraints), **Tasks** (phased pieces) and **Implement**, with a review between phases. Martin Fowler's [comparison of Kiro, spec-kit and Tessl](https://martinfowler.com/articles/exploring-gen-ai/sdd-3-tools.html) describes the same trend: the spec is the main artifact, and code is generated from it.

**For Spellcraft:** this is how a prompt enhancer can affect a whole workflow. A one-line request to a coding agent can become a short spec: goal, constraints, acceptance check, and a "plan first, then implement" step. It can also become a sequence of prompts.

### 5. Products that enhance prompts adapt to the target and often ask questions

- Bolt, v0 and Lovable offer an **Enhance prompt** button that turns a one-line idea into an app spec. According to [third-party guides](https://bestvibecodingplatform.com/blog/bolt-new-prompts), Bolt's version asks a few questions before writing the fuller prompt.
- Text-to-image systems rewrite prompts heavily, adding the visual detail that diffusion models need. [PromptEnhancer (2025)](https://arxiv.org/abs/2509.04545) trains a rewriter against a 24-point list of image failure modes. [FaithRewriter (2026)](https://arxiv.org/abs/2606.08492) warns that rewriters "over-infer missing details" and drift from what the user meant. Spellcraft saw the same thing when Gemini 2.5 Flash Lite invented "eco-friendly cleaning products".

**For Spellcraft:** the right kind of enhancement depends on the destination. Image prompts need visual detail. Agent prompts need scope and checks. Chat questions need a clear goal. A message to a person should not be treated as a prompt at all.

### 6. Automatic prompt optimization: improving the rewriter itself

- [APE](https://arxiv.org/abs/2211.01910) has a model propose candidate instructions and keeps the one that scores best. Its instructions matched or beat human-written ones on 24 of 24 instruction-induction tasks. [ProTeGi](https://arxiv.org/abs/2305.03495) edits prompts using written critiques of failures. [OPRO](https://arxiv.org/abs/2309.03409) shows the optimizer the history of prompts and their scores.
- [GEPA (ICLR 2026)](https://arxiv.org/abs/2507.19457) reflects in natural language on execution traces, proposes targeted edits, and keeps a Pareto set of strong candidates. It outperformed MIPROv2 by more than 10% and GRPO by 6% on average, with up to 35× fewer rollouts. For Spellcraft the key point is that it learns from *a few* examples.
- [BPO (ACL 2024)](https://arxiv.org/abs/2311.04155) trains a model-agnostic prompt rewriter on human preference data. Rewriting raised win rates by 22% for ChatGPT and 10% for GPT‑4, without training either model. This is the published case for Spellcraft's whole premise.
- [Rephrase and Respond](https://arxiv.org/abs/2311.04205) shows that a separate rephrasing model can improve another model's answers. It works best when the rephrased and original questions are sent together.

All of these methods require a **metric**. A survey of the field is in [Ramnath et al. (2025)](https://arxiv.org/abs/2502.16923), and a taxonomy of 58 techniques is in [*The Prompt Report*](https://arxiv.org/abs/2406.06608).

**For Spellcraft:** an evaluation set is needed before tuning anything. Once it exists, the user's own Replace, Retry and edit actions are the preference signal that BPO and GEPA learn from.

## Part 2: Proposals, by priority

Priority weighs expected quality gain against build effort and risk to Spellcraft's commitments: ready-to-paste output, no invented specifics, nothing leaves the Mac unexpectedly, no prompt history.

| # | Idea | Impact | Effort | Do it |
|---|---|---|---|---|
| 0 | Regression eval harness | Enables everything else | S–M | **First** |
| 1 | Destination-aware profiles | High | S–M | **Now** |
| 2 | Modes with intensity, including an agent spec mode | High | S | **Now** |
| 3 | "Gaps" chips: show assumptions, answer in one click | High | M | **Next** |
| 4 | Spellbook: personal and per-app context | Med–High | M | Next |
| 5 | Prompt chains for agent workflows | Medium | M | Later |
| 6 | Local tuning from your own feedback | Med–High | L | Later, opt-in |
| 7 | Context from the surrounding text | High | L | Explore, opt-in |
| – | Quick wins: better examples, local lint, show changes | Low–Med | XS–S | Anytime |

### 0. Regression eval harness (do this first)

**Why:** underspecified prompts regress twice as often when models change, and every idea below changes the system prompt. The two model reports already describe an informal method. This turns it into a repeatable check.

**How it works:**
- Add `evals/cases.jsonl`. It merges the 16 vague inputs and the 15 comparison inputs, plus new cases for each profile and mode (an image prompt, a long Claude Code request, a Slack message to a person, a non-English prompt).
- Add `npm run eval -- --model <id>`. It sends exactly what the app sends, by importing the system-prompt builder from Rust through a small CLI binary or a shared text file. It records output, latency and `usage.cost`.
- Score each output with a strong judge model, using the existing rubric (2/1/0) and named failure types: *broke role*, *invented specifics*, *padded*, *echoed*, *wrong language*, *changed the request*. Report totals and a diff against the last saved baseline.
- Keep a budget cap, as in the earlier tests. A full run costs about $0.10.

**Done when:** any prompt change comes with an eval delta in the PR.

### 1. Destination-aware profiles

**Why:** the best enhancement depends on what receives the prompt (research §3, §5). Today one instruction covers ChatGPT, Cursor, Midjourney and a Slack DM. The current prompt even assumes the recipient is "another AI".

**How it works:**
- `mac.m` already reads the frontmost app's `bundleIdentifier` to detect terminals. Return it, plus the browser tab host where Accessibility exposes it (`AXURL` or `AXDocument`), from `sc_capture`.
- A local table maps app and host to a **profile**. Each profile is 2–4 sentences added after the base instruction:
  - **Chat assistant** (chatgpt.com, claude.ai, gemini.google.com): clarify the goal, desired format and depth. Keep it conversational.
  - **Coding agent** (Cursor, VS Code, Zed, Xcode, Claude Code panes): state the outcome, scope and out-of-scope items, give a verification step, and ask the agent to read the relevant code before editing. Never invent file names or stack details.
  - **Image or video generator** (Midjourney, Discord, image tools in the browser): describe subject, setting, composition, lighting, style and aspect ratio as visual description. Keep every concrete noun the user wrote and add no new subjects.
  - **Human recipient** (Slack, Mail, Messages, Teams): don't make it a prompt. Improve clarity and tone for a person, using the "Polish" behavior.
  - **Default**: today's behavior.
- The popup shows the chosen profile as a small label, such as "for coding agent", which can be clicked to change it. Users can override the mapping per app in Settings.
- **Privacy:** only the profile *text* goes to OpenRouter, never the bundle ID or URL. Update the "What leaves the Mac" section of the README.

**Example:** `add dark mode` selected in Cursor →
> Add a dark mode to this app. First look at how styles and theming are currently handled, then implement a dark theme that follows the user's system setting and can be toggled manually. Keep the existing light theme unchanged and verify both themes render correctly on the main screens.

The same text in Slack stays a message to a person, for example: *Could we add a dark mode?*

**Risk:** a wrong guess about the destination. The visible label and one-click override handle that.

### 2. Modes with intensity

**Why:** the brief already lists modes (more detailed, shorter, structured) as a later feature. The research adds a reason: over-scaffolding hurts (§2), so the user should choose how much structure gets added.

**How it works:** the popup shows a segmented control, with keyboard shortcuts ⌘1–⌘4. The last choice is remembered per profile.

| Mode | What it adds | Typical use |
|---|---|---|
| **Polish** | Grammar, clarity, nothing new | Messages, quick questions |
| **Clarify** (default) | Today's behavior: action verb, goal, a success check when useful | Most prompts |
| **Spec** | Goal, context, constraints, acceptance criteria, out of scope, in short labeled sections. Unknowns stay as explicit open points. | Coding agents, app builders, long tasks |
| **Shorten** | Tighten wording and remove repetition, keeping every constraint | Long pasted prompts |

Each mode is a short addendum, like the profiles. **Spec** follows Spec Kit's *Specify* step (§4). It is the mode that most shapes the user's work beyond the next reply. Retry keeps the current mode, and switching modes reruns the request.

### 3. "Gaps" chips: show assumptions and answer them in one click

**Why:** this is the most direct response to the main finding. Models can detect ambiguity when asked to judge it as a separate task (§1, Su & Cardie). Asking the user is how app builders like Bolt get better prompts (§5). Currently Spellcraft correctly "leaves unknowns open", so the user never learns what was missing.

**How it works:**
- The model streams the rewrite as it does now, then a delimiter line (`<<<GAPS>>>`), then at most 3 short items in the form `label | option A | option B | option C`. Only the rewrite is streamed into the editor and used for Replace or Copy. `Stream` in `router.rs` parses the text after the delimiter.
- Below the rewrite, the popup shows chips such as **Audience:** `developers` · `customers` · `investors`, or **Output:** `bullet list` · `email draft`.
- Clicking a chip sends a follow-up request: the original input, the last rewrite, and "the user clarified: Audience = customers". The rewrite updates. Typing in a chip opens a free-text answer.
- If the model omits or garbles the gaps section, no chips appear and nothing breaks. If the input is already specific, the instruction says to emit no gaps.
- A setting turns chips off for users who want the minimal popup.

**Example:** `write something for the launch` →
> Write an announcement for our upcoming launch that explains what is new, why it matters, and what readers should do next.

Chips: **Channel:** `blog post` · `email` · `social post` · **Audience:** `existing users` · `new prospects`

**Cost and latency:** about 20–40 extra output tokens per request. The rewrite still appears first. A chip click costs one more rewrite, about $0.0001 with the default model.

**Risk:** cheap models may emit chips for every input. The eval adds a "needless gaps" check.

### 4. Spellbook: personal and per-app context

**Why:** this applies context engineering (§2) to the user. It is a short, curated, high-signal block, like `CLAUDE.md` for coding agents. Rewrites improve with context (§1, Sarkar et al.).

**How it works:**
- Settings gets a **Spellbook** with a global note ("I'm a backend engineer; we use Rust and Postgres; I prefer concise answers") and optional notes per app or site. Notes are plain text, capped at about 600 characters each.
- The note is inserted as `<user_context>` with a strict rule: *use this only to make the request more precise where it clearly applies. Never add topics, deliverables or details the user did not ask for.*
- It is stored locally like the other preferences and sent only when non-empty. The README's privacy section names it.
- A later step: when a chip answer repeats (for example "Audience: customers" chosen three times in Mail), offer to save it to that app's note. This stays local and needs the user's confirmation.

**Example:** with "Rust/Tauri app, tests use Playwright and cargo test", `code for login` in Cursor gets "…add tests with the project's existing Playwright and `cargo test` setup" instead of "state any assumptions about the stack".

**Risk:** overreach, such as mentioning Rust in an unrelated prompt. Add eval cases where the Spellbook is irrelevant and must be ignored.

### 5. Prompt chains for agent workflows

**Why:** long agent tasks work better as phased steps with review in between (§3 Anthropic agentic guidance, §4 Spec Kit). One very large prompt runs into the instruction-following limits from §2.

**How it works:**
- In **Spec** mode, with the coding agent profile, a **Split into steps** action returns 2–5 numbered prompts. For example: (1) explore and propose a plan, (2) implement phase one, (3) implement the rest, (4) verify and summarize.
- The popup becomes a small queue. **Replace** inserts step 1, and the queue stays available from the menu bar. Pressing the hotkey again in the same field offers **Insert next step**. Nothing is sent automatically, and the user stays in control of each turn.
- Steps live in memory only and are cleared when the popup is dismissed or after an hour. This keeps the "no prompt history" commitment.

**Risk:** a more complex interface. Ship it after Modes and Gaps prove useful.

### 6. Local tuning from your own feedback (opt-in)

**Why:** BPO showed that human preferences make a better rewriter, and GEPA showed that a few reflected examples can noticeably improve a prompt (§6). Spellcraft already sees Replace, Copy, Retry and Escape, and could see how the user edited the rewrite before replacing it.

**How it works:**
- Settings gets an opt-in **Learn from my choices** toggle. When on, the app stores the last 50 (input, rewrite, outcome, final edited text) entries locally. They are encrypted at rest, shown in a viewer and deletable. This must be a deliberate exception to "no prompt history", explained in plain words.
- **Dynamic examples:** for each new request, choose 2 accepted pairs from the same profile as extra examples. Pick them by cheap lexical similarity, computed locally.
- **Tune my Spellcraft** button: send the retried and edited cases, with consent and a cost estimate shown first, to a strong model with a reflection prompt in the GEPA style. It asks what the rewrites got wrong and what one or two sentences of instruction would fix that. The result is a proposed addendum shown as a diff. The user accepts or rejects it, and it is stored in the user's Spellbook.

**Risk:** privacy and an apparent conflict with the product's promise. Keep it off by default, local, inspectable, and never needed for the main workflow.

### 7. Context from the surrounding text (exploratory, opt-in)

**Why:** this has the highest potential gain. Rewrites of `fix it` or `do the email thing again but nicer` can only become specific if the rewriter sees what "it" and "the email thing" refer to (§1). It has the highest cost too, because more text leaves the Mac.

**How it works:**
- When enabled for an app, capture up to about 2,000 characters before the selection from the same Accessibility element, or the previous message in a chat transcript where the app exposes it. Send it as `<surrounding_context>` (read-only, "do not rewrite or quote this") along with the selection.
- The popup shows a "＋context" badge whenever it was included, and the badge can be clicked to see the exact text sent.
- Terminals are excluded, as they are today, and so are secure fields.

**Risk:** Accessibility trees in web chats vary widely, and sending more text is a real privacy change. Prototype it on two or three apps, measure with the eval, and ship only as opt-in per app.

### Quick wins (any time)

- **Better built-in examples.** The instruction has two examples, both short commands, and the [model comparison](model-comparison.md) found one of them ("make this shorter") made a test case easier. Use 3–5 diverse examples per Anthropic's guidance: a question, a long multi-part request, a non-English input, and one where the right rewrite is almost unchanged. Wrap them in `<example>` tags. Check the result with the eval.
- **Local lint on the floating button, with no model call.** Simple local checks flag likely gaps instantly and for free: under 4 words, a pronoun with no referent ("fix it"), no object after the verb. The button shows a small dot, and the hover text suggests Spec mode or Gaps. Nothing leaves the Mac.
- **Show what changed.** An optional toggle shows a word-level diff between the original and the rewrite. It builds trust, helps users learn to write better prompts themselves, and makes invented specifics easy to spot. It runs locally on text the app already has.
- **Prompt caching order.** Keep the base instruction as an unchanging prefix, followed by the profile, mode and Spellbook. Providers on OpenRouter that cache prefixes then reuse the shared part.

## What not to do

- **Don't add specifics the user didn't give**, such as technologies, audiences or causes. This was the worst failure in both model tests, and research on image rewriting reports the same thing (§5). Ask through Gaps instead of guessing.
- **Don't scaffold every prompt.** Simple requests should stay simple (§2). Structure belongs in Spec mode.
- **Don't add phrases that only help one model**, such as "take a deep breath" or tips about tipping. Their effect depends on the model and fades with new releases, while Spellcraft lets users pick any model.
- **Don't change the system prompt without an eval run** (§1: twice the regression risk).

## Suggested sequence

1. **Eval harness**, plus the better-examples quick win measured with it.
2. **Profiles and Modes** together, since both are short addenda to the system prompt and share the prompt-builder refactor in `router.rs`: `payload(model, text)` → `payload(model, &Request { text, profile, mode, spellbook })`.
3. **Gaps chips**, which need the stream-parsing change and a new popup component.
4. **Spellbook**, then **prompt chains**.
5. **Feedback tuning** and **surrounding context** as opt-in experiments, each behind an eval result and a privacy review.
