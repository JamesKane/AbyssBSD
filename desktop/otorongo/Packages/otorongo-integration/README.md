# otorongo-integration

Tests only: AppKit apps under a headless WindowServer, each a separate
process, driven with virtual input and checked on the WindowServer's capture.
See [docs/ARCHITECTURE.md §6.1](../../docs/ARCHITECTURE.md) and
[docs/PHASE3.md](../../docs/PHASE3.md). It needs the `otorongo-windowserver`
package built first (`tools/dev` builds in that order); without it the tests
skip and say so.
