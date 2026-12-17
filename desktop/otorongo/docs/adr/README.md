# Architecture decision records

Each ADR is short: context, decision, consequences. "Proposed" means it is
written down with a recommended default and waits for the owner's
acceptance or a spike's evidence.

| # | Title | Status |
|---|---|---|
| [0001](0001-swift-amd64-arm64.md) | Swift, on amd64 and aarch64 only | Proposed |
| [0002](0002-licence.md) | BSD-2-Clause and clean provenance | Proposed |
| [0003](0003-framework-api-shape.md) | Framework API is class-based and selector-shaped (ObjC-ready) | Accepted (amended after Phase 0) |
| [0004](0004-standard-protocols-first.md) | Standard Wayland protocols first; Otorongo protocols optional | Proposed |
| [0005](0005-no-bus-ports-shaped-ipc.md) | No message bus; port-shaped IPC through a bootstrap registry | Proposed |
| [0006](0006-app-bundles-and-plists.md) | Real `.app` bundles with `Info.plist`; plist preferences | Proposed |
| [0007](0007-multiple-packages.md) | Several packages; the kits are separate, ABI-stable packages | Accepted |
| [0008](0008-install-layout.md) | Install layout; applications in `/usr/local/Applications` | Accepted |
| [0009](0009-names.md) | User-visible names are working names, kept in one table | Accepted |
