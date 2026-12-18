# Hermes Desktop → GTK

Reference: official `NousResearch/hermes-agent`, `apps/desktop` (existing local
checkout at `~/.hermes/hermes-agent`). The supplied screenshots define the visual
direction; current upstream routes define the feature inventory. This document
tracks implementation, not a claim of feature parity.

## Constraints

- Preserve the Caduceus composer arrangement and attachment workflow.
- Keep classic Caduceus selectable; switching must preserve the active chat and draft.
- Native GTK widgets, localized in Russian, English and German.
- Cursor-safe testing: no global pointer or keyboard injection.
- Small commits; real functionality behind navigation entries.

## Implemented foundation

- Persisted `appearance.ui_style`: `hermes` / `classic`.
- Live interface selection in Appearance preferences.
- Scoped desktop navigation and transcript styling.
- Named navigation actions for new session, skills and tools.
- Per-instance pinned conversations via the session context menu.
- Markdown transcript export and assistant code preview, copy and save.
- Searchable command palette (Ctrl+K); Enter invokes first match, Escape closes.
- Existing chat streaming, tool/thinking details, approvals, model picker,
  attachments, session search and backend selection are shared by both shells.

## Native workflows added

- Full-width status strip, title menu, responsive sidebar, collapsible history,
  Shift-click pins, project folders, archive, message search and chat branches.
- Gateway grants, scoped RPC, revision-checked session edits and per-chat drafts.
- Scheduled jobs, templates, run history, inbox, platform settings, pairing and webhooks.
- Profiles, additional windows, agent activity, steer controls and process logs.
- Command center, usage charts, logs, maintenance actions and update checks.

The private GTK run in `scripts/test-desktop.sh` uses fixture data. The separate
ignored `disposable_gateway` test exercises session edits against an isolated
Hermes home. Neither test establishes full parity with the upstream app.

## Remaining work

- Finish the canonical chat protocol, approvals, clarifications, recovery,
  message editing, regeneration and keyboard navigation.
- Unified capabilities management, provider setup, memory and preferences.
- Right inspector, gateway artifacts, previews, file management, Git and terminal.
- Voice input/output, session import, starmap and contributed extension pages.
- Broader QA across languages, large sessions and backend types, then installation.

Before each backend feature, inspect the matching upstream route and shared API
contract, then compare it with the installed gateway. Account for unsupported
operations explicitly instead of displaying successful empty results.

## Display type

The earlier Desktop welcome screen used Collapse Bold from the Nous UI package
(see [the upstream change](https://github.com/NousResearch/hermes-agent/commit/23d976f8a6ef51ecb3b1b096686b24695e5d13f4)).
The GTK version spells **CADUCEUS** with that face and tightens the size for
narrow windows. The font stays outside the source tree. The app can read a
local copy from `$XDG_DATA_HOME/caduceus/fonts/Collapse-Bold.woff2`, the installed
Hermes checkout or the `CADUCEUS_DISPLAY_FONT` file. Machines without Collapse
use a serif fallback. Font registration lasts for the current process.
