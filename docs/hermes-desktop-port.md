# Hermes Desktop → GTK

Source reference: official `NousResearch/hermes-agent`, `apps/desktop`, at
revision `a6d60eda2a`. This pin identifies the source used for comparison, not
a live-gateway test result. Caduceus is a GTK implementation of these
workflows, not an Electron wrapper or a claim of full parity.

## Implemented

| Area | Native workflow |
| --- | --- |
| Chat | Desktop and Classic shells share the original composer, attachments, drafts, model picker, streaming, thinking, tools, approvals and clarification cards. |
| Navigation | Full-width status strip, responsive sidebars, workspace/project grouping, Ctrl+K, a loaded-message outline, archive, search, pins and history. |
| Sessions | Codex/Claude/JSON imports with preview, durable row history, branches and revision-checked edits. |
| Operations | Scheduled jobs, templates, run history, inbox, platform settings, pairing, webhooks, profiles, agents, logs, metrics and update checks. |
| Spotlight | Seven presets in both themes; Ctrl+, or the leading icon opens the chooser and native design editor. Three-state local preview, named preset copies, rename/reset/delete, and TOML import/export; Apply changes the existing window without discarding the draft. |
| Artifacts | Searchable, type-filtered index of saved replies on the active profile; gateway-authenticated text and raster preview, safe links, source chat, and bounded export. Text/HTML/SVG sources generated in a chat are also available as versioned previews in the inspector. |
| Capabilities | Native Skills, Toolsets, Connectors and Plugins views. Skill source/lock/enable, available toolset settings, MCP add/test/enable/remove, and agent plugin toggles via canonical keys. |
| Inspector | Toggleable right rail with model/context, recent operations, workspace files, Git changes, voice and exports. Local/SSH directories are browsable only when the gateway profile still matches the session's terminal backend. Git status/diff is read-only and requires a host-local workspace. |
| Voice | Explicit PipeWire recording, profile-scoped transcription, review then insert into the original draft, and GTK playback controls for synthesized replies. No automatic recording or submission. |
| Star map | Interactive GTK graph, time filter and searchable accessible list of skills/memories, with scoped detail, edit and delete. |

### Recent Desktop additions

- **Composer input history:** `Up` / `Down` arrows in an empty message box step through settled user messages in the active chat while preserving any typed draft snapshot.
- **Chat text scaling:** `Ctrl++` / `Ctrl+-` / `Ctrl+0` (and command palette actions) adjust chat and code font sizes within Preferences bounds with a brief size toast.
- **Live task checklist:** Hermes `todo_list` / `todo` tool events, `todo.updated` frames, and `todo_state` snapshots render as a plain-text collapsible checklist above the composer and as compact progress pills (`done/total`) on sidebar chat rows.
- **Sidebar view options and color tags:** Desktop sidebar exposes compact, comfortable, and detailed row densities, per-group sort order (recent, created, status, title), and per-session color tags in the chat context menu.
- **Status bar visibility and layout:** The Desktop status bar can be toggled from the command palette or Preferences (`show_statusbar`), and right-clicking it lets you show/hide individual items or reset the layout (`statusbar_hidden_items`).
- **Chat font family:** Preferences → Typography lets you set a custom chat font family or stack with safe CSS quoting and fallback (`chat_font`).
- **Collapsible model picker providers:** Clicking a provider heading in the model picker folds or unfolds its models (`collapsed_providers`), automatically expanding matches during search.
- **Copy last reply:** The command palette offers **Copy last reply** whenever the active chat has a settled non-empty assistant response.
- **Spotlight history and compaction status:** Spotlight supports `Up` / `Down` sent-message history browsing in an empty input while preserving drafts, and displays localized context compaction status in its status strip.
- **Unified session status dots and unread management:** Sidebar dots resolve priority across pending prompts (`needs-input`), live generation (`running`), and finished/server unread states (`unread`); **Mark all read** clears unread chats from the list options menu or command palette, and the sidebar toggle button reflects the non-cron unread count.
- **User message bubble transparency:** Preferences → Style lets you adjust your own message bubble fill transparency (`user_bubble_transparency`, 0–100%).
- **Copy last reply shortcut:** Press `Ctrl+Shift+C` (`Strg+Umschalt+C` in German) in an open chat to copy the latest settled assistant reply, documented in `F1` keyboard shortcuts.
- **Chat text direction:** Preferences → Typography lets you choose `auto`, `ltr`, or `rtl` prose direction (`text_direction`) for main chat, composer, and Spotlight while keeping fenced code blocks isolated LTR.
- **Composer input sanitization:** Leaked terminal bracketed-paste markers (`\x1b[200~`, `^[[201~`, boundary-anchored `[200~`/`00~`/`01~`) and repeated trailing `~[[e` artifacts are stripped on submit in both main chat and Spotlight.
- **Live draft titles:** Before a new chat is sent, the header derives a compact title from the first meaningful line of the draft (stripping leading slash-command tokens and truncating cleanly on UTF-8 word boundaries).
- **Settings shortcut and palette actions:** Press `Ctrl+,` (`Strg+,` in German) to open Settings from the main window, and use the command palette to refresh the chat list, toggle the inspector, or open a new window.
- **Compact display paths:** Inspector and sidebar tooltips collapse explicit or inferred home directory prefixes (`/home/<user>`, `/Users/<user>`, `<Drive>:/Users/<user>`) to `~` for display only while preserving raw paths underneath.
- **Structured error surfaces:** `message.complete` and `error` events parse optional Hermes `error_surface` descriptors into concise localized EN/RU/DE messages (OAuth/API key auth, rate limits with reset clock, billing, context overflow, model not found, read-only/workspace/disk failures), falling back to legacy error text when absent.
- **Keep awake:** Native GTK `SUSPEND` inhibition (`keep_awake`: `off`, `while-working`, `always`) prevents system sleep during long agent runs.
- **Desktop notifications:** Optional `gio::Notification` alerts for approvals/clarifications (when unfocused or for another chat) and completed/failed replies (when unfocused), without exposing tool arguments, outputs, or secrets.
- **Reasoning disclosure and timestamps:** Preferences allow expanding thinking blocks by default (`expand_thinking`) and displaying localized message timestamps with exact hover tooltips (`show_timestamps`).
- **Context compaction status:** `compacting`/`compressing` and `compacted`/`ready` status updates drive the activity spinner and optional completion notice, with a **Compact context** action in the command palette.

## QA and safety

`cargo test --locked` exercises parsers, scope and protocol invariants. Run
`bash scripts/test-desktop.sh` for the integrated `desktop_workflows` suite.
It starts a private Wayland compositor, D-Bus session and XDG directories.
The integrated suite uses a synthetic loopback HTTP server, mocked RPC
responses and a synthetic audio fixture. The default checks do not inject
global input, record the physical microphone, or use live accounts.

The ignored `disposable_gateway` integration test is separate and opt-in.
It requires an isolated Hermes installation, a throwaway Hermes home and an
explicit loopback port. It is **not read-only**: it creates and imports
fixture sessions, edits, branches, rewinds and deletes them, and writes a
fixture artifact. Do not run it against personal or production data.
Neither the source pin nor the default fixture checks are evidence of a
current real-gateway pass.

The app never interprets a gateway file path as an app-local file. External
links are opened only on explicit request; HTML/SVG/code previews use source
text rather than executing untrusted content. Changes are pinned to the
gateway connection and profile from which the view was opened.

### Scoped GTK checks

From the repository root, replace `SELECTOR` with one name from the table.
Run each selector in a separate invocation, so it gets its own GTK process.
For a quick code UI check, run the first four selectors with their listed modes.

Ordinary:

```sh
bash scripts/test-desktop.sh cargo test --locked SELECTOR -- --ignored --test-threads=1
```

Accessibility:

```sh
bash scripts/test-desktop.sh env GTK_A11Y=test cargo test --locked SELECTOR -- --ignored --test-threads=1
```

The wrapper sets `GTK_A11Y=none`. Put `env GTK_A11Y=test` **after** the
wrapper path, as shown, to enable GTK's test accessibility context inside
the private session.

| Check | Cargo selector | Mode |
| --- | --- | --- |
| Find in code, including horizontal reveal | `markdown_code_find_workflows` | Ordinary |
| Markdown tables, Find, Spotlight and import preview | `markdown_table_workflows` | Ordinary |
| Code wrapping and its toggle state | `code_wrap_workflows` | Accessibility |
| Long-code disclosure and Find skipping hidden lines | `code_fold_workflows` | Accessibility |
| Start-of-loaded marker and reading position | `loaded_start_workflows` | Ordinary |
| Loaded message outline, row navigation and focus | `chat_outline_workflows` | Ordinary |
| Draft notice while connecting or offline | `composer_connection_workflows` | Ordinary |
| Warning before closing a main window with drafts | `draft_close_workflows` | Ordinary |
| Focusing the message box from the command palette | `composer_focus_workflows` | Accessibility |
| Local file drops, multi-file chooser and attachment feedback | `attachment_feedback_workflows` | Ordinary |
| Confirming or canceling removal of all draft attachments | `attachment_clear_workflows` | Ordinary |
| Attachment-chip names and removal | `attachment_chip_workflows` | Accessibility |
| Composer menu labels across locale changes | `composer_menu_localization_workflows` | Ordinary |
| Model picker selection readout | `model_picker_selection_workflows` | Accessibility |

These opt-in checks are not selected by the wrapper's default
`desktop_workflows` invocation or by `scripts/coverage.sh`.
They are not substitutes for the integrated suite or an overall coverage run.

## Transcript ownership and message actions

Hermes can store its background process reports as model-facing user turns.
Caduceus displays the gateway’s typed notices as separate, plain-text cards
in Desktop, Classic and Spotlight. Untyped historical process reports need the
complete gateway envelope, real process ID shape and exact provenance footer;
a quoted headline, standalone footer or ordinary foreign transcript is not
machine provenance. A byte-for-byte pasted old envelope with no author metadata
cannot be distinguished on the old wire. This rule affects presentation, not
permissions or tool execution. Opening details does not run code or follow URLs.

Settled user and assistant text can be copied without reasoning, logs or metadata.
Message-level branching requires a positive durable row ID and a gateway with
revision-checked mutations. It includes the selected message in a new child and
does not edit, replay or resubmit the parent. Synthetic notices and streaming
messages are never branch targets.

## Compact chat and history selection

The original native composer serves both shells. During a response an explicit
Stop coexists with a text correction: the correction and slash-command protocols
have no file argument, so unsent files stay with the chat draft. At most two file
chips appear initially; a counted disclosure reaches every attachment. If
there is text or an attachment in the draft, a note in the composer
distinguishes connecting from offline and says the draft stays here. This
describes the open draft, not disk persistence or automatic delivery.

The desktop sidebar filters the current list and keeps cross-history search
separate. Its per-chat menu is reachable with Menu/Shift+F10 or the labeled row
button. The current embedded page is marked.

At compact widths only one drawer covers chat. Header and footer overflow menus
invoke the same actions as the wide controls. The private GTK suite checks
mapped send/input/attachment bounds at 410, 550, 768 and 1100 logical pixels
with long non-Latin filenames and repeats the narrow layout after resizing.

Opening a saved chat is a cancellable foreground read, not a send. Its local
selection token never goes on the wire. Cancel, cached selection, a later
history request, or disconnect prevents a late result from replacing the
foreground conversation; the previous draft remains associated with its chat.
Legacy gateways returning `inflight` can restore a partial response, error
and corrections. Committed display text wins over related model-only snapshots.
This does not implement full canonical owner-event replay or queued-turn recovery.

### Closing a window with drafts

A normal close of a main window in Desktop or Classic warns if any draft
in that window, including one in a different chat, has unsent text or staged
attachments. The localized dialog shows only the count: these drafts are
kept in memory. **Cancel** or Escape keeps the window open; **Close window**
closes only this window, without saving or sending a draft. If the drafts
change while the prompt is open, close again to review. Hide-on-close windows
and Spotlight do not show this confirmation.

### Focusing the message box

In Desktop and Classic, choose **Focus message box** from the **Ctrl+K**
command palette. Click it or press and release Return to focus the current
editable message box, including when offline. This preserves the draft,
attachments, caret, selection, open Find and reading position. The action
is not offered when a narrow drawer covers the composer or when another
action such as opening a chat or confirming attachment removal is pending.
It does not send anything or contact the gateway.

### Quickly switching chats

Use **Ctrl+P** or **Go to chat** in the **Ctrl+K** command palette. The
switcher searches the visible titles on the already-loaded, scoped sidebar
page. It includes pinned, recent and messaging chats, not archived history
or unverified lists. For older conversations use **History** separately.

Use the arrows and Return to pick a row, or Escape to close without opening
anything. The current chat simply closes the picker. A different chat opens
through the usual selection workflow. Opening and filtering the picker
do not contact the gateway. Drafts remain with their conversations.

### Jumping to a user message

In Desktop and Classic, choose **Messages in this chat** from the **Ctrl+K**
command palette. The outline shows shortened first lines from up to 120
already displayed user messages, in chat order. It does not show assistant
replies or gateway notices, or fetch older messages.

Opening the outline does not move the chat. Click a row or press Return on
it to jump to that message; Escape closes the list without a jump. These
actions leave the draft and its attachments alone. The outline does not
cover an open Find panel; **Ctrl+F** still opens Find separately.

### Reusing a message in the current draft

**Add text to draft** appends the visible text of an eligible user-role
message in the current confirmed Hermes chat. It does not replace selected
draft text, copy the old message's files, move focus to Send, edit history
or contact the gateway. Clear a selection that reaches the end of the draft
before appending, so GTK does not alter its primary selection. Repeat
activation of the same button on an unchanged draft does not append twice.
Slash commands and control-bearing or unusually long messages retain Copy
instead; an already typed slash command is left alone. Spotlight is unchanged.

### Finding the start of the loaded transcript

A restored chat with visible messages shows a quiet **Start of loaded
messages** marker. It describes the local view, not the beginning of the
whole conversation or whether older messages exist. It is not a Find
match or a load-history action and does not appear in Spotlight.

The [scoped GTK check](#scoped-gtk-checks) covers the marker, Find and the
reading position.

### Returning to the latest loaded messages

Desktop and Classic show **Jump to latest** above the composer when there is
content below the viewport. The button jumps to the end of the locally loaded
transcript and resumes following growth. It works offline and never lists or
counts unread messages. Spotlight is unchanged.

Scrolling up pauses follow; scrolling back to the bottom or deliberately
using the button resumes it. A resize or layout clamp does not re-enable
follow. In the same conversation the reader's visible row and relative
position survive transcript remounts when that row is still available.
Find takes over the viewport while active. None of these actions changes or
sends the draft, its attachments or the profile settings.

### Finding text in the current chat

Use **Ctrl+F** or **Find in chat** in the chat actions or command palette.
Enter and Shift+Enter visit the next and previous matching message and wrap
at either end. Escape returns focus without sending the draft. The sidebar
filter, which searches chat names, is separate.

Find works offline on the user and assistant text the chat already renders,
including labels and displayed code. It does not search link destinations,
tool receipts, thinking, notices, prompts, attachments, or other chats.
It counts matching messages rather than individual occurrences. Search is
Unicode case-insensitive, limited to 512 loaded text messages and up to
32 KiB of each, and marks partial counts. It does not fetch unloaded pages,
change the transcript, or copy text. A new transcript scope discards the old
query; live text can update the count without scrolling the reader away.
Long messages scroll to the matching line. Stepping through results with
Enter, Shift+Enter, or the Find navigation buttons can also reveal a plain
ASCII match horizontally inside its code block. Typing a query and live
updates do not move a code block sideways. Unicode or ambiguous code matches
still use the usual vertical jump; scroll the code horizontally by hand if
needed. An explicit hit in a Markdown table also reveals its cell horizontally.

The [scoped GTK check](#scoped-gtk-checks) measures the matched glyphs in the
code viewport.

### Wrapping long code lines

Once a reply is no longer streaming, use the code block's **Wrap lines**
button next to **Copy**. It starts off. Wrapping changes only that code block's layout, not
its text or what Copy will copy. Choices stay in the current chat view and
reset after leaving it. A streaming reply keeps the usual code view until
it finishes.

Code blocks with at least 48 source lines also have **Collapse code**. It
shows a short excerpt; **Show all N lines** restores the whole block. Find
searches only the excerpt while the block is collapsed, and rechecks the
current query when it is opened. **Copy** still copies the full original
code.

### Markdown tables

Markdown tables render as separate native grids. Cells wrap, column alignment
is retained, and a table that is wider than the conversation gets its own
horizontal scrollbar instead of widening the chat. The displayed cell text
is searchable; link destinations, image sources, raw HTML and the limit
notice are not. Links and images inside cells show their visible text only.
Large messages can contain a shortened table view; the app marks it and leaves
the underlying message unchanged.

The [scoped GTK check](#scoped-gtk-checks) covers the table renderer, Find,
and the shared Spotlight and import-preview surfaces without a gateway.

### Reading saved history after a lost live stream

A previously confirmed saved chat shows when its connection or subscription
was lost. When the same gateway/profile is ready, **Refresh saved history**
opens a separate inline read-only preview of text from up to 120 latest saved rows.
It does not replace the chat, resend a prompt, or reattach a live viewer;
local draft text, attachments, and unconfirmed messages stay in place.
The lost-live notice remains after a read. A new chat without a proven
stored identity has no shortcut.

This reader requires the exact saved ID and profile on the page and the same
physical owner for each row. It does not show redirected, ancestor, unstamped
or malformed history. The preview excludes model reasoning and tool output.
It makes one bounded GET on an explicit click, never on a reconnect or a
subscription-loss event. Leaving the view, switching chat/owner, or closing
the preview prevents a delayed response from opening or replacing a view,
even when the user has since returned to the original chat.

## Attaching files to a draft

Drop one local file into the composer, or open **+ → Files** to select
several. One chooser confirmation can add at most eight files and 32 MiB of
new file data. Choosing more than eight adds none; otherwise readable files
that fit are attached in chooser order, with one result for the whole selection.
Files are not truncated to fit. This is a chooser limit, not a limit on the
draft; the strip still starts out showing two chips.

A read failure does not alter text or existing attachments, or put a dropped
path into the editor. Cancel is silent, and choosing or dropping files never
uploads a file or sends a message. **Send** remains a separate action.
The **+** menu follows language changes when it is reopened.
Hover an attachment chip for its full filename. Its existing keyboard-focusable
**Remove** button announces the full filename to assistive technology.

With two staged attachments, use **Remove all attachments** beside the
chips. With more than two, first expand the counted disclosure. The inline
confirmation shows how many files would be removed. Choose **Cancel** to
keep them, or **Remove all** to clear just this draft's attachments. Changing
chats or changing the attachment list cancels the confirmation. The draft
text, other drafts, and files on disk stay unchanged.

The [scoped GTK checks](#scoped-gtk-checks) cover file selection and feedback,
confirmed removal, accessible chip names, and translated **+** menu labels.
The menu-label check does not activate either item.

## First message in a new Hermes chat

New Chat opens a local draft. Send creates the chat on the selected Hermes
connection, validates that exact fresh session and profile, stages each
attachment, then sends one prompt. An attachment missing its confirmation
stops the send. Leaving the draft or changing gateway retires the pending
work; a late response cannot send to a different chat or move its focus.
The composer keeps text, cursor and files while it waits. Only a verified
admission clears the unchanged sent text and sent files; subsequent typing
and new files stay in the composer. If the first input is a slash command,
Send opens the verified empty chat but keeps the command and files in place;
the next explicit Send runs it via the existing chat command route. It never
turns the command into a model prompt. Drafts are separated by the
configured gateway, instance and profile.

If delivery cannot be confirmed after the prompt may have gone out, the
draft stays available and its unchanged payload is not submitted again.
There is no automatic resend or deletion of remote drafts/files. Accepted
for delivery does not mean the answer finished. Existing-chat submission
and Spotlight keep their existing workflows; a malformed Spotlight create
cannot send attachments or a prompt to an empty session ID.

## Model picker

The Desktop and Classic picker share the gateway's initial model catalogue,
distinguish loading/empty/error/no matches and preserve the search while the
catalogue arrives. Checkmarks use the active chat's provider and model together,
not the profile's default. Opening and filtering do not refresh inventory.
The passive line above the results shows the confirmed chat pair even when
the catalogue is empty or the active row is filtered out or below the display
limit. It uses no profile fallback for an unconfirmed chat. A new draft shows
its planned pair or the Hermes default separately.

A pick in an idle LOCAL chat confirmed on the current canonical Hermes
connection reads that exact session's mutation fence, then makes at most one
session-scoped atomic model change. Reconnecting does not carry the old
socket's permission to change models in its already-open chats. It never writes the profile's default, credentials, or
provider configuration. The requested provider and model must be confirmed by
the owner's exact committed receipt; stale replies, refusals, deferred picks
and confirmation requests cannot optimistically replace the active model.
The composer keeps text and files while a pick is pending.
Legacy gateways and non-Hermes connections do not make a guessed write.

The draft button shows the selected model, the current catalogue default,
or “Default” while the profile has no known model.
This is an in-memory draft preference for the configured instance, route and
profile, not an active model or a profile setting. It can be reset to the
Hermes default. Only the exact socket's canonical advertisement before
bootstrap answers, along with an available pair in its already loaded profile-specific catalogue,
enables a manual pick. Opening, filtering, choosing and resetting create
nothing and add no RPC, provider probe or inventory refresh.

Local aliases, pins and presets live in `model-presets.toml` in the Caduceus
configuration directory. Each record belongs to an instance, profile, provider
and model. A pin keeps the same availability checks as the catalogue row.
Only the original provider and model ID go to Hermes. Editing the local preset
does not send a command. An explicit selection applies configured reasoning and
speed values via session-scoped `config.set` after the model is confirmed.
An unconfirmed setting stops the first submission before uploads. In an
existing chat, the confirmed model remains selected and an error is shown if
a setting fails. Clearing a preset affects future selections.

On explicit Send, the existing first-message create includes that selected
pair once; the default sends neither option. The same canonical, fresh
session receipt must attest both the concrete initial route and the frozen
launch request. Aliases, derived endpoints, mismatches and unconfirmed
routes never cause an upload, prompt, or automatic fallback. A slash-command
draft requires resetting any manual plan before its verified, empty-chat
bootstrap. This confirms only the new chat's launch policy, not provider
authentication, a completed response or Hermes' eventual runtime routing.

The [scoped GTK check](#scoped-gtk-checks) for the picker readout uses a
synthetic catalogue and no gateway.

## Workspace and Git review

A Desktop chat with a known workspace can open Files or Git next to its
composer. The inspector docks beside the chat when there is room and uses the
same single drawer at compact sizes. Closing it returns to the intact draft.
The individual file preview and text diff stay read-only; Classic keeps its
existing dialog layout.

Opening or refreshing the view requests the existing Hermes read endpoints.
Only a successful Git review supplies the branch and total changed files to
the shortcut, as a last-checked snapshot. A different chat, connection, profile
or workspace never reuses it. A changed scope retires an open file/diff
preview and does not continue its request chain. Typing, resizing and switching chats do not poll
Git or the file server. No staging, commit, reset, network Git actions, embedded
terminal or automatic file opening is added by this workflow.

## Read-only Git review

The native inspector splits confirmed repository changes into Index, Working
tree, and Untracked files, with conflicts shown separately. A file can appear
in both tracked groups; the app asks Hermes for the exact per-side text
instead of showing a branch-, turn- or HEAD-wide diff for that row. The count
by the composer remains the gateway's unique-file total, not the number of
visible rows. Status is limited to 200 files; partial or inconsistent snapshots
are marked rather than presented as a clean repository.

Hermes reports the destination of a rename but does not supply its original
path in this read contract. The destination can be reviewed and is marked as
such. An untracked file is shown as additions. If Hermes' tracked worktree
endpoint falls back to an entire-file addition after changes moved, that
ambiguous patch is not displayed as an exact tracked diff. Untracked
classification is checked before and after a non-empty diff; this is not an
atomic filesystem snapshot.

Older gateways only enter the separately marked combined HEAD comparison when
their authenticated endpoint responds with the standard route-not-found
reply. An authorization failure, server or format error, resource-specific
404, or failure of a single exact diff never silently changes diff mode.
Reading again or choosing another file does not run Git mutations. The selected
chat, workspace, connection, profile and execution generation stay pinned
for each explicit request; an old result cannot replace a different preview.

## Tool input and output

An expanded tool card labels the received Input and Output separately. The
plain-text previews have bounded bytes, line lengths and height; Spotlight
uses a shorter preview. Collapsed cards do not construct detail widgets.
Long previews are identified as shortened and invisible control characters
are shown visibly. No markup, links or commands are interpreted.

Each section copies all of its received display text only on explicit
activation, not just the visible excerpt. Hermes can send a summary or redact
part of a result before it reaches the app; the client neither claims to
recreate that material nor fetches any further payload. Copy preserves the
received text itself; previews show controls visibly without changing the
clipboard. The card does not read the clipboard. Escape inside a focused
open card returns to its header before any window-level stop or dismiss
shortcut. Disclosure state does not carry over to another host or profile.

The tool's explicit verdict (Hermes `is_error`, ACP `completed`/`failed`)
is separate from whether it sent display output. Old or persisted rows with
no verdict use neutral labels, except for narrow legacy failure markers.
A summary is not a receipt. Empty received text and absent output are
different; the app never fills the gap by reading raw input or output. A
matching terminal turn retires its outstanding spinners without asserting
that those tools succeeded or failed. Stop, RPC acknowledgments and unrelated
errors do not settle calls. On a disconnected transport or a lost session
subscription the call's status is unknown until a correlatable terminal
event, receipt, or explicit history refresh. The gap does not trigger a replay
or prompt submission.

Within the current response, a stable tool ID updates that card in place;
a repeated start cannot reopen a settled card, and partial replays cannot
erase a receipt. A stamped earlier execution cannot amend a later one, even
if the tool IDs match. This is not a full transcript replay engine: without
a reliable owner and boundary, old untagged receipts cannot be assigned
to a retired turn.

Desktop and Classic can fold two or more adjacent, explicitly successful
read/search steps with received output into one native “Steps · N” disclosure.
Failure, active/unknown status, unverified history, empty or missing output,
edits and request cards stay visible. Expanding creates the ordinary per-tool
cards and retains their individual input/output and copy actions. Escape
closes an inner card before the group. Spotlight keeps its flat, compact view.
Groups never span assistant messages. Saved tools must be explicitly named
by the same raw assistant row, even when that row has no visible text;
legacy receipts lacking that association stay individual. Caduceus stores
text and tool rows separately, so this preserves the order of the stored tools, not an
interleaving of text and calls that the local transcript doesn't record.

## Reproducing coverage

Manual Actions runs on `bleedingedge` also keep a `local-tests-<commit>` artifact for one day. To check a build without compiling locally, extract the runner for a trusted commit on x86-64 Linux, then run it from the matching source checkout.

```bash
chmod +x ./caduceus-gtk-tests
bash scripts/test-desktop.sh env LLVM_PROFILE_FILE=/dev/null ./caduceus-gtk-tests spotlight_launch_placement_workflow --ignored --test-threads=1
```

The test runner stays in Actions artifacts. Release downloads contain only the app and packages.

Run `bash scripts/coverage.sh` (optionally followed by a report directory).
It instruments only Caduceus and runs unit tests, the integrated desktop
workflow and separate checks for Hermes preferences, Spotlight placement
and resizing during quick switch dismissal. Each GTK scenario uses private
D-Bus and Wayland sessions. The script writes a file-by-file report, LLVM
summary JSON and LCOV. Requires Mutter,
GTK/libadwaita development libraries, Python 3 and matching `llvm-cov`/`llvm-profdata` (`rustup component add
llvm-tools-preview` or compatible system LLVM). No external provider, mic, or
real gateway is required. The opt-in `disposable_gateway` test is not part
of this coverage run. Totals include compiled test code under `src/`: line
coverage is **not** feature parity.
The same report is an artifact of the GitHub workflow for `overhaul`.

## Not yet equivalent to upstream

- Full provider onboarding/OAuth and every Skills/Plugins catalog install/update flow.
- Loading Electron/JavaScript desktop contributions or providing an embedded browser,
  active HTML previews, host terminal, all worktree/Git mutations, or per-session
  container directory listing.
- Streaming/live voice conversations, VAD and upstream's real-time provider modes.
- All canonical chat recovery, regeneration and message editing cases, platform
  combinations, and large-session/localization coverage.

Before adding a gateway operation, inspect the matching upstream contract and
compare it with the installed runtime. An unsupported endpoint should surface
an explicit error, not a successful empty result.

## Display type

The earlier Desktop welcome screen used Collapse Bold from the Nous UI package
(see [the upstream change](https://github.com/NousResearch/hermes-agent/commit/23d976f8a6ef51ecb3b1b096686b24695e5d13f4)).
The GTK version spells **CADUCEUS** with that face and tightens the size for
narrow windows. The font stays outside the source tree. The app can read a
local copy from `$XDG_DATA_HOME/caduceus/fonts/Collapse-Bold.woff2`, the installed
Hermes checkout or the `CADUCEUS_DISPLAY_FONT` file. Machines without Collapse
use a serif fallback. Font registration lasts for the current process.
