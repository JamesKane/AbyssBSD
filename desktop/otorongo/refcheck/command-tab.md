# refcheck: ⌘-Tab

- Verdict: **composed, not verified** (REFERENCE-SCREENS §5, step 3)
- Date: 2026-11-30 (PHASE4 S3.7)
- Render: none kept. In the jail's session smoke run the Dock switches back to
  the converter with it

## Sources

| §5 step | State |
|---|---|
| 1. A second Jaguar source | **Searched** (one web search, 2026-11-30). Its summaries say Jaguar's ⌘-Tab moved a highlight along the Dock's own running icons, and that the floating switcher came with 10.3; one, quoting a developer, that after the first press the order is the Dock's. **No page could be read:** the fetch tool refused the domains (it could not verify them). No picture was found. Pages listed: daringfireball.net/2003/10/command-tab and /commandtab, oreilly.com/library/view/mac-os-x/0596006063/ch01s05.html, mikeash.com/software/appswitcher/ |
| 2. Our own capture from 10.2.8 | None: no such system is available here |
| 3. Composed | The highlight is a part of its own, `dock.chosen`: a darkened rounded square behind the icon. **Not from any picture** |

## Unverified

- Everything above, since it rests on search summaries.
- The highlight's look, and that no name label shows (the Dock has no labels
  yet).
- That a first ⌘-⇧-Tab steps back along the Dock, and that Esc calls it off.
- Q and H while ⌘ is held: not built.

The earlier records for the system menu and the Dock's menu still say their
second source wasn't searched.
