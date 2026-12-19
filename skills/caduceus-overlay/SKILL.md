---
name: caduceus-overlay
description: "Show or clear a temporary, click-through pointer on the user's display with Caduceus. Use when asked to point at a control, highlight a location, show where to click, or hide the marker, including «покажи куда нажать», «подсвети» and «убери указатель»."
---

# Caduceus Overlay

Use the connected `caduceus_overlay` MCP tools. A client may prefix tool names with
`mcp_caduceus_overlay_`. The marker passes clicks through. Leave the user's cursor,
keyboard and window focus alone.

1. For a request to hide the pointer, call `clear_pointer` with `{}` immediately.
2. For a new target, locate its center in a current full-monitor screenshot or use
   coordinates supplied by the user. Caduceus does not supply a screenshot through
   these tools. If a crop has no known origin, the window has moved, or the monitor
   is ambiguous, get a fresh view of the correct display before pointing.
3. Measure from the top left. Add any crop offsets, then divide x by the full image
   width and y by its height. Use fractions in [0, 1]. Caduceus applies its own
   configured top bar offset. Do not send raw pixels or apply scaling twice.
4. Call `point_at` once. For example, (960, 270) in a 1920 × 1080 screenshot is
   `{"x":0.5,"y":0.25,"label":"Save","duration_sec":5}`. Use a short label in the
   user's language, without private data. Omit the label or duration if unnecessary.
5. Give a brief instruction naming the control. Each new marker replaces the last
   one and expires automatically. Clear an obsolete marker before requesting
   another screenshot. For a walkthrough, wait for the user to finish each step.

## Local fallback

When the MCP tools are unavailable and the agent runs on the same desktop, use
Python 3.11+ from this skill directory. The helper reads the local Caduceus
configuration and only connects to loopback. Keep tokens out of commands and chat.

```sh
python3 scripts/pointer.py check
python3 scripts/pointer.py point 960 270 --size 1920 1080 --label Save --seconds 5
python3 scripts/pointer.py clear
```

Without `--size`, pass fractions. If the check fails, verify that Caduceus is running
and that the MCP server is configured (default `http://127.0.0.1:9741/mcp`).
Report the failure instead of claiming the marker appeared.
