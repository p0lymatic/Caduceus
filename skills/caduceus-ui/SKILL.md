---
name: caduceus-ui
description: "Complete guide for generating safe, native GTK4/libadwaita interfaces (static cards, charts, interactive forms, local toggle views, custom SVG diagrams, and live-updating MCP panels/windows) inside Caduceus using declarative XML markup, scoped GTK4 CSS, inline SVG, and native Cairo charts."
---

# Caduceus Generative UI (`caduceus-ui`)

Caduceus renders **safe, zero-execution native GTK4 / libadwaita + Cairo interfaces** directly inside the chat feed, the right-hand Inspector side panel, Spotlight, or standalone native windows (`adw::Window`).

There is **no JavaScript, no WebView, no HTML runtime, no `GtkBuilder` XML, and no external network/filesystem access**. Every document is parsed in pure Rust into a closed AST (`UiNode`) strictly following an explicit allowlist of tags, attributes, CSS properties, and SVG primitives.

---

## 1. Choosing the right interface pattern

| Goal | Best pattern | Delivery |
|---|---|---|
| Quick status snapshot, KPI card, summary report | Static card (`<box>`, `<card>`, `<badge>`, `<progress>`, `<svg>`) | ```` ```caduceus-ui ```` in chat |
| Metrics, time series, comparisons, distributions | Analytics dashboard (`<tabs>`, `<chart type="line\|bar\|donut\|sparkline">`) | ```` ```caduceus-ui ```` in chat |
| Expandable details, FAQ, spoiler, copyable commands | Local-interactive UI (`<expander>`, `<tabs>`, `action="toggle"`, `action="copy"`) | ```` ```caduceus-ui ```` in chat |
| Configuration wizard, parameter tuning, user choice | Dynamic multi-turn form (`<group>`, `<row>`, `<input>`, `<textarea>`, `<switch>`, `<select>`, `<slider>`, `action="draft\|send"` with `{{field}}`) | ```` ```caduceus-ui ```` in chat |
| Live-updating monitor or multi-step tool UI | Composer dock (`<ui placement="dock" id="...">`) or MCP `show_ui(surface="dock")` + incremental patches (`patch_ui` / ```` ```caduceus-ui-patch ````) | Either channel |
| Custom architecture diagram, gauge, badge art | Inline `<svg>` rendered with pure-Rust `resvg` + `tiny-skia` | Either channel |

---

## 2. Delivery channels

### A. Markdown fenced blocks (universal, persisted in chat history)
Works with **Hermes**, **OpenClaw**, and **ACP** agents. During streaming, Caduceus shows a spinner placeholder («Building interface…» / «Собираю интерфейс…»); once the closing fence arrives, the native widget renders immediately.

````markdown
```caduceus-ui
<ui title="Service Health" subtitle="Live snapshot" width="560">
  ...
</ui>
```
````

- **Inline cards** appear inside the chat feed. Users can inspect/copy the raw source, **pin above the composer**, open in the right-hand **Inspector side panel** or a **standalone window**, or click **`[×]`** to collapse to a pill (immediately destroying widgets and unloading scoped CSS).
- **Composer-docked panels** (`<ui placement="dock" id="tasks" title="...">` or `dock="true"`) appear pinned directly above the input box, scoped to that chat session! In the chat feed, they render as a compact pill («Pinned above composer · Title · Show») so the card isn't duplicated. Users can collapse/expand the dock with the **↓ / ↑ arrow** button, pop it into a window, or dismiss the current version with **`[×]`** (any newer update or patch re-shows it).

To update a docked UI **incrementally without rewriting the whole `<ui>`**, emit a ```` ```caduceus-ui-patch ```` JSON block:

````markdown
```caduceus-ui-patch
{
  "id": "tasks",
  "ops": [
    { "op": "set_text", "target": "b1", "text": "Done" },
    { "op": "set_attrs", "target": "b1", "tone": "success", "animate": "pop" },
    { "op": "set_attrs", "target": "prog", "value": 0.5, "text": "1 / 2" }
  ]
}
```
````

### B. Built-in MCP server tools (when connected)
When `caduceus_overlay` MCP is connected (default `http://127.0.0.1:9741/mcp`), clients may prefix tool names with `mcp_caduceus_overlay_`:

1. **`validate_ui({ markup })`**
   - Parses and sanitizes the markup, CSS, and SVG without displaying anything.
   - Returns `{ ok, title, warnings, errors }`. Always use it before `show_ui` when generating complex layouts.
2. **`show_ui({ id?, markup, surface?: "panel" | "window" | "dock" })`**
   - Validates first; if invalid, returns `isError: true` with exact line-numbered errors so you can fix and retry.
   - `surface: "dock"` pins the UI directly above the active chat's composer (collapsible with ↓/↑ arrows).
   - `surface: "panel"` opens inside MainWindow's right-hand Inspector sidebar.
   - `surface: "window"` (default) opens a native standalone `adw::Window`.
   - Calling `show_ui` again with the **same `id`** updates the existing surface in place without spawning duplicates.
3. **`patch_ui({ id?, ops })`**
   - Incrementally updates an open dock or standalone window by element `id` without re-sending the entire `<ui>`.
   - Validates every op and XML fragment; returns `isError: true` if invalid.
   - Non-structural ops (`set_text`, `set_attrs`) update live GTK widgets in place with **zero flicker**!
4. **`close_ui({ id? })`**
   - Closes a specific dock/window by `id`, or closes all MCP docks/windows (and resets the Inspector pane) if `id` is omitted.

---

## 3. Complete XML tag & attribute reference

> **XML rule:** Markup must be strictly well-formed XML. Escape `&` as `&amp;`, `<` as `&lt;`, `>` as `&gt;` inside text/attributes. Close every tag (`<divider/>`, `<input .../>`). Never include `<!DOCTYPE>` or `<!ENTITY>`.

### Common attributes (allowed on every UI tag)
| Attribute | Values | Default | Notes |
|---|---|---|---|
| `id` | string | — | Registers the widget as a target for `<button action="toggle" target="..."/>`. |
| `class` | space-separated `[A-Za-z0-9_-]` | — | Hooks into scoped `<style>` selectors (max 64 chars per class). |
| `visible` | `true \| false \| 1 \| 0 \| yes \| no` | `true` | Start hidden (e.g., for collapsible panels controlled by `action="toggle"`). |
| `expand` | `true \| false` | `false` | Sets `hexpand="true"` to fill available horizontal space. |
| `halign` / `align` | `fill \| start \| center \| end` | `fill` | Also accepts aliases `left`/`right`. |
| `valign` | `fill \| start \| center \| end` | `fill` | Also accepts aliases `top`/`middle`/`bottom`. |
| `tooltip` | string | — | Native hover tooltip. |
| `animate` | `fade-in \| slide-up \| slide-down \| pop \| pulse \| spin \| shimmer` | — | Built-in native CSS animation preset (automatically disabled when user disables animations). |

### Root & Styles
| Tag | Attributes | Children |
|---|---|---|
| `<ui>` | `id` (optional, for targeting `patch_ui`), `placement="inline\|dock"` (aliases `composer`, `pinned`, or `dock="true"`), `title` (≤120 chars), `subtitle` (≤200 chars), `width` (220–1200 px, standalone window default 560), `height` (120–1000 px, default 480) | Optional `<style>` block(s) + any UI nodes |
| `<style>` | — | Safe GTK4 CSS rules (combined limit: 16 KB, 128 rules). Placed directly under `<ui>`. |

### Layout containers
| Tag | Attributes | GTK4 widget |
|---|---|---|
| `<box>` | `direction="vertical\|horizontal"` (aliases `row`, `h`), `gap` (0–64, default `8`) | `gtk4::Box` |
| `<grid>` | `columns` (1–12, default `2`), `gap` / `row-gap` / `col-gap` (0–64, default `8`) | Homogeneous `gtk4::Grid` |
| `<flow>` | `gap` (0–48, default `8`) | Wrapping `gtk4::FlowBox` (great for chip/tag clouds) |
| `<scroll>` | `max-height` / `height` (60–800 px) | `gtk4::ScrolledWindow` (vertical auto-scroll) |
| `<card>` | `title`, `subtitle` | Nested styled `.card` box with optional heading |
| `<divider/>` | `direction="horizontal\|vertical"` | `gtk4::Separator` |

### Adwaita containers
| Tag | Attributes | Notes |
|---|---|---|
| `<group>` | `title`, `description` (alias `subtitle`) | `adw::PreferencesGroup`. Put `<row>` and `<expander>` inside. |
| `<row>` | `title`, `subtitle`, `icon` | `adw::ActionRow`. Child widgets (switches, sliders, selects, badges, buttons) are added as right-side suffixes. |
| `<expander>` | `title`, `subtitle`, `expanded="true\|false"` | `adw::ExpanderRow`. Non-row children are automatically wrapped in a row. |
| `<tabs>` | — | `adw::ViewSwitcher` + `adw::ViewStack`. May **only** contain `<tab>` children. |
| `<tab>` | `title` (alias `label`), `icon` | Single tab page inside `<tabs>`. |

### Typography & media
| Tag | Attributes | Notes |
|---|---|---|
| `<text>` (alias `<label>`) | `style="body\|title\|heading\|caption\|mono"` (aliases `h1`, `h2`, `h3`, `small`, `code`), `tone="default\|muted\|accent\|success\|warning\|error"` (aliases `dim`, `info`, `ok`, `green`, `warn`, `amber`, `danger`, `destructive`, `red`), `selectable="true\|false"` | Wrapping `gtk4::Label`. Reads inner text or `text="..."` attribute. |
| `<badge>` | `tone="default\|muted\|accent\|success\|warning\|error"` | Pill badge (`Online`, `Beta`, `Warning`, etc.). |
| `<icon/>` | `name` (required, ASCII `[a-z0-9-_]`, ≤64 chars), `size` (8–128, default `16`) | Standard symbolic icon from the Adwaita theme. |
| `<svg>...</svg>` | `width` (8–1024, default `32`), `height` (8–1024, default = width), `viewBox` | Inline vector rendered by pure-Rust `resvg` + `tiny-skia` (2× HiDPI). |
| `<progress/>` | `value` (`0.0` to `1.0`), `text` | `gtk4::ProgressBar`; `text` enables label overlay. |

### Native Cairo charts
`<chart type="bar|line|donut|sparkline" title="..." height="180">` (height 48–480 px).
Contains one or more `<series>` elements (max 200 finite numeric points per series, max 8 charts per document):

```xml
<series name="eu-west" color="#3584e4" values="24,31,28,45,39,34" labels="00:00,04:00,08:00,12:00,16:00,20:00"/>
```
- `line`: smooth lines + points + soft area fill (for single series) + hover tooltip.
- `bar`: grouped rounded-top bars + axes + hover tooltip.
- `donut`: ring segments + centered total + automatic legend. (Aliases: `pie`.)
- `sparkline`: compact borderless trend line with hover dot. (Alias: `spark`.)
- Colors automatically fall back to the Adwaita palette when omitted. All charts adapt to dark and light themes.

### Form controls (stateful, zero JS)
Every control with a `name` registers in the card's form state. Clicking any button with `{{name}}` in its `payload` substitutes the current value in a single non-recursive pass.

| Tag | Attributes | Substituted value |
|---|---|---|
| `<input/>` | `name`, `value`, `placeholder` | Current entry text |
| `<textarea>` | `name`, `placeholder`, `rows` (2–20, default `4`) | Current multiline text (initial value in element body) |
| `<switch/>` | `name`, `checked="true\|false"` | `"true"` or `"false"` |
| `<select>` | `name`; children `<option value="..." selected="true">Label</option>` | Selected option's `value` (falls back to label text) |
| `<slider/>` | `name`, `min`, `max`, `value`, `step` | Numeric value (integer format if whole, else 2 decimals) |

### Declarative actions (`<button>`)
| Attribute | Values | Notes |
|---|---|---|
| `label` | string | Button text (or put text inside `<button>Label</button>`). |
| `icon` | symbolic icon name | Optional icon (ignored/overridden by `mail-send-symbolic` for `action="send"`). |
| `style` | `default \| suggested \| destructive \| flat \| pill` | Aliases: `primary` → `suggested`, `danger` → `destructive`, `ghost` → `flat`. |
| `action` | `copy \| toggle \| draft \| send` (or omit) | Action performed on click. |
| `target` | element `id` | Used by `action="toggle"` to show/hide another element. |
| `payload` | string with optional `{{field}}` | Text copied, drafted, or sent. |

Action safety behavior:
- `copy`: copies interpolated `payload` to the clipboard.
- `toggle`: toggles visibility of the widget with matching `id`.
- `draft`: inserts interpolated `payload` into the user's composer and focuses it — **never auto-sends**.
- `send`: submits **only on explicit user click**. Caduceus automatically adds `mail-send-symbolic` and sets the tooltip to preview the exact outgoing text.

---

## 4. Scoped GTK4 CSS guide (`<style>`)

Every selector is automatically prefixed with `.genui-scope-{id}` so styles cannot leak into the rest of Caduceus. `@keyframes foo` is renamed to `genui-scope-{id}-foo` and `animation` / `animation-name` references are rewritten automatically.

### Allowed CSS properties
- **Color & background:** `color`, `background`, `background-color`, `background-image` (`linear-gradient`, `radial-gradient`, `repeating-linear-gradient`, or `none` only)
- **Borders & shape:** `border`, `border-top`, `border-right`, `border-bottom`, `border-left`, `border-color`, `border-width` (clamped 0–24px), `border-style`, `border-radius` (clamped 0–128px), `box-shadow`
- **Spacing & sizing:** `padding`, `padding-*`, `margin`, `margin-*` (clamped 0–128px), `min-width`, `min-height` (clamped 0–1200px)
- **Typography:** `font-size` (clamped 8–72px), `font-weight`, `font-style`, `letter-spacing`
- **Motion & effects:** `opacity`, `transition`, `transition-duration`, `transition-timing-function`, `animation`, `animation-name`, `animation-duration`, `animation-delay`, `animation-direction`, `animation-fill-mode`, `animation-timing-function`, `animation-iteration-count`, `transform`, `transform-origin`

### Allowed pseudo-classes
`:hover`, `:active`, `:focus`, `:focus-visible`, `:focus-within`, `:checked`, `:disabled`, `:backdrop`, `:first-child`, `:last-child`.

### Recommended Adwaita color variables (work in both light & dark mode!)
Use GTK's `alpha(color, 0..1)` and `mix(c1, c2, 0..1)` functions with these built-in variables:
- `@accent_bg_color`, `@accent_color`, `@accent_fg_color`
- `@window_bg_color`, `@window_fg_color`
- `@view_bg_color`, `@view_fg_color`
- `@card_bg_color`, `@card_fg_color`, `@borders`
- `@success_color`, `@warning_color`, `@error_color`

### Common web-CSS pitfalls to AVOID in GTK4
- **No `display: flex` / `display: grid` / `gap` / `overflow` / `position` / `z-index`:** use `<box>`, `<grid>`, `<flow>`, and `gap="..."` attributes on XML tags instead.
- **No `url(...)`, `@import`, `-gtk-icon-source`, `image(...)`, or `cross-fade(...)`:** always stripped by the sanitizer.
- Unknown properties are dropped with a warning (not fatal), so keep CSS clean and GTK4-native.

---

## 5. Inline `<svg>` guide

Inline `<svg>` is validated strictly and rendered by pure-Rust `resvg` + `tiny-skia`.
- **Allowed:** `<svg>`, `<g>`, `<path>`, `<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<polyline>`, `<polygon>`, `<defs>`, `<linearGradient>`, `<radialGradient>`, `<stop>`, `<clipPath>`, `<mask>`, `<text>`, local `#id` fragment references (`fill="url(#grad)"`).
- **Forbidden:** `<script>`, `<foreignObject>`, `<iframe>`, `<object>`, `<embed>`, `<audio>`, `<video>`, `<a>`, `on*` event attributes, external/non-fragment `href` or `xlink:href`, external `url(...)`, `<!DOCTYPE>`, `<!ENTITY>`.
- Always include explicit `width`, `height`, and `viewBox="0 0 W H"`.

---

## 6. Verified Adwaita symbolic icon names

Use only standard Adwaita symbolic icons that exist on GNOME systems (avoid non-standard names like `code-context-symbolic` or `external-link-symbolic`):

- **UI & windows:** `window-new-symbolic`, `window-close-symbolic`, `sidebar-show-right-symbolic`, `view-fullscreen-symbolic`, `view-grid-symbolic`, `open-menu-symbolic`, `text-x-generic-symbolic`
- **Actions:** `edit-copy-symbolic`, `document-save-symbolic`, `document-open-symbolic`, `document-properties-symbolic`, `mail-send-symbolic`, `send-to-symbolic`, `view-refresh-symbolic`, `list-add-symbolic`, `system-search-symbolic`
- **Status & alerts:** `emblem-ok-symbolic`, `dialog-information-symbolic`, `dialog-warning-symbolic`, `dialog-error-symbolic`, `starred-symbolic`, `security-high-symbolic`
- **System & apps:** `utilities-system-monitor-symbolic`, `utilities-terminal-symbolic`, `emblem-system-symbolic`, `network-server-symbolic`, `drive-harddisk-symbolic`, `applications-graphics-symbolic`, `folder-symbolic`, `preferences-system-symbolic`

---

## 7. Security rules & hard budgets

| Limit | Value |
|---|---|
| Max `<ui>` document size | **64 KB** |
| Max AST nodes | **256** |
| Max nesting depth | **16** |
| Max combined `<style>` CSS | **16 KB / 128 rules** |
| Max inline `<svg>` | **16 per doc / 64 KB each / 1024×1024 logical px** |
| Max `<chart>` | **8 per doc / 200 points per series** |

Never include `<script>`, `<iframe>`, `<object>`, `<embed>`, `<video>`, `<!DOCTYPE>`, `<!ENTITY>`, `url()`, or `@import`. Unknown tags cause a parse error returned to the user or to `validate_ui`.

---

## 8. Complete examples

### Example 1: Static KPI & Status Card
```xml
<ui title="Deployment Summary" subtitle="prod-eu-west · v2.4.1" width="520">
  <style>
    .hero {
      background: linear-gradient(135deg, alpha(@success_color, 0.18), alpha(@accent_bg_color, 0.05));
      border: 1px solid alpha(@success_color, 0.32);
      border-radius: 16px;
      padding: 14px;
    }
    .kpi { font-size: 26px; font-weight: 800; }
  </style>
  <box direction="vertical" gap="12">
    <box direction="horizontal" gap="12" class="hero">
      <svg width="40" height="40" viewBox="0 0 24 24">
        <circle cx="12" cy="12" r="10" fill="#2ec27e" opacity="0.22"/>
        <path d="M7.5 12.5l3 3 6-7" fill="none" stroke="#2ec27e" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>
      </svg>
      <box direction="vertical" gap="2" expand="true">
        <text style="caption" tone="muted">Rollout complete</text>
        <text class="kpi">12 / 12 pods</text>
      </box>
      <badge tone="success">Healthy</badge>
    </box>
    <grid columns="3" gap="8">
      <card title="Latency p95"><text style="heading" tone="accent">42 ms</text></card>
      <card title="Error rate"><text style="heading" tone="success">0.02%</text></card>
      <card title="Memory"><text style="heading">61%</text></card>
    </grid>
  </box>
</ui>
```

### Example 2: Multi-Chart Analytics Dashboard (`line` + `bar` + `donut` + `sparkline`)
```xml
<ui title="Traffic Analytics" subtitle="Last 24 hours" width="600">
  <tabs>
    <tab title="Requests" icon="utilities-system-monitor-symbolic">
      <chart type="line" title="Requests / min" height="170">
        <series name="api-v2" color="#3584e4" values="420,510,490,720,680,610" labels="00:00,04:00,08:00,12:00,16:00,20:00"/>
        <series name="api-v1" color="#9141ac" values="180,160,150,210,170,120"/>
      </chart>
      <chart type="sparkline" title="Cache hit trend" height="56">
        <series color="#2ec27e" values="88,90,91,94,93,96,95,97"/>
      </chart>
    </tab>
    <tab title="Breakdown" icon="view-grid-symbolic">
      <grid columns="2" gap="10">
        <card title="Status Codes">
          <chart type="donut" height="170">
            <series values="942,41,17" labels="2xx,4xx,5xx"/>
          </chart>
        </card>
        <card title="By Region">
          <chart type="bar" height="170">
            <series name="RPS" color="#3584e4" values="420,310,190" labels="EU,US,APAC"/>
          </chart>
        </card>
      </grid>
    </tab>
  </tabs>
</ui>
```

### Example 3: Dynamic Interactive Config Form (`draft` + `send` + `{{field}}`)
```xml
<ui title="Scaling Policy" subtitle="Adjust parameters and confirm" width="540">
  <box direction="vertical" gap="12">
    <group title="Autoscaler">
      <row title="Cluster name" icon="network-server-symbolic">
        <input name="cluster" value="eu-west-prod" placeholder="Cluster ID"/>
      </row>
      <row title="Auto-healing" subtitle="Restart unhealthy instances">
        <switch name="heal" checked="true"/>
      </row>
      <row title="Max replicas">
        <slider name="replicas" min="1" max="16" value="6" step="1"/>
      </row>
      <row title="Profile">
        <select name="mode">
          <option value="balanced" selected="true">Balanced</option>
          <option value="throughput">High throughput</option>
          <option value="eco">Cost saver</option>
        </select>
      </row>
    </group>
    <textarea name="note" placeholder="Optional change note..." rows="3"></textarea>
    <box direction="horizontal" gap="8" halign="end">
      <button label="Copy JSON" icon="edit-copy-symbolic" action="copy" payload="{&quot;cluster&quot;:&quot;{{cluster}}&quot;,&quot;replicas&quot;:{{replicas}},&quot;mode&quot;:&quot;{{mode}}&quot;,&quot;heal&quot;:{{heal}}}"/>
      <button label="Draft" action="draft" payload="Update {{cluster}}: replicas={{replicas}}, mode={{mode}}, auto_heal={{heal}}. Note: {{note}}"/>
      <button label="Apply" style="suggested" action="send" payload="Update {{cluster}}: replicas={{replicas}}, mode={{mode}}, auto_heal={{heal}}. Note: {{note}}"/>
    </box>
  </box>
</ui>
```

### Example 4: Local Interactive UI (`toggle` + `expander` + `copy`)
```xml
<ui title="Quick Diagnostics" subtitle="No round-trip needed" width="520">
  <box direction="vertical" gap="10">
    <box direction="horizontal" gap="8">
      <badge tone="warning">2 notices</badge>
      <button label="Toggle raw log" style="flat" icon="text-x-generic-symbolic" action="toggle" target="raw-log"/>
    </box>
    <group>
      <expander title="Checklist" subtitle="3 checks completed" expanded="true">
        <row title="DNS resolution" icon="emblem-ok-symbolic"><badge tone="success">OK</badge></row>
        <row title="TLS certificate" icon="emblem-ok-symbolic"><badge tone="success">Valid 84d</badge></row>
        <row title="Disk space" icon="drive-harddisk-symbolic"><badge tone="warning">82%</badge></row>
      </expander>
    </group>
    <card id="raw-log" title="Diagnostic log" visible="false">
      <text style="mono" tone="muted">[13:40:12] WARN /var approaching 85% threshold
[13:40:14] OK systemd-resolved latency 1.4ms</text>
      <button label="Copy cleanup command" icon="edit-copy-symbolic" action="copy" payload="journalctl --vacuum-time=7d"/>
    </card>
  </box>
</ui>
```

### Example 5: Custom Inline `<svg>` Gauge with Gradient & Animation
```xml
<ui title="Thermal Monitor" width="420">
  <style>
    @keyframes pulse {
      from { opacity: 0.55; }
      to { opacity: 1.0; }
    }
    .live-dot { animation: pulse 1.2s ease-in-out infinite; }
    .temp { font-size: 30px; font-weight: 800; }
  </style>
  <box direction="horizontal" gap="16" valign="center">
    <svg width="96" height="96" viewBox="0 0 100 100">
      <defs>
        <linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stop-color="#3584e4"/>
          <stop offset="100%" stop-color="#2ec27e"/>
        </linearGradient>
      </defs>
      <circle cx="50" cy="50" r="40" fill="none" stroke="#ffffff" stroke-opacity="0.12" stroke-width="10"/>
      <circle cx="50" cy="50" r="40" fill="none" stroke="url(#g)" stroke-width="10" stroke-dasharray="180 251" stroke-linecap="round" transform="rotate(-90 50 50)"/>
      <text x="50" y="55" text-anchor="middle" fill="#ffffff" font-size="20" font-weight="700">68°</text>
    </svg>
    <box direction="vertical" gap="4">
      <box direction="horizontal" gap="6" valign="center">
        <badge class="live-dot" tone="success">LIVE</badge>
        <text style="caption" tone="muted">Package temp</text>
      </box>
      <text class="temp">68 °C</text>
      <progress value="0.68" text="Throttle at 100 °C"/>
    </box>
  </box>
</ui>
```

### Example 6: Live-Updating MCP Workflow
1. Validate first:
   ```json
   { "name": "validate_ui", "arguments": { "markup": "<ui title=\"Build\"><progress value=\"0.2\" text=\"Compiling...\"/></ui>" } }
   ```
2. Open a live side panel (or standalone window) with a stable `id`:
   ```json
   { "name": "show_ui", "arguments": { "id": "build-job", "surface": "panel", "markup": "<ui title=\"Build\"><progress value=\"0.2\" text=\"Compiling...\"/></ui>" } }
   ```
3. Update **in place** using the same `id`:
   ```json
   { "name": "show_ui", "arguments": { "id": "build-job", "surface": "panel", "markup": "<ui title=\"Build\"><badge tone=\"success\">Passed</badge><progress value=\"1.0\" text=\"Done in 18s\"/></ui>" } }
   ```
4. Close when finished:
   ```json
   { "name": "close_ui", "arguments": { "id": "build-job" } }
   ```

---

## 9. Incremental Patch Reference (`patch_ui` & ```` ```caduceus-ui-patch ````)

Both MCP `patch_ui` and Markdown ```` ```caduceus-ui-patch ```` blocks share the exact same JSON schema (max **64 ops** per patch; all `markup` fragments pass the exact same XML allowlist & node/depth budgets):

| `op` | Fields | Behavior |
|---|---|---|
| `set_text` | `target`, `text` | Updates text/label/title of `<text>`, `<label>`, `<badge>`, `<button>`, `<row>`, `<expander>`, `<progress>`, `<input>`. In-place (no flicker). |
| `set_attrs` | `target`, optional: `value`, `text`, `title`, `subtitle`, `tone`, `visible`, `checked`, `expanded`, `icon`, `add_class`, `remove_class`, `animate` (`"none"` clears) | Updates attributes & CSS/animation classes live on the GTK widget. |
| `append` | `target`, `markup` | Safely parses XML fragment and appends child node(s) into a container (`<box>`, `<card>`, `<group>`, `<grid>`, `<flow>`, `<scroll>`, `<expander>`). |
| `replace` | `target`, `markup` | Replaces the target node with the parsed XML fragment. |
| `remove` | `target` | Removes the target node by `id`. |

### Example 7: Composer-Docked Live To-Do Tracker + Incremental Patch
First, pin the tracker above the composer with `<ui id="tasks" placement="dock">`:
````markdown
```caduceus-ui
<ui id="tasks" title="Release Checklist" subtitle="Tracking live progress" placement="dock">
  <box direction="vertical" gap="8">
    <progress id="prog" value="0.0" text="0 / 3 completed"/>
    <group id="steps">
      <row id="r1" title="Run unit tests" icon="emblem-system-symbolic">
        <badge id="b1" tone="accent" animate="pulse">Running</badge>
      </row>
      <row id="r2" title="Build release binary" icon="emblem-system-symbolic">
        <badge id="b2" tone="muted">Pending</badge>
      </row>
      <row id="r3" title="Restart Caduceus" icon="emblem-system-symbolic">
        <badge id="b3" tone="muted">Pending</badge>
      </row>
    </group>
  </box>
</ui>
```
````

Later, update **only what changed** without rewriting the whole UI:
````markdown
```caduceus-ui-patch
{
  "id": "tasks",
  "ops": [
    { "op": "set_text", "target": "b1", "text": "Done" },
    { "op": "set_attrs", "target": "b1", "tone": "success", "animate": "pop" },
    { "op": "set_attrs", "target": "r1", "icon": "emblem-ok-symbolic" },
    { "op": "set_text", "target": "b2", "text": "Running" },
    { "op": "set_attrs", "target": "b2", "tone": "accent", "animate": "pulse" },
    { "op": "set_attrs", "target": "prog", "value": 0.33, "text": "1 / 3 completed" }
  ]
}
```
````
