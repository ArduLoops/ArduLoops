# ArduLoops agent instructions

Standing conventions are in `.cursor/rules/`. Follow the rule file. Do not copy it back into this document.

- `.cursor/rules/localization.mdc` — English source phrases and Ukrainian translations for UI text; assistant starters in `src/i18n/starters.ts` and `uk_starters.ts`; mission commands in `src/lib/missionCommands.json` and `uk_mission.ts`; the rover screens in `uk_rover.ts`; SITL physics in `src/lib/sitlCatalog.json` and `uk_sitl.ts`.
- `.cursor/rules/dev-server.mdc` — start and check the web app and the MAVLink bridge.
- `.cursor/rules/database.mdc` — catalog migrations.
- `.cursor/rules/vehicle.mdc` — what may be sent to a real vehicle, and what counts as a check.
- `.cursor/rules/instruction-maintainer.mdc` — how to edit skills and tool descriptions. ArduLoops skills state what a result means and do not assign a procedure.
- `.cursor/rules/release-notes.mdc` — GitHub release notes (key changes only, ASD-STE100) and the release post in English and Ukrainian (`release/news/`): the Telegram post and the app's "What's new" window.
- `.cursor/rules/ui-windows.mdc` — floating windows use the shared `FloatWindow` module.
- `.cursor/rules/styles.mdc` — CSS next to its component, cascade layers, colour and stacking tokens.
- Upstream synchronization: run `node scripts/check-upstream.mjs` (or `npm run check:upstream`) to inspect or update synchronization status against tracked upstream projects and components. Updating baseline records in that script marks a completed synchronization.
