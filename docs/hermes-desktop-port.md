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

## Still to port / verify

- Shell: full-width status strip, session title menu, grouped
  history/projects, right-hand inspector, responsive proportions, empty state.
- Capabilities: unified skills/tools page and upstream management workflows.
- Messaging: platform connections, configuration and status.
- Artifacts: gateway file discovery, rich previews and file navigation.
- Cron: list, inspect, create, edit, enable/disable, run and delete jobs.
- Agents/profiles: management and scope-aware backend operations.
- Voice input/output and playback controls.
- Settings: remaining provider/auth, memory and desktop preferences.
- Current upstream additional routes: session import, command center, inbox,
  webhooks, starmap and contributed extension pages.
- Native equivalents for desktop integrations: update/install workflows,
  filesystem/git capabilities and window shortcuts.
- Live verification of both shells, language changes, keyboard navigation,
  narrow windows, light/dark themes and large conversations.

Before each backend feature, inspect the matching upstream route and shared API
contract, then compare it with the installed gateway. Account for unsupported
operations explicitly instead of displaying successful empty results.
