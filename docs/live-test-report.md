# Spellcraft live test report

GPT-4.1 Mini processed 11 streamed OpenRouter requests for **$0.0027188**. Key usage rose from $0.0005292 to $0.0032480. The increase matched both the individual generation records and the calculated token charges. All requests returned HTTP 200 and completed the stream. Ten answers ended normally and one hit the output limit.

## Budget and method

The $2 ceiling applied to this test run. [OpenRouter's key endpoint](https://openrouter.ai/docs/api/reference/limits) returned no per-key or effective cap. The runner restricted request count, input size, maximum output tokens and [provider pricing](https://openrouter.ai/docs/guides/routing/provider-selection). It checked reported spend before each request. The run did not change the key settings or test rejection at $2.

Each case used a direct answer, a rewrite with Spellcraft’s current system instructions and an answer to that rewrite. The client used the OpenRouter API directly with temperature 0.2. It supplied no files, conversation history or app-specific context. One extra call repeated the first rewrite. After the initial 240-token cap cut off the growth answer, both growth answers used a 1,600-token cap. The truncated result was excluded from the quality comparison and counted in the charges.

## What changed

### 1. fix this its not working properly

**Spellcraft rewrite**

> Identify the issues causing the malfunction, fix the underlying problems, and verify that it works properly afterward.

Both answers asked for the missing code or problem description. The rewrite added a verification step but still left the object of the repair unspecified.

### 2. make it look nice more modern clean

**Spellcraft rewrite**

> Redesign the layout to be modern, clean, and visually appealing, focusing on simplicity, balanced spacing, and a cohesive color scheme. Ensure the design looks polished and up-to-date.

The rewrite translated “nice” into spacing, simplicity and color choices. Both answers still needed the source material. Assuming the user meant a layout could narrow the task incorrectly.

### 3. how do i get more people to use my app

**Spellcraft rewrite**

> Provide effective strategies to increase user adoption of my app, including marketing, user engagement, and retention techniques.

The raw answer covered product improvements and marketing. The revised answer grouped actions under acquisition, engagement and retention. Both were coherent but generic because the prompt supplied no audience, budget or product details.

These three pairs illustrate how clearer wording changes the response. They do not establish a general improvement in model quality.

## Charge reconciliation

Each distinct generation ID was matched to its [OpenRouter generation record](https://openrouter.ai/docs/api/api-reference/generations/get-generation). All [reported usage costs](https://openrouter.ai/docs/cookbook/administration/usage-accounting) matched the price of $0.40 per million input tokens and $1.60 per million output tokens.

| Case | Request | Input tokens | Output tokens | USD |
| --- | --- | ---: | ---: | ---: |
| 1 | Original answer | 13 | 21 | 0.0000388 |
| 1 | Spellcraft rewrite | 248 | 21 | 0.0001328 |
| 1 | Answer to rewrite | 27 | 68 | 0.0001196 |
| 2 | Original answer | 14 | 22 | 0.0000408 |
| 2 | Spellcraft rewrite | 249 | 38 | 0.0001604 |
| 2 | Answer to rewrite | 44 | 33 | 0.0000704 |
| 3 | Original answer, truncated | 17 | 240 | 0.0003908 |
| 3 | Original answer | 17 | 422 | 0.0006820 |
| 3 | Spellcraft rewrite | 252 | 22 | 0.0001360 |
| 3 | Answer to rewrite | 28 | 497 | 0.0008064 |
| 1 | Retry rewrite | 248 | 26 | 0.0001408 |
| **All** | **11 calls** | **1157** | **1410** | **0.0027188** |
