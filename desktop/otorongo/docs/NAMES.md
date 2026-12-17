# Names

User-visible names are **working names** ([ADR-0009](adr/0009-names.md)). This table is the one place a rename starts.
"Where" lists what a rename touches besides the table; `tools/` scripts and ports read names from here as they are
written (Phase 7 S1-S3). Bundle identifiers are `com.otorongo.<lowercase name>` for applications and
`com.otorongo.<Name>` for session services.

| Display name | Bundle / service identifier | Package (port) | Where it appears |
|---|---|---|---|
| Finder | `com.otorongo.finder` | `otorongo-shell` | `tools/make-finder-app.sh`, the Dock's first tile, menu-bar title, refcheck scenes `finder-*` |
| Dock | `com.otorongo.Dock` | `otorongo-shell` | `--shell-service`, preference domain `org.otorongo.dock`, the Dock pane |
| System Preferences | `com.otorongo.systempreferences` | `otorongo-apps` | the panther menu, window title, `sysprefs-*` scenes |
| SystemUIServer | `com.otorongo.SystemUIServer` | `otorongo-shell` | session component (not shown to the user) |
| TextEdit | `com.otorongo.textedit` | `otorongo-apps` | document types, `textedit-*` scenes |
| Terminal | `com.otorongo.terminal` | `otorongo-apps` | `terminal-*` scenes |
| Preview | `com.otorongo.preview` | `otorongo-apps` | document types |
| Activity Monitor | `com.otorongo.activitymonitor` | `otorongo-apps` | `activitymonitor-*` scenes |
| Aqua (theme) | n/a | `otorongo-appearance` | `Themes/Aqua`, the Appearance pane |
| Otorongo (the system) | n/a | `otorongo` (meta-port) | the panther mark, About This Computer, the login window |
