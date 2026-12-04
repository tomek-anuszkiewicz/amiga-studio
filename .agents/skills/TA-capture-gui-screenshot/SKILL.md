---
name: TA-capture-gui-screenshot
description: Run one existing headless GUI capture for a supplied scenario and return the produced image and path.
---

# Capture one GUI frame

Apply [the result contract](../../references/workflow-contract.md).
The main session or an assigned specialist runs the capture. Supply a scenario
and output path, with width and height if requested. Use only scenarios the
current inspector supports. The default is `baseline`.

1. Pass the selected scenario and output path to
   `python tools/verify/verify.py runner gui -- --scenario <scenario> --output <path>`.
   Forward optional `--width` and `--height` values and any assigned
   `--json-metadata` path.
2. Check the command's exit status and confirm that it produced the requested
   image. Return the image and its repository-relative path. Report the
   command, its result and any error or limit. Include the dimensions and
   scenario when the tool reports them.
3. Return the matching text/JSON result and stop.

Capture has no mandatory interpretation, visual-quality checklist, diagnosis,
repair, tests, delegation or escalation. The caller's assignment may separately
require inspecting the image. This skill adds no renderer, wrapper or automatic
GUI-repair workflow.
