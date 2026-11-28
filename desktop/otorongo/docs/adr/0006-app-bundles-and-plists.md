# ADR-0006: real `.app` bundles with `Info.plist`; plist preferences

- Status: Proposed
- Date: 2026-11-27

## Context

ADE's `.app` bundles have no `Info.plist`, only a launcher script and marker
files, and its preferences are INI files. Mac developers expect `Info.plist`,
`CFBundleIdentifier`, document types, `NSServices` and `defaults`. The
personality's Mach-O bundles carry `Info.plist` by definition.

## Decision

- Every `.app`, native or synthesized from `.desktop`, has a
  `Contents/Info.plist` with the standard `CFBundle*`/`LS*`/`NS*` keys, plus
  `OTO*` keys for Otorongo-specific facts.
- Frameworks are `.framework` bundles.
- Preferences are `UserDefaults` domains stored as
  `~/Library/Preferences/<domain>.plist` (XML or binary), with atomic writes
  and kqueue watches; `defaults(1)` is provided.
- Theme files move from INI to plist when they are imported.

## Consequences

- `lsd` indexes native, synthesized and (later) Mach-O bundles uniformly.
- A plist parser (XML and binary) is on the trusted path and is fuzzed.

## Amendment after spike A (2026-11-27)

Stock `UserDefaults` stores a domain at `$XDG_CONFIG_HOME/<domain>.plist`
(`~/.config/…`), and it sees external edits after `synchronize()`.
Otorongo keeps that location and changes no Foundation code. The Finder
and `defaults(1)` present that folder as `~/Library/Preferences`. A domain is
still one plist named after its identifier.
