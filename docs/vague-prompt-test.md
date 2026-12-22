# Vague-prompt test: choosing Spellcraft's default model

21 Dec 2026 · 16 vague inputs × 15 models × 2 runs = 480 calls through OpenRouter · total cost **$0.107**

**Recommendation: make `deepseek/deepseek-v4.1-flash-1214` the default.** It scored 63/64 here and costs about $0.08 per 1,000 rewrites. Of the four models that scored 62 or more, it is the cheapest. It also had the best value in the earlier [15-input comparison](model-comparison.md), where it scored 27/30. This is now the app's default, and the picker now lists DeepSeek, Mistral 5 Flash, MiMo‑V2.6 Flash, Mistral 5 Nano and GLM‑5.3 Flash. Qwen4 is left out because its results were inconsistent. **Runner-up:** `mistralai/mistral-5-flash`, which scored a perfect 64/64 but costs 75% more and wasn't covered by the earlier comparison.

## Results

| Model | Score, run 1 | Score, run 2 | Finished | Median time | Slowest 10% | Cost per 1,000 rewrites | Median words |
|---|---:|---:|---:|---:|---:|---:|---:|
| **DeepSeek V4.1 Flash 1214** | 31/32 | 32/32 | 32/32 | 2.17 s | 3.41 s | **$0.078** | 19 |
| Mistral 5 Flash | 32/32 | 32/32 | 32/32 | 2.58 s | 3.86 s | $0.136 | 20 |
| Qwen4 35B A3B | 32/32 | 31/32 | 32/32 | 1.58 s | 3.07 s | $0.100 | 26 |
| GLM‑5.3 Flash | 31/32 | 31/32 | 32/32 | 3.16 s | 5.45 s | $0.190 | 25 |
| MiMo‑V2.6 Flash | 30/32 | 30/32 | 32/32 | **1.05 s** | 1.58 s | $0.076 | 24 |
| Mistral 5 Nano | 29/32 | 28/32 | 32/32 | 1.47 s | 1.86 s | $0.060 | 12 |
| Claude Haiku 5.5 | 28/32 | – | 32/32 | 1.06 s | 1.15 s | $0.061 | 24 |
| GPT‑4.1 Mini *(previous default)* | 28/32 | – | 32/32 | 1.26 s | 1.46 s | $0.143 | 21 |
| Gemini 3.5 Flash‑Lite | 27/32 | – | 32/32 | 1.20 s | 1.33 s | $0.104 | 12 |
| MiniMax M3.1 Flash | 27/32 | – | 32/32 | 1.94 s | 3.00 s | $0.170 | 36 |
| GPT‑6 Luna | 22/32 | – | 32/32 | 2.45 s | 2.89 s | $0.068 | 6 |
| OpenRouter Free *(was in picker)* | 18/32 | – | 26/32 | 14.7 s | 55.6 s | $0 | 9 |
| GPT‑5 Mini *(was in picker)* | 15/32 | – | 32/32 | 6.73 s | 8.58 s | $1.655 | 72 |
| Gemini 2.5 Flash Lite *(was in picker)* | 14/32 | – | 32/32 | 0.92 s | 1.13 s | $0.030 | 11 |
| Claude Haiku 4.5 *(was in picker)* | 7/32 | – | 32/32 | 2.03 s | 2.39 s | $0.500 | 26 |

Only the top six models from run 1 were scored again in run 2. The times cover the whole streamed request. All costs come from the `usage.cost` field OpenRouter returned for each call. The key's recorded usage rose by $0.107, which matches the per-call total.

## Method

- **Request:** exactly what the app sent at the time: its single `INSTRUCTION` system prompt, since replaced by the rules in [prompt.rs](../core/src/prompt.rs), plus the raw selected text, streamed, using each model's default settings. The only extra field asked for usage data.
- **Inputs:** `help`, `make it better`, `explain`, `summarize`, `ideas?`, `is this good`, `fix the thing from yesterday`, `why is it slow`, `idk something about marketing`, `write something for the launch`, `can u do the email thing again but nicer`, `plan my week`, `code for login`, `write a poem`, `tell me about it`, `mejóralo`.
- **Scoring:** model names were replaced with shuffled letters, and the shuffle was redone for run 2. Each rewrite scored:
  - **2:** a faithful, useful message, ready to paste, in the user's voice and language.
  - **1:** usable but with a flaw: it barely changed the input, padded it, added an assumption, or turned the task into "ask me for details".
  - **0:** it broke role and spoke as the editor, made up specifics, changed the language, changed what was asked, or timed out.

  These are one reviewer's judgments. A difference of one or two points is weak evidence.

## How models failed

- **Breaking role:** Claude Haiku 4.5 answered as the editor in 12 of 16 cases, for example *"I need more context to improve this prompt. What should I summarize?"*.
- **Inventing specifics:** Gemini 2.5 Flash Lite turned `ideas?` into *"…a new mobile app focused on local community engagement"*, `idk something about marketing` into *"eco-friendly cleaning products"*, and the email request into one about *"the vendor… status of our order"*.
- **Padding:** GPT‑5 Mini rewrote `why is it slow` as a checklist of ten infrastructure categories, and `help` as a third-person spec. It was also the slowest and most expensive model tested.
- **Echoing the input:** GPT‑6 Luna often returned the input nearly unchanged (`Help me.`, `Is this good?`, `Write a poem.`). That was faithful, but it added nothing.
- **Wrong language:** MiniMax M3.1 Flash answered `mejóralo` in Hungarian.
- **Unreliable:** OpenRouter Free sent calls to 7 different models. 6 of 32 calls timed out after 90 s, and the median time was 14.7 s.

## DeepSeek V4.1 Flash, sample outputs

- `help` → *Help me with what I'm working on. If it isn't clear what I need, ask before proceeding.*
- `idk something about marketing` → *I don't know exactly what I need yet, but it's something about marketing. Help me narrow down what to focus on and suggest one concrete next step.*
- `code for login` → *Write the code for login, including the credential submission flow, success and failure handling, and a check that valid credentials succeed while invalid ones are rejected. State any assumptions about the stack or authentication approach.*

## Caveats

- **Provider spread:** OpenRouter sent DeepSeek's 32 calls to 9 different hosts, because the model has open weights. Selected text is therefore processed by whichever host serves each call. Mistral 5 Flash is served only by Mistral. If that matters, either pin providers in OpenRouter or use Mistral 5 Flash as the default.
- **Delay before text appears:** DeepSeek thinks briefly before writing, about 250 reasoning tokens, so the popup stays empty for around 2 s. MiMo‑V2.6 Flash and Claude Haiku 5.5 finish in about 1 s, but they scored lower here, and Haiku 5.5 answered instead of rewriting in the earlier comparison.
- **Qwen4 is inconsistent:** it scored 63/64 on these inputs but only 21/30 in the earlier comparison, so it isn't a safe default.
