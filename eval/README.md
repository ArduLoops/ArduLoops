# Evals

Two suites check the assistant through the running app (`npm run dev`, a debug build). Both drive a real SITL and refuse to run while a vehicle that is not a simulator is linked.

| Suite | What it checks | Model | Cost |
| --- | --- | --- | --- |
| [`answers/`](answers/README.md) | The answer to a question: the tools it called, what the app and the simulator hold afterwards, the reply, the steps, tokens and cache. | The app's model | Tokens |
| [`tools/`](tools/README.md) | Each tool once, as a turn would call it: the shape of the result, its size to the model, float noise. | None | Free |
| [`logs/`](logs/README.md) | Every log tool on every log against a saved baseline, without the app. | None | Free |

Run the tool suite after a change to a tool; run the answer suite after a change to a skill, a tool description, the system prompt, or the model, and from time to time to watch quality.

```powershell
node eval/tools/run.mjs
```

```powershell
node eval/answers/run.mjs
```

`eval/logs.local.json` names logs on this computer that some cases read (`logs.local.example.json` shows the shape). It is not committed; a case whose log is not in it is skipped.
