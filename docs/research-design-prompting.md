# Research: prompting an LLM for N genuinely different UI designs

Researched 2026-11-08. Read-only web research. Pages were fetched through a summarising fetch tool, so details are second-hand
excerpts of the pages, not a verbatim read. Anything I could not verify is marked "not confirmed".

## 1. Source A: Lenny's Newsletter, "How to turn your AI into a world-class designer"

URL: https://www.lennysnewsletter.com/p/how-to-turn-your-ai-into-a-world (loaded as given, no redirect needed).
Author per the page: Anshu Chimala (described as former Apple UI/UX and AI lead). Guest post, dated 1 Sep 2026.

### What I could and could not read
- Readable: the intro and all free techniques, up to and including the heading of Technique 7 ("Remove AI tells").
- Not readable: the body of Technique 7 and everything after it. The page shows a "paid subscribers" notice at that point.
  I did not try to get around it. So the full list of "AI tells" is **not confirmed**.

### The method (own words)
The post adapts the Double Diamond (Discover, Define, Deliver) to a coding agent.

Discover
- **Seed string.** Have the agent generate a long random alphanumeric string with a shell script, then derive colours, layout
  and typography from it, and not display the string. The claim is that asking the model to "be random" fails because it
  only predicts likely tokens, so it falls back on familiar patterns.
- **Ambitious, vivid prompts.** Name an outside inspiration (a video game, an isometric city, a deliberately asymmetric
  layout) and say how it should shape the result.
- **Ideation loop.** (1) Ask for many broad ideas. (2) React to favourites with specific taste notes and ask for refinement.
  (3) Ask for a concise build prompt for a first proof of concept. Keep failed prompts to retry on newer models.

Define
- **Critic loop.** The coding agent builds, screenshots the result, and sends *only the image* (no code, no history) to a fresh,
  stronger "design critic" model. The critic names the aesthetic, imagines how a top studio would do it, lists the biggest gaps,
  and scores /10. Repeat with the same critic prompt until the score is 9 or more. Tips given: concrete criteria (e.g. rank
  against reference designs), references as a moodboard not a target to copy, cap the iterations and watch for convergence,
  big model as critic and cheaper model as implementer.
- Image and video generation for assets (agent image tools, separate API keys with spend limits, aggregator for video,
  chroma-keyed looping clips, keyframe interpolation). Not relevant to a first SDDM pass.

Deliver
- **Cut elements.** AI adds and rarely removes. Strip decorative glows, gradients, extra labels and custom widgets that are worse
  than native ones.
- Technique 7 "Remove AI tells": paywalled, not confirmed.

## 2. Source B: Sakana AI, "SSoT"

URL: https://pub.sakana.ai/ssot/ (blog page). It says SSoT is **String Seed of Thought**.
- Paper: "String Seed of Thought: Prompting LLMs for Distribution-Faithful and Diverse Generation", Kou Misaki and Takuya Akiba
  (Sakana AI). arXiv 2510.21150: https://arxiv.org/abs/2510.21150 . v1 24 Oct 2025, v3 5 Feb 2026. Accepted to ICLR 2026
  (per the arXiv page). OpenReview: https://openreview.net/forum?id=luXtbX1lVK
- Code: **no code repository linked** from the blog page, the arXiv abstract page, or the paper HTML as I saw it. SSoT is
  a prompt-only method, so the prompt in the paper is the "code". A repo is **not confirmed to exist**. I read the first
  ~100k of the paper HTML's ~184k characters (https://arxiv.org/html/2510.21150v3); the rest (probably appendices) I did not read.
  The PDF could not be text-extracted by my tool.

### How it works (own words)
- Pure prompting, no training and no external tools. The model is told to (1) write a random-looking string inside
  `<random_string>` tags, (2) inside `<thinking>` tags, turn that string into decisions by simple arithmetic, (3) give the final
  result in `<answer>` tags.
- Why: an LLM sampling "a random choice" directly collapses to its favourite answer. A long self-generated string carries entropy
  that varies from sample to sample; deterministic arithmetic on it then maps that variation onto choices.
- Two strategies the models themselves tended to use (found by the authors reading chains of thought):
  - **Sum-Mod**: add up the character codes, take the remainder mod the number of options (the paper found it used for equal-probability choices).
  - **Rolling hash**: polynomial hash mod n, used when options need unequal probabilities.
- For open-ended generation (the paper calls it Diversity-Aware Generation, tested on NoveltyBench), the prompt asks for one
  unique, diverse answer. Models usually made one choice from a list; for creative tasks they split the task into components
  (setting, character traits, conflict, moral) and used different parts of the string for each, so different strings give
  different combinations (blog page).
- Results (as reported): on NoveltyBench with k = 8 samples per prompt, highest "Distinct" (number of functionally different
  answers) overall; "Utility" (diversity times quality) improves over baseline, but some categories were still led by paraphrasing or
  higher temperature (blog page). Exact tables I could not reliably read: **not confirmed**. Baselines: plain prompt, paraphrased
  prompts, temperature 0.8 and 1.0.
- Limits stated in the paper: works best on capable/reasoning models; small models (below roughly 8B) may fail to carry out
  the mapping; a model that only uses the first character of the string stays biased (paper suggests steering to a rolling hash);
  not meant for single-correct-answer tasks (arXiv HTML).
- Important caveat for our use: the paper tests *diversity across independent samples of one prompt*. Each sample gets its own
  fresh string. It was tested on text answers, not on UI design, so use on design is an extrapolation (my own).

## 3. Recipe: N genuinely different UI designs for one brief

Legend: **[A]** from Lenny/Chimala post, **[B]** from SSoT paper/blog, **[Me]** my own suggestion (not from either source).

### Step 0: Do not ask one call for N designs
**[B]** SSoT's mechanism gives each *independent* sample its own string. **[Me]** So run N separate model calls (or N separate
subagents) with the same brief, each call producing exactly ONE design. Asking for "5 different designs" in one reply tends to
produce 5 minor variants of the same idea (my expectation, not tested by either source).

### Step 1: Structure the prompt
1. **[Me]** Fixed section: the brief, hard constraints (SDDM theme in QML, Qt version, resolution, files to emit, keep
   username/password/session/power controls working), and the Mass Effect inspiration. Same in every call.
2. **[A]** Vivid inspiration, with how it should shape the output (not just "Mass Effect style").
3. **[B]** SSoT block: generate a string, derive the design decisions from it, one unique answer.
4. **[Me]** Decision axes list (see below), so the arithmetic maps onto concrete choices.
5. **[B]** Required tags for output; **[Me]** plus a short design rationale.

### Step 2: Inject randomness
- **[B]** The model writes its own random string in the call (no external RNG), then uses Sum-Mod (equal choices) to pick a
  value on each axis. Use different segments of the string for different axes (as in the paper's story-component example).
- **[A]** Alternative: a shell script generates the string and the agent derives direction from it, hiding the string.
- **[Me]** Better still for a coding agent that has a shell: pass a different externally generated string per run
  (e.g. `head -c 24 /dev/urandom | base64`) and tell the model to apply Sum-Mod. Caveat: the paper's baselines included
  "external random strings", and I did not read how they fared. So this is **not confirmed** as better or worse than a self-made string.
- **[Me]** Axes to enumerate (each with 6-10 options): faction/visual language (Alliance, Citadel Council, Normandy CIC,
  Omega, Geth, Prothean, Reaper, Quarian, Cerberus); layout (centred card, left rail, radial/Mass-Relay ring, full-width
  holo-table, split screen, galaxy-map background); palette family; type treatment; motion idea; background asset idea;
  login-form form (omni-tool arc, terminal, dossier card, console panel). Number of axes x options gives a big space
  so N=5 to 8 samples rarely collide.
- **[Me]** Ban the usual default (e.g. "do not use plain cyan-on-black hex grid unless the string selects it"), since models gravitate there.

### Step 3: Pick and score between candidates
- **[A]** Render each candidate, screenshot it, and send only the image to a separate critic model with a fixed prompt:
  name the aesthetic, say how a top studio would do it, list the biggest gaps, score /10.
- **[A]** Use the same critic prompt for all candidates; stronger model as critic; moodboard references not copy targets.
- **[B]** Measure diversity the way NoveltyBench does in spirit: count how many of the N are functionally distinct. **[Me]** Do it
  by having a critic (or you) cluster screenshots into "same layout/palette idea or different"; drop duplicates before scoring.
- **[Me]** Add a rubric with your own checks: legibility of the password field, contrast, works at 1080p and 4K, no
  non-working widgets, faithful to Mass Effect without copying official logos/art (licensing is your call), SDDM-feasibility
  of the QML (no unsupported imports). Mark pass/fail on feasibility first, then score taste.
- **[A]** Then do the refinement loop on the top 1 to 2 only, with a cap on iterations, then "cut elements".

### Step 4: What to ask the model to output
**[B]** tags; **[Me]** content:
```
<random_string>…</random_string>
<thinking> axis -> arithmetic -> chosen option, one line each </thinking>
<answer>
  design name, 2-sentence concept, chosen axis values,
  palette (hex), fonts, then the code files
</answer>
```
Keep `<thinking>` short and have the harness discard it before building. **[Me]** Log string plus choices so any design is reproducible.

### Ready-to-use prompt template (one call = one design) [Me, built on A and B]
```
ROLE: You are a senior UI designer and Qt/QML developer.

BRIEF: {brief}. Target: SDDM theme, Qt {qt_version}, {resolution}. Must keep: username,
password, session picker, power menu working. Output files: {file_list}.

INSPIRATION: {franchise}. Do not only recolour a generic sci-fi UI. Let the chosen
faction and layout below drive structure, shapes, motion and typography, not just colours.

YOU MUST PRODUCE EXACTLY ONE UNIQUE AND DIVERSE DESIGN. Other copies of you are
producing other designs from this same brief; yours must differ in structure, not only in colour.

PROCEDURE
1. Between <random_string> tags write a random string of at least 32 mixed letters
   and digits. Do not reuse patterns you have used before. [optionally: use this one: {seed}]
2. Between <thinking> tags, for each axis below take a different segment of the string,
   sum its character codes (A=65, a=97, 0=48 ...), take the sum modulo the number of options,
   and pick that option (0-indexed). Show one line per axis: segment, sum, mod, pick.
   If the combination looks like your usual default, keep it anyway.
3. Between <answer> tags give: name; 2-sentence concept explaining how the picks fit
   together; palette (hex); fonts (installed or freely licensed only); then the full code.

AXES
 A. Visual language (0 Alliance military, 1 Citadel Council, 2 Normandy CIC, 3 Omega grit,
    4 Geth, 5 Prothean, 6 Quarian, 7 Reaper)
 B. Layout (0 centred card, 1 left rail, 2 radial/Mass-Relay ring, 3 galaxy-map backdrop with
    floating form, 4 holo-table, 5 split screen)
 C. Login control style (0 omni-tool arc, 1 terminal prompt, 2 dossier card, 3 console panel)
 D. Motion (0 slow scanline, 1 orbiting rings, 2 glitch-in, 3 parallax stars, 4 static)
 E. Palette (0 Alliance blue/white, 1 Citadel gold/white, 2 Omega red/black, 3 Geth blue/grey,
    4 Prothean amber/teal, 5 Reaper red/black, 6 Quarian violet/orange)

CONSTRAINTS: remove anything decorative that does not serve legibility (no stray glows,
extra labels, or fake widgets). No official logos or copied artwork. Output must be QML
that SDDM can load.
```
Harness side **[Me]**: run it N times, render each, screenshot, send *only* screenshots to the critic, collect scores.

### Critic prompt template [A structure, wording Me]
```
You see one screenshot of a login screen designed in a Mass Effect style. You have not seen
any code. 1) Name the aesthetic. 2) Describe how a top studio would execute it.
3) List the 3 biggest gaps. 4) Is it legible: can a user find the password field in 2 seconds?
5) Score 1-10. Be strict; 9 means shippable. Reply as JSON: {aesthetic, gaps[], legible, score}.
```

## 4. Worked example: "Mass Effect-style SDDM login screen", N = 5

Illustrative only: I did not run a model. The string and the arithmetic here are mine.
Run 1 string: `k7Qz9Lx2` + `TmP4vB8e` + `Rw3Yd6Nc` (segments of 8 characters). Option counts: A 8, B 6, C 4, D 5, E 7.

Sum-Mod for axis A on `k7Qz9Lx2`: k=107, 7=55, Q=81, z=122, 9=57, L=76, x=120, 2=50, total 668. 668 mod 8 = 4 -> **Geth**.
Axis B on `TmP4vB8e`: T=84, m=109, P=80, 4=52, v=118, B=66, 8=56, e=101, total 666. 666 mod 6 = 0 -> **centred card**.
Axis C on `Rw3Yd6Nc`: R=82, w=119, 3=51, Y=89, d=100, 6=54, N=78, c=99, total 672. 672 mod 4 = 0 -> **omni-tool arc**.
(Axes D and E would take further segments; say D=3 parallax stars, E=3 Geth blue/grey.)

Resulting concept: a Geth-flavoured centred card: a grey/blue single-eye-style ring with the login fields on an
omni-tool-style arc, with a subtle star parallax behind. Other runs with other strings might yield e.g. Omega + left rail +
terminal prompt, or Citadel + holo-table + dossier card, which are structurally different.

Pipeline: 5 runs -> 5 QML themes -> render each in `sddm-greeter --test-mode` (**[Me]**, check your own SDDM version) ->
screenshots -> critic scores -> cluster for duplicates -> keep best 1 to 2 -> refine loop (cap 3 rounds) -> cut-elements pass.

## 5. Cautions
- Both sources are about *diversity and taste*, not about code correctness. Always run the feasibility check yourself.
- SSoT was validated on text tasks with strong reasoning models. Gains on UI design are **not confirmed**. Treat the
  string trick as a cheap addition, and judge by whether your 5 screenshots really look different.
- A model may "describe" the arithmetic and not do it properly (the paper notes small models fail at it). Check the
  shown sums yourself on a couple of runs.
- Paywall: Technique 7 of the Lenny post was not read.

## Sources
- Lenny's Newsletter, Chimala, "How to turn your AI into a world-class designer": https://www.lennysnewsletter.com/p/how-to-turn-your-ai-into-a-world
- Sakana AI blog, SSoT: https://pub.sakana.ai/ssot/
- arXiv abstract, 2510.21150: https://arxiv.org/abs/2510.21150
- arXiv HTML v3 (first ~100k of ~184k characters read): https://arxiv.org/html/2510.21150v3
- arXiv PDF (text not extractable by my tool): https://arxiv.org/pdf/2510.21150
- OpenReview (listed by Sakana page; not opened): https://openreview.net/forum?id=luXtbX1lVK
- NoveltyBench (listed by Sakana page; not opened): https://novelty-bench.github.io/
