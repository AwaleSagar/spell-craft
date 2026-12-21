# Which model fits Spellcraft?

**DeepSeek V4.1 Flash 1214 offers the best value in this sample.** Its 15 calls cost $0.000547424. It kept the exact API path and response constraint, rewrote both attempts at the note to Sam, and handled the client deadline without changing who owed the work. In one attempt it guessed Sam’s gender. It also switched the Hinglish instruction to English.

**GPT-6 Luna earned the highest overall score.** It handled the Hinglish request naturally, but in the first Sam test it wrote the note itself. Claude Haiku 5.5 was the fastest and made that mistake on both attempts. For an editor, a well-written answer to the embedded task can still be a bad rewrite.

## Finalists

| Model | Quality | Finished | Median time | Cost per 1,000 attempts |
| --- | ---: | ---: | ---: | ---: |
| [DeepSeek V4.1 Flash 1214](https://openrouter.ai/deepseek/deepseek-v4.1-flash-1214) | 27/30 | 15/15 | 1.61 s | $0.0365 |
| [GPT-6 Luna](https://openrouter.ai/openai/gpt-6-luna) | 28/30 | 15/15 | 2.43 s | $0.0704 |
| [Gemini 3.5 Flash Lite](https://openrouter.ai/google/gemini-3.5-flash-lite) | 23/30 | 15/15 | 1.11 s | $0.1272 |
| [Claude Haiku 5.5](https://openrouter.ai/anthropic/claude-haiku-5.5) | 21/30 | 15/15 | 0.96 s | $0.0818 |
| [Qwen4 35B A3B](https://openrouter.ai/qwen/qwen4-35b-a3b) | 21/30 | 15/15 | 2.16 s | $0.0436 |
| [GPT-4.1 Mini](https://openrouter.ai/openai/gpt-4.1-mini) | 18/30 | 15/15 | 1.23 s | $0.1463 |

The times measure the full request through the final streaming event for completed rewrites. Cost per 1,000 is an extrapolation from short prompts, including reasoning charges where applicable. Longer prompts, different routes and future prices can change this estimate. The results reflect Spellcraft’s current instructions and this small sample.

## How the comparison worked

The first round used the same six inputs on 11 models selected from the [OpenRouter catalog](https://openrouter.ai/models). The six least expensive models that finished all six rewrites advanced. They received six more inputs, then three checks for whether they would complete the task instead of editing the prompt. One check repeated the note to Sam. The short “make this shorter” case also appears in Spellcraft’s system examples, making that case easier.

Each request used the same Spellcraft instructions, model defaults, a 640-token output limit, and a maximum provider price tied to that model’s catalog price. Tests ran through OpenRouter with up to four requests at a time and no app changes. Test inputs were synthetic.

I reviewed the outputs by case with model names hidden during the initial readings. Each rewrite earned **2** for a useful, faithful, ready-to-paste prompt, **1** for a usable prompt with lost detail, unnecessary scope, or an assumption, and **0** for a material change in intent, an answer instead of a rewrite, or an incomplete result. These judgments are subjective. A one-point difference is weak evidence of a general quality advantage.

## First six inputs only

| Model | Quality | Finished | Median time | Cost per 1,000 attempts |
| --- | ---: | ---: | ---: | ---: |
| [GPT-6 Luna](https://openrouter.ai/openai/gpt-6-luna) | 12/12 | 6/6 | 2.54 s | $0.0662 |
| [GPT-6.2 Sol](https://openrouter.ai/openai/gpt-6.2-sol) | 12/12 | 6/6 | 1.25 s | $0.7730 |
| [DeepSeek V4.1 Flash 1214](https://openrouter.ai/deepseek/deepseek-v4.1-flash-1214) | 11/12 | 6/6 | 1.68 s | $0.0589 |
| [Gemini 3.8 Flash](https://openrouter.ai/google/gemini-3.8-flash) | 11/12 | 6/6 | 3.88 s | $1.1899 |
| [Claude Haiku 5.5](https://openrouter.ai/anthropic/claude-haiku-5.5) | 10/12 | 6/6 | 0.97 s | $0.0659 |
| [Qwen4 35B A3B](https://openrouter.ai/qwen/qwen4-35b-a3b) | 9/12 | 6/6 | 2.06 s | $0.0461 |
| [Gemini 3.5 Flash Lite](https://openrouter.ai/google/gemini-3.5-flash-lite) | 9/12 | 6/6 | 1.13 s | $0.1222 |
| [GPT-4.1 Mini](https://openrouter.ai/openai/gpt-4.1-mini) | 9/12 | 6/6 | 1.20 s | $0.1410 |
| [Gemini Helium](https://openrouter.ai/google/gemini-helium) | 7/12 | 4/6 | 3.20 s | $4.0212 |

GPT-6.2 Sol tied Luna on these inputs and cost substantially more. Gemini Helium hit the output limit twice. OpenRouter returned HTTP 404 for Mistral 5 Nano and Mistral 5 Flash under the current routing restrictions. Those 12 attempts had no generation charges. Neither model received a quality score.

## Billing check

108 distinct [generation records](https://openrouter.ai/docs/api/api-reference/generations/get-generation) matched the streamed charges. The comparison cost **$0.043491444**. Key usage increased from $0.003405200 to $0.046896644. Tests stayed under the shared $2 budget. [OpenRouter’s key endpoint](https://openrouter.ai/docs/api/reference/limits) reported no hard key limit. No account settings changed.

## Inspect the evidence

The [individual rewrites](model-outputs.md) include each score, latency and charge. DeepSeek V4.1 Flash 1214 is now Spellcraft's default model, after the [vague-prompt test](vague-prompt-test.md) confirmed this result.
