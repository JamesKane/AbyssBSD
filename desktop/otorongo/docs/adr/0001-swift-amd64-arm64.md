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

Otorongo is written in Swift (6.4.0 pinned, from FreeBSD's `swift6`
package). Small C shims are used only where Swift cannot
express something (macros, listener trampolines, `cmsg`). Supported ISAs are
amd64 and aarch64. riscv64 and powerpc64 are not supported.

## Consequences

- Otorongo cannot be the desktop on AbyssBSD-Rust's RV64 hardware. This is
  accepted; the personality does not target RV64 either.
- The FreeBSD toolchain lags upstream, but less than ADE found. As of
  2026-11-27, `swift6-6.4.0` is in the quarterly packages, and Swift Build,
  swift-syntax macros and swift-testing all work
  ([spikes A and B](../spikes/)). The install prefix moved to
  `/usr/local/swift6/usr/local/bin`.
- Wire and file formats are parsed as bytes, not `String`, which avoids
  ADE's grapheme-semantics bugs.
- Swift is also the language the personality's runtime must host
  (`libswiftCore`), so expertise transfers.
