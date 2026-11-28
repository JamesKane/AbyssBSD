# ADR-0001: Swift, on amd64 and aarch64 only

- Status: Proposed
- Date: 2026-11-27

## Context

ADE was written in Swift 6 and worked on FreeBSD: amd64 via the `swift6`
port, and aarch64 via a source build. It moved to Rust for one reason only:
Swift has no FreeBSD riscv64 port, and ADE had to run on RISC-V boards
(AbyssBSD `desktop/docs/RUST.md`; AbyssBSD-Rust ADR-0018). Otorongo's owner
chose Swift for Otorongo knowingly. The AbyssBSD-Rust macOS personality is
`x86_64` and `aarch64` only.

## Decision

Otorongo is written in Swift (6.3.x pinned, from FreeBSD's `swift6` port,
with `--build-system native`). Small C shims are used only where Swift cannot
express something (macros, listener trampolines, `cmsg`). Supported ISAs are
amd64 and aarch64. riscv64 and powerpc64 are not supported.

## Consequences

- Otorongo cannot be the desktop on AbyssBSD-Rust's RV64 hardware. This is
  accepted; the personality does not target RV64 either.
- The FreeBSD toolchain lags upstream: no 6.4 port as of October 2026 (to be
  verified), no swift-testing macros, and Swift Build fails on the ports
  layout. Use XCTest, avoid 6.4-only features, and contribute fixes upstream.
- Wire and file formats are parsed as bytes, not `String`, which avoids
  ADE's grapheme-semantics bugs.
- Swift is also the language the personality's runtime must host
  (`libswiftCore`), so expertise transfers.
