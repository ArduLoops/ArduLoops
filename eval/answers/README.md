# Answer checks

Each case is a conversation sent through the running app: the system prompt it builds, the skills it preloads and loads, the model you set up, the real tools, a real SITL and real logs. A case passes on what the app and the simulator hold afterwards and on what the reply says, within limits on steps, tokens and reply length.

```powershell
node eval/answers/run.mjs
```

| Option | |
| --- | --- |
| `--area sitl,logs` | The cases of these files in `cases/`. |
| `--tag broad` | The cases with one of these tags. |
| `--only id,id` | These cases. |
| `--list` | List the cases that the other options select, and run nothing. |
| `--repeat n` | Each case n times. A model does not answer the same way twice: read a change as the pass rate over a few runs. |
| `--model id` | That model instead of the app's own choice. |
| `--save-baseline` | Keep this run's figures in `baseline.json` (cases not run keep theirs). |
| `--no-compare` | Do not compare with `baseline.json`. |
| `--judge` | Also grade each reply against the case's `reference`, 0 to 10; below 6 fails the case. With `JUDGE_MODEL` and `JUDGE_KEY` (or `OPENAI_API_KEY`, `JUDGE_URL` for another endpoint) an OpenAI-compatible model grades; without them the bridge grades with the app's own model (`POST /ai/judge`, debug builds), and its key stays in the app. It sends the question, the reply and the tool names. |
| `--out dir` | Write the results there; by default a new folder under the system temp folder. |

Each case writes its JSON (checks, skills, `skill_load` calls, calls answered with `not_run`, tool errors, every call with its size, usage, cost, reply). `summary.md` is the table and `summary.json` the figures per case.

## Quality over time

`baseline.json` holds the figures of an accepted run, per case: pass rate, steps, prompt tokens (thousands), share read from cache, output tokens, cost and reply length. Every run is compared with it, and a case is a regression when:

- it passes less often;
- its prompt grows by more than 30% (and 2k);
- it takes more than 2 more steps;
- its cache share falls by more than 20 points from 40% or more;
- its reply grows by more than 60% (and 300 characters).

The run exits with 1 on a failed case or a regression. After a change you accept, run with `--repeat 3 --save-baseline`, and commit `baseline.json` with the change. The figures belong to the model in `baseline.json`; compare a different model with `--no-compare`.

## Adding a case

Add an object to the file of its area in `cases/`, or a new file for a new area; the file name is the area. The runner checks every file before it starts: an unknown key, a repeated id or a bad pattern stops it. Keep each case to one question that a user would ask, with checks that a correct answer passes whatever its wording.

- `id`: unique across all files.
- `tags`: free words for `--tag`. `broad` marks a question outside one skill (concepts, arithmetic, code, troubleshooting, a question that needs clarifying, something off-topic); those keep the assistant good at everything, not only at what the skills cover.
- `skill`: the skill the case is about, when it is not the area.
- `lang`: `en` or `uk`, the app language sent with the message.
- `turns`: the user's messages, sent one after another in one chat.
- `setup.sitl` (`vehicle`, catalog `model`, `options`, `wipe`), or `setup.link: "none"`; `setup.view`: the screen context the composer sends; `setup.log`: a key of `eval/logs.local.json`.
- `approve`: approve the changes the assistant holds for confirmation (simulator only).
- `why`: what a correct answer is and why, for the person reading a failure.
- `reference`: the expected answer in a sentence or two, for `--judge`. Every case has one: the patterns check the shape, the judge checks that the answer is right.
- `expect`:
  - `skills`, `not_skills`: the chat's loaded skills at the end.
  - `tools`: each succeeded at least once; an inner list means any of them. A call that waits on a card (a wizard, a change awaiting approval) counts from its pending proposal, and such a turn needs no reply yet. `not_tools`.
  - `max_steps`: tool calls other than `skill_load` (0 allowed). `max_prompt_k`: prompt tokens, thousands. `max_reply_chars`. `max_usd`.
  - `reply`, `not_reply`: patterns (case-insensitive) the reply must or must not match.
  - `armed_once`: the vehicle was armed during the turn, by `arm`, by command 400 through `mav_command`, or as a `wait` saw it.
  - `sitl` (`vehicle`, `model_prefix`, `arg_includes`, `json_keys`), `state` (fields of `/state`, waited for up to `settle_s`), `params`, `mission` (`min_items`, `cmds`): read from the app after the turn.
