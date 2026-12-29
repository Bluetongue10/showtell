---
description: Read the newest showtell recording and act on it
argument-hint: "[what to do with it]"
---

Read the user's newest showtell recording with the showtell skill. If the showtell MCP tools are loaded, call `get_brief` first: one call gives the timeline, with what the user clicked and which app was in front, and the pictures of what the user drew. Otherwise print the timeline with `showtell latest` and then open the pictures each request names, or the frames of the drawings and marks in an older recording. Then do this with it: $ARGUMENTS

If the user has not recorded yet, or says they are about to, call `wait_for_recording` (or run `showtell latest --wait`) and start as soon as it returns.

If nothing is given, say what the recording shows and what the user pointed at, and ask what to do.
