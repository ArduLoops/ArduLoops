# Log analysis regression check

Runs every log tool on every log and compares the results with a saved baseline. Use it before a release and after a change to `src-tauri/src/dflog/`.

The tools are `audit`, `filter_review`, `pid_review` (roll, pitch, yaw), `magfit` (compass 1, motor compensation by current) and `motor_balance`. The dump is the ignored Rust test `dflog::corpus_dump::log_corpus_dump` in `src-tauri/src/dflog/corpus.rs`. It needs no model, no simulator and no bridge.

```powershell
node eval/logs/run.mjs check
```

`check` builds this tree, dumps every log to `eval/logs/out.local/current/`, and writes the differences to `eval/logs/out.local/report.txt`. `--no-dump` compares the last dump again.

## Corpus

- The SITL test logs in `src-tauri/src/dflog/testdata/sitl/`. Each has one known fault (see its `README.md`).
- The folders in `eval/logs/corpus.local.json`, a label and a folder each (`corpus.local.example.json` shows the shape). Every `.bin` under a folder is read. The file is not committed.

## Baselines

| Part | Folder | Committed |
| --- | --- | --- |
| SITL logs | `eval/logs/baseline/` | Yes |
| Local logs | `eval/logs/baseline.local/` | No: those logs hold positions, board serial numbers and parameters |

A baseline is the dump of the last accepted version. Save it after a release, or after you accept the differences of a change:

```powershell
node eval/logs/run.mjs baseline
```

`--ref TAG` dumps an older version instead. It makes a temporary worktree at the tag, adds `corpus.rs` to it, builds it and removes it (`--keep` keeps it for a second run).

## Reading the report

For each tool: how many logs changed, then

- `PANIC`: the tool panicked on that log.
- `BROKE`: the tool gave a result in the baseline and an error now. `FIXED` is the other way.
- `+` and `-`: audit issues that appeared or went away, with numbers masked, and the logs.
- Each changed path, how many logs it changed in, and three examples.

Every difference must come from a change that meant it. Anything else is a regression.
