# Tool checks

Every assistant tool, run once against SITL as a turn would call it, with no model. It needs the debug bridge (`npm run dev`), which serves `GET /ai/tools` and `POST /ai/tool`. It starts its own SITL copter and stops it at the end.

```powershell
node eval/tools/run.mjs
```

`--only name,name` runs the cases of those tools. The results are in `results.json` under the system temp folder (`--out dir` for another).

Each case in `cases.json` runs one tool and checks:

- the result is not an error, unless `may_fail` (then the shape checks are skipped when it fails) or `expect_error`;
- the `has` paths are in it (`a.b.0`, `-1` from the end, `list[key=value]` for the matching rows) and the `contains` strings;
- what the model reads is at most `max_bytes` (default 10000);
- no f32 noise such as `0.0010000000474974513` and no number with more than 8 decimals.

`save` keeps a value for later cases as `{{name}}`. `decide` approves or rejects the card the tool held. `wait_ready` first waits until the EKF uses GPS. The log cases read `copter_flight` from `eval/logs.local.json` when it is there, because each run downloads a new SITL log.

The cases run in order, in one chat. Every declared tool needs a case: the runner lists any that has none, and `agent/tests.rs` fails on it.

On Windows the simulator exits when its SERIAL0 link closes (ArduPilot's Cygwin build), so `disconnect` stops it and the `connect` case expects a refusal.
