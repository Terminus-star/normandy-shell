# Routing jobs to Gemini 4 Argon / Gemini 3.8 Flash via Antigravity (`agy`)

Researched 2026-11-08. Primary sources only (Google AI Studio / Gemini API docs, DeepMind model cards, Antigravity docs). Every benchmark number is a vendor claim by Google. "Not confirmed" means I could not verify it from a primary page. Page text was read through the WebFetch tool, which summarises pages with a small model, so exact figures deserve a spot-check against the pages linked in Sources.

## 1. The two models

| | Gemini 4 Argon (`gemini-4-argon`) | Gemini 3.8 Flash (`gemini-3.8-flash`) |
|---|---|---|
| Positioning | Flagship reasoning model: complex software engineering, deep math/science, autonomous multi-step agents, long outputs [S1]. Model card adds legal/finance knowledge work, cybersecurity defence, deep visual understanding, multimodal document analysis [S3]. | "Most intelligent Flash model": long-horizon software engineering, agents, enterprise workflows at Flash speed and cost [S2]. Card: cost-effective, general-purpose, production-ready agents [S4]. |
| Context | 1,048,576 tokens, input and output combined [S1][S3] | 1,048,576 input tokens [S2]; card says "up to 1M" [S4] |
| Max output | 65,536 by default (sync); up to 1,048,576 with "long decode" [S1] | 65,536 [S2][S4] |
| Input modalities | Text, image, video, audio, PDF [S1] | Text, image, video, audio, PDF [S2] |
| Output | Text only. Image generation not supported [S1] | Text only. Image generation not supported [S2] |
| Tier | Premium: $2 in / $10 out per 1M tokens until 2026-11-30, then $4 / $20. Not on the API free tier [S5] | Cheap: $0.75 / $3.75 until 2026-12-31, then $1.50 / $7.50. API free tier exists [S5] |
| Thinking levels (API) | low / medium / high [S1] | low / medium / high; `minimal` is rejected with an error [S2] |
| Knowledge cutoff | March 2026 [S3] | March 2026, some domains only to Jan 2025 [S4] |
| Notable features | Computer use, function calling, structured outputs, search/Maps grounding, code execution, URL context; no explicit caching (implicit only) [S1] | Same plus explicit caching [S2] |
| Released | Card Oct 2026; model page updated Oct 2026 [S1][S3] | Card Sep 2026 [S4] |

Speed: neither source I read gives latency numbers. Flash is described as having "Flash-level speed" [S2]; the speed gap versus Argon is my inference from tier and price, not confirmed.

### Benchmark claims (vendor claims, Google's own tables)

Argon, from its model card [S3], compared with GPT-6 Astra, Claude Fable 5.1 and Claude Opus 5.5:
- Ahead of all listed: Vals Index 68.9%, Vals Finance Agent v2 65.4%, Harvey Legal Agent 19.6%, DeepSWE v1.1 77.9%, Vibe Code Bench 91.9%, LABBench 2 88.8%, long-context GraphWalks (BFS F1) 99.7% up to 128k and 84.2% for 256k to 1M, Chartography (chart reading) 71.6%, LVBench (video) 91.7%.
- Behind: Terminal-bench 4.0 57.4% (Opus 5.5 66.4%), FrontierSWE v2 55.0% (Astra 65.5%), PostTrainBench 45.3% (Opus 5.5 49.3%), Terminal-Bench Science 57.6% (Astra 68.1%), OSWorld-2.0 offline subset 69.2% (Astra 72.6%).

3.8 Flash, from its model card [S4], compared with Gemini 3.7 Flash, Claude Opus 5, Claude Sonnet 5 and GPT-5.6 (older rivals than the Argon table):
- Top among those listed: Terminal-bench 2.1 89.4%, CharXiv Reasoning 86.2%, LVBench 87.8%, Finance Agent v2 61.4%.
- Close: DeepSWE v1.1 73.7% (Opus 5 74.0%).
- Behind: Terminal-bench 4.0 19.1% (Opus 5 51.8%), OSWorld-2.0 59.0% (Opus 5 75.4%), GDPVal-AA Elo 1545 (Opus 5 1824).
- Caution: the Argon and Flash tables use different competitor sets, so the numbers are not directly comparable. The Argon card lists no Flash column. Where both models report the same benchmark, Argon's figures are higher: Terminal-bench 4.0 57.4% vs 19.1%, LVBench 91.7% vs 87.8%, LABBench 2 88.8% vs 86.2%, Finance Agent v2 65.4% vs 61.4%, OSWorld-2.0 69.2% vs 59.0%. The OSWorld pair may be different subsets, so treat it as indicative only.

### Known weaknesses (as stated by Google)
- Both cards: hallucinations, occasional slowness or timeouts [S3][S4].
- Flash: higher effort levels use more tokens [S4]. Weak on hard terminal/computer-use tasks relative to frontier rivals (see Terminal-bench 4.0 and OSWorld above) [S4].
- Argon: internal safety evals show multilingual safety 3.16pp worse and image-to-text safety 9.29pp worse than Gemini 3.1 Pro [S3]. Frontier Safety Framework thresholds for CBRN, cybersecurity and stealth could not be ruled out, with safeguards applied [S3]. Possible refusals or filtering on security work: my inference, not confirmed.
- Argon is behind Opus 5.5 on Terminal-bench 4.0 and on some agentic benchmarks (above) [S3].

## 2. Antigravity (`agy`)

### Model list and plan access [S6]
The Antigravity models page lists: Gemini 4 Argon, Gemini 3.8 / 3.7 / 3.6 Flash, Gemini 3.1 Pro, Claude Sonnet 5.5 and Opus 5.5 (Thinking), Claude Sonnet 4.6 and Opus 4.6 (Thinking), GPT-OSS 120B.
- That page shows Argon as "High only", which differs from your `agy models` output (low/medium/high for Argon). Either the docs lag the CLI or the list differs by version. Not confirmed; trust `agy models` for the slugs.
- Plan access: Free/Plus get 3.8 Flash, Claude 4.6 and GPT-OSS. Pro adds Argon and Claude 5.5 (non-trial Pro only for the 5.5 Claude models). Ultra has Argon and 5.5 but not the 4.6 Claude models. Claude Sonnet 4.6, Opus 4.6 and GPT-OSS 120B are removed on 2026-11-18 [S6]. So GPT-OSS disappears from your list in 10 days.
- Image generation inside Antigravity is done by a separate "Nano Banana 2" and is not user-selectable [S6]. Neither Argon nor 3.8 Flash generates images themselves.

### What low / medium / high means
The Antigravity models page calls it a "thinking level" to trade quick edits (low) against deeper multi-step reasoning (high); medium is not defined [S6]. The CLI flag `--effort low|medium|high` (the reference says low up to "max", depending on model) sets reasoning effort [S7][S8]. Mapping to a concrete token budget is not confirmed. In the API the same three names are "thinking levels" [S1][S2]. Thinking tokens bill as output on the API [S5], and the CLI JSON `usage` reports `thinking_tokens` [S8].

### Quotas [S9][S6][S10]
- Two pools in `/usage`: Gemini models, and Claude+GPT models. Each has a weekly limit and a five-hour limit [S6].
- Ultra: highest quota, five-hour refresh. Pro: high quota, five-hour refresh up to a weekly cap. Others: weekly-refreshing quota with no five-hour refresh. No numbers are published [S9].
- Consumption follows the agent's work, not the prompt count, so complex tasks burn more [S9].
- Pro/Ultra can buy AI credits for overage, with a per-model "Never/Always" setting; CLI setting `useG1Credits` [S9][S10]. Using credits could cost real money, so keep it off unless intended: my inference.
- No exact rate limits for the Gemini API models were found in what I read. Not confirmed.

### Headless / print mode [S8][S7]
- `agy -p "prompt"` (also `--print`, `--prompt`) runs one prompt and exits. The response goes to stdout; errors, progress and permission notices go to stderr. Uses cached credentials; unauthenticated headless runs exit with an auth error rather than hanging.
- `--output-format text|json|stream-json`. The JSON envelope has `conversation_id`, `status`, `response`, `error`, `duration_seconds`, `num_turns`, `usage` (input, output, thinking, cache_read, total tokens). Status values include SUCCESS, ERROR, CANCELED, INTERRUPTED.
- `--json-schema` takes a schema string, a `.json` file path, or a primitive type name; the parsed result lands in `structured_output` of the envelope [S8]. The reference page gives no more detail [S7].
- Stateless by default; `-c` / `--continue` or `--conversation <id>` resumes.
- `--input-format stream-json` (needs stream-json output) reads one JSON user message per line from stdin; only text blocks.
- `--model <slug>` (list with `agy models`), `--effort`, `--agent` (list with `agy agents`); an unknown model errors out, with no silent fallback.
- `--print-timeout` default `0s` means no limit; set one (the docs example uses `10m`).
- Permissions: there are no prompts in print mode. Actions needing approval are soft-denied (run continues, exit code 0, notice on stderr). So check stderr, or a "successful" run may have skipped writes or commands. `--dangerously-skip-permissions` approves everything; docs advise scoped `permissions.allow` rules (e.g. `command(git)`, `write_file(src/)`) in `~/.gemini/antigravity-cli/settings.json` instead.
- `--disable-slash-commands`, `--add-dir` (repeatable), `--sandbox`, `--log-file` also exist [S7].
- Third-party reports (not primary) say older `agy -p` hung without a pseudo-terminal (upstream issue #76). The official docs say unauthenticated runs now exit with an error. I did not verify the TTY issue against the current version.

### Modes [S11]
`--mode` accepts `accept-edits`, `auto`, `plan` (omit for `default`). Note `--permission-mode` is invalid.
- default: asks before file writes and terminal commands.
- accept-edits: auto-approves workspace file edits; still asks for commands.
- auto: approves workspace edits and runs commands in the terminal sandbox; safe reversible commands outside run automatically, irreversible ones ask. Needs the sandbox and a personal account, not business/enterprise; v1.3.5+ on Linux. In headless mode `--mode=auto` that cannot run prints a warning and continues in default mode.
- plan: read-only investigation, then outlines steps before writing code.
- Explicit allow/ask/deny rules and `--dangerously-skip-permissions` override modes.

### Agents and subagents [S12]
Custom agents are directories with `agent.md` (YAML frontmatter `name`, `description`, then instructions) under `~/.gemini/config/agents/<name>/` (global) or `.agents/agents/<name>/` (workspace). Select with `--agent` or `/agents`. The primary agent can spawn background subagents (states: running, done, error, killed), shown in the `/agents` panel.

### ACP server [S13]
`agy acp` starts an Agent Client Protocol server (JSON-RPC over stdin/stdout) that editors (Zed, JetBrains, Android Studio, Xcode, VS Code via guides) launch as a subprocess. It reuses cached credentials (`agy acp --login` to sign in). Flags: see `agy acp --help` (not listed on the page). It is meant for editor integration, so it is not the right path for Claude-driven batch jobs: my inference.

### Sandbox [S14]
Linux uses kernel namespaces (no networking; project folders read-write; `~/.ssh` and `.env` blocked); macOS uses Seatbelt; Windows uses AppContainer. CLI default is off (`enableTerminalSandbox: false`, `toolPermission: "request-review"`). Turn on with `agy --sandbox`, the setting, or `--mode=auto`. Sandboxed commands have no network access by default. Some Linux hosts or containers block unprivileged user namespaces, so the sandbox may be unavailable there. With `--sandbox`, v1.4.4+ has no effect if the sandbox is unavailable [S7], so verify it actually engaged before relying on it for isolation.

## 3. Job-routing table

Verdicts are for you (Claude Opus/Sonnet 5.5 as the driver) delegating to `agy -p --model <slug>`. "Source" says what the reason rests on. Where the docs give no direct job-to-model mapping, it is my inference from specs, price and vendor benchmarks, and no head-to-head tests were run.

| Job | Route to | Reason | Source |
|---|---|---|---|
| Large-context repo reading / "where is X used" across a big tree | Gemini 3.8 Flash (medium) first; Argon (high) if Flash answers are shaky | Both have 1M context; Flash is far cheaper. Argon claims a lead on long-context retrieval (GraphWalks 84.2% at 256k to 1M) [S3]; Flash has no published long-context figure | S1, S2, S3; routing is my inference |
| Long-document summarisation / PDF digestion | Gemini 3.8 Flash (low or medium) | Native PDF input, 1M context, 64K output, cheapest tier | S2; inference |
| Multi-document analysis with hard reasoning (legal, finance, science papers) | Argon (high) | Model card lists it for legal/finance/scientific analysis and shows leads on Harvey and Finance Agent | S3 (vendor claim) |
| UI/visual design critique from screenshots, mockup comparison | Argon (medium/high); Flash for simple "what's wrong in this screenshot" | Vision is listed as a strength; Chartography 71.6% and LVBench lead are vendor claims. Output is text only, so it can describe and critique but not produce images | S3, S1; inference |
| Image understanding / OCR / chart reading | Gemini 3.8 Flash | Multimodal input, CharXiv 86.2% claim, cheap | S2, S4 (vendor claim) |
| Video or audio understanding (transcribe or summarise a recording) | Flash for bulk; Argon for hard questions | Both accept video and audio; LVBench Argon 91.7% vs Flash 87.8% (vendor claims). Claude cannot take audio or video natively as far as I know: my inference | S1, S2, S3, S4 |
| Many parallel variants of a design (copy, layout options, CSS or colour alternatives) | Gemini 3.8 Flash, several `agy -p` runs in parallel | Cheap, fast and independent. Remember quota is shared across Gemini models and consumption scales with work | S5, S9; inference. Parallel-run behaviour is not confirmed |
| Generating actual images or mockups | Not these models | Neither generates images. Antigravity's separate Nano Banana 2 does image work but is not user-selectable | S1, S2, S6 |
| Quick mechanical refactors, renames, boilerplate | Gemini 3.8 Flash (low) | Low effort for speed; low cost | S6 (low = speed); inference |
| Web research with sources | Argon (medium) or Flash with search grounding | API docs list Google Search grounding and URL context for both. How `agy` exposes search is not confirmed. Always check citations: both cards admit hallucinations | S1, S2, S3 |
| First-pass code review of a diff | Gemini 3.8 Flash (high) as an extra pair of eyes | Cheap second opinion. DeepSWE is near the frontier (73.7% vs Opus 5 74.0%, vendor claim) | S4; inference |
| Deep adversarial code review, security review | Argon (high), but do not rely on it alone | Card claims CWE-bench 68.0% (tied top). Argon has the cyber safeguards caveat above, so refusals are possible | S3 |
| Math / science derivations, checking proofs | Argon (high) | RiemannBench and LABBench 2 leads (vendor claims) | S3 |
| Structured extraction (logs, tables, JSON from text) | Flash with `--json-schema` | Gives a machine-parsable `structured_output`. Validate it anyway | S8; inference |
| Read-only exploration or planning pass | Either, with `--mode=plan` | Plan mode is read-only investigation | S11 |

### Keep with Claude
- Anything that edits the user's working tree on the user's behalf and needs the CLAUDE.md rules (line-by-line traceability, one command per call, no writes outside the project). Headless `agy` has its own permission system and soft-denies silently; and `--dangerously-skip-permissions` bypasses review. Inference from S8 plus the user's rules.
- Terminal-heavy, long-horizon agentic work (Terminal-bench 4.0: Argon 57.4% and Flash 19.1% vs Opus 5.5 66.4%) [S3][S4]. Flash is clearly weak here by Google's own table.
- Final judgement and integration: cross-check any Gemini factual claim, citation or "tests pass" claim before trusting it.
- Tasks that need project context already in this conversation (cheaper than re-explaining to a stateless run).
- Anything touching secrets or private data: free-tier API data may be used by Google to improve products [S5]. Which backend the `agy` plan routes through is not confirmed.

## 4. Open questions / not confirmed
- Latency and tokens-per-second for either model.
- The Argon "High only" docs line versus your CLI showing low/medium/high.
- Numeric quotas for any Antigravity plan, and numeric API rate limits (rate-limits page not read).
- What `--effort max` means and which models support it.
- Whether `agy` can use web search or URL context in print mode.
- Behaviour of parallel `agy -p` runs against the five-hour limit.
- The Gemini 3.8 Flash evaluation methodology page (deepmind.com/models/evals-methodology/gemini-3-8-flash) was linked but not opened.
- Not opened: `antigravity.google/docs/cli/best-practices`, `/docs/permissions`, `/docs/settings`, `/docs/cli/commands/usage`.

## Sources (all read 2026-11-08)
- S1 Gemini 4 Argon model page: https://aistudio.google.com/docs/models/gemini-4-argon (redirect from https://ai.google.dev/gemini-api/docs/models/gemini-4-argon)
- S2 Gemini 3.8 Flash model page: https://aistudio.google.com/docs/models/gemini-3.8-flash (redirect from https://ai.google.dev/gemini-api/docs/models/gemini-3.8-flash)
- S3 DeepMind model card, Gemini 4 Argon: https://deepmind.google/models/model-cards/gemini-4-argon/
- S4 DeepMind model card, Gemini 3.8 Flash: https://deepmind.google/models/model-cards/gemini-3-8-flash/
- S5 Gemini API pricing: https://aistudio.google.com/docs/pricing (only the first 100,000 of 103,573 characters were read)
- S6 Antigravity models: https://antigravity.google/docs/models
- S7 Antigravity CLI reference: https://antigravity.google/docs/cli/reference
- S8 Antigravity headless mode: https://antigravity.google/docs/cli/headless
- S9 Antigravity plans: https://antigravity.google/docs/plans
- S10 Antigravity CLI credits: https://antigravity.google/docs/cli/credits
- S11 Antigravity execution modes: https://antigravity.google/docs/cli/modes
- S12 Antigravity agents: https://antigravity.google/docs/cli/commands/agents
- S13 Antigravity ACP: https://antigravity.google/docs/cli/acp
- S14 Antigravity terminal sandbox: https://antigravity.google/docs/sandbox
- S15 Antigravity CLI getting started: https://antigravity.google/docs/getting-started?tab=cli

Pages not read: none returned 403 or a paywall. Third-party sources (blogs, aggregators, GitHub issues) turned up by search were used only to find the primary pages, except the pseudo-terminal hang report noted as unverified in section 2.
