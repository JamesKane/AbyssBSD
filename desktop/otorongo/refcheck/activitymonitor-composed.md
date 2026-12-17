<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: what Process Listing has beyond its three references

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); the three views themselves
  are PASS in [activitymonitor-tasks-1.md](activitymonitor-tasks-1.md),
  [-2](activitymonitor-tasks-2.md), [-3](activitymonitor-tasks-3.md)
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/ActivityMonitorCore/` (PHASE5 T7, P5.0d, P5.0i)

## Sources looked for

`tasks-1` to `-3` show the window only: its menu bar is not in them, no Show
pop-up is open, and no quit confirmation appears. §5's first two steps are
**not done**.

## What is composed

| Part | As composed | From |
|---|---|---|
| The Show pop-up | All Processes (the reference's), My Processes, Other Users' Processes, Active Processes, Inactive Processes | the first from the references; the rest are inferred from Process Viewer's later names |
| The menu | the application menu, Process (Sample Now ⌘R, Quit Process… ⌘K, Force Quit Process… ⌥⌘K) and Window (Minimize ⌘M, Process Listing ⌘1); no File or Edit menu | TextEdit's menu shapes; the items are this app's own |
| The confirmation | an alert: "Are you sure you want to quit "name"?" with Quit and Cancel; Force Quit says "Unsaved changes will be lost." | the alert as the Finder's, [finder-composed.md](finder-composed.md) |
| A refusal | an alert with OK: pid 1 and this process are refused; "no permission" and "already ended" are told | a choice |
| The CPU time column | a duration, `h:mm:ss.cc`, not the reference's "31Dec69" | the reference shows a date read from a duration; the data is the duration |

## Deviations

- Status is "Running", "Stopped" or "Zombie" only, as the reference's.
- The interval field accepts 1 to 3600 seconds.

Checked by tests (filters, sorting, count, formats, signal refusals, quitting
with an injected confirmation), not by pixels.
