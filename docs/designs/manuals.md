# The AbyssBSD reference manuals

Status: designed, not built

The documentation AbyssBSD installs for users, programmers and driver writers: content, source format, build,
checks, installation, search and reading. The design documents in `docs/` are separate (§3.3).

It is a small set of volumes, versioned with the kernel, in one strict markup, partly generated from code and
checked against it, installed under `/usr/share/doc/abyss`, and read by `man`, a terminal reader and later a
desktop browser. All three use one parser and search index, in Rust with no external crates. The models are the
Amiga ROM Kernel Reference Manuals (RKMs) for structure and FreeBSD's manual pages with `mandoc`.

## 1. What we take from the RKMs

| RKM property | Here |
|---|---|
| Written by the system's developers, authoritative | The manual is the contract for AbyssBSD's own interfaces; disagreement with code is a bug a check finds (§8) |
| Narrative and reference volumes separated | §2 |
| Autodocs: one function, fixed headings | Reference entries have fixed headings (§5) |
| Example programs that compile | Every example builds and runs in CI on both architectures (§8.2) |
| A volume per audience | §2 |
| Hardware reference | Supported machines as the kernel sees them (Volume 4) |
| UI style guide | Volume 6 |
| Versioned with the system | A bundle names its kernel; readers warn on mismatch (§7.4) |

Dropped: print as the primary form, and copying material another source owns. FreeBSD's pages stay the reference
for the FreeBSD ABI; we link to them and document only what AbyssBSD adds, changes or lacks.

## 2. The volumes

| Vol. | Title (short name) | Audience | Content | Arrives |
|---|---|---|---|---|
| 0 | User's Guide (`user`) | Installers and operators | Installation, `abyss.*` boot options, first-use log and `absent.txt`, upgrades, supported hardware, administrator differences, boot troubleshooting | P11 |
| 1 | System Programming (`sysprog`) | Userland programmers | Narrative chapters with whole programs: processes and threads, memory, files and VFS, events, signals, time, IPC, terminals, devices, credentials, jails and Capsicum. Points to FreeBSD pages for per-call contracts | D2 onward |
| 2 | Devices (`devices`) | Device-facing programmers | Per class: node, `open`/`read`/`ioctl`/`mmap`/`kqueue` semantics, every ioctl, an example. Storage, tty and vt, evdev, USB (`ugen`), DRM (Direct Rendering Manager), network, audio | With each class |
| 3 | Interface Reference (`ref`) | Everyone | Generated (§5): syscalls with status, ioctls, sysctls, ABI structures and per-architecture layout, errnos, loader variables, devfs names | D1 |
| 4 | Platforms and Hardware (`hardware`) | Hardware people, porters | Boot (loader, UEFI services, handover), ACPI use, traps and memory model, each reference machine, supported hardware | P8 onward |
| 5 | Kernel and Driver Guide (`kernel`) | Kernel changers | Architecture, driver model, VFS, unsafe policy, performance rules, generated crate reference (§5.3). No stability promise | D2 |
| 6 | Desktop Style Guide (`style`) | Desktop app writers | Otorongo conventions and the help protocol (§7.3) | M-D |
| A | Design Record (`design`) | The curious | `docs/` verbatim, so a system carries its rationale | D1 |

## 3. Relation to what exists

### 3.1 FreeBSD's manual pages

`man 2 open` shows FreeBSD's page from `base.txz`; we do not replace or patch it.

- Volume 3 entries for FreeBSD interfaces are thin: the contract is `open(2)`, plus status, deviations
  ([deviations](../overview/deviations.md)), AbyssBSD notes and covering tests.
- AbyssBSD-only interfaces (boot options, own sysctls, desktop IPC, kernel API) are documented in full.
- Entries are also emitted as manual pages (§6.2) under their own manpath, never `/usr/share/man`, so base updates
  do not collide.

FreeBSD's section 9 describes FreeBSD's kernel. Volume 5 pages use `9abyss` so they do not shadow each other. To
verify: how FreeBSD 15.1's `man` orders a suffixed section against `9`.

### 3.2 rustdoc

`cargo doc` is a developer convenience only: HTML only, Rust items only (no syscalls, sysctls, ioctls, nodes), not
installable as a searchable set without a browser, layout tied to the toolchain. Volume 5 reads the same `///`
comments.

### 3.3 The design records in `docs/`

`docs/` describes what is built and designed, with reasons for rules; the manuals describe the system as built for
outsiders.

- A chapter does not restate design rationale; it describes behaviour and links to the Design Record.
- Volume 5 gradually absorbs the descriptive parts of [architecture](../overview/architecture.md),
  [driver model](../drivers/model.md), [VFS](../storage/vfs.md) and [USB and input](../devices/usb-input-vt.md).
- `docs/` stays GitHub Markdown; Volume A converts it with the same parser (§4.4).

## 4. Source format

### 4.1 Requirements

- Plain text in the repository, reviewable as a diff.
- Good at 80 columns on a VT, on a desktop and as HTML; nothing needs a graphical renderer.
- Structured enough for contents, cross-references and search without heuristics.
- Parsed by our own `lib/` code (`no_std` + `alloc`), small enough to fuzz.

### 4.2 Choice

A strict subset of CommonMark with block extensions ("manual markup") in `.md` files: familiar, readable raw,
small to parse.

| Rejected | Why |
|---|---|
| mdoc only | Poor for long narrative, cross-volume links, tables. We generate it instead (§6.2) |
| AsciiDoc, reStructuredText, DocBook | External tools and grammars too large to reimplement (also rules out the Handbook's Hugo toolchain) |
| Texinfo | GPL toolchain, not a BSD convention |
| An AmigaGuide-like syntax | The node, link and back-stack model is kept; new syntax is not worth it |

### 4.3 The model

A library holds volumes, volumes hold chapters (one file each), chapters hold nodes. Every heading starts a node
with an explicit identifier stable across releases: `## Waiting on events {#kqueue-wait}`. Addresses are
`volume/chapter#node` (`sysprog/events#kqueue-wait`); reference entries are generated nodes (`ref/syscall#open`).

### 4.4 The subset and the extensions

Kept: ATX headings, paragraphs, emphasis, inline code, tagged fences, lists, block quotes, links, GFM pipe tables.
Dropped: raw HTML, setext headings, indented code, reference links, trailing-space breaks, images (§4.5). The
parser rejects unsupported input with file and line.

| Extension | Syntax | Purpose |
|---|---|---|
| Node id | `## Title {#id}` | Stable anchors |
| Library link | `[text](doc:sysprog/events#kqueue-wait)`; empty text takes the title | Checked at build, followed by readers |
| Man link | `[](man:kqueue.2)` | Any installed page |
| Admonition | `> **Note:**`, `**Warning:**`, `**Compat:**` | Boxes; *Compat* marks a FreeBSD difference and is indexed |
| Conditional | `::: arch aarch64` … `:::` | Readers show the running architecture by default |
| Example | `::: example sysprog/kqueue-timer` … `:::` | Includes a program and build line (§8.2) |
| Generated | `::: generated ref/syscall-table` … `:::` | Build-produced table |
| Figure | fenced `text` with `Figure: …` | Text diagrams |

### 4.5 Figures

Figures are text diagrams, which every reader shows. An SVG may be added for HTML and desktop, but the text form
is mandatory and is what the build checks.

## 5. Generated reference

### 5.1 Sources

| Entries | Source of truth | Read by |
|---|---|---|
| Syscalls (name, number, arguments, status) | `lib/base/abi/src/syscall/generated.rs` and the dispatch table | Host tool parses the table; status (implemented, partial, `ENOSYS`) from dispatch |
| Deviations | [deviations](../overview/deviations.md), with a key column (`syscall:cap_enter`, `sysctl:…`, `device:…`) | Rows attach to entries |
| ABI structures, constants, offsets | `lib/base/abi` | The host build prints them; `abi-check` already proves them |
| sysctls | The running kernel's tree (`sys/sysctl` keeps descriptions) | A boot test dumps `sysctl -aNdt` equivalent per architecture |
| ioctls | Per-class dispatcher tables | A registry beside dispatch naming request, structure, direction |
| Boot options, loader variables | Loader and kernel parsers | Each declared once with a description and parsed from it |
| Kernel API | `///`, `//!` in `kernel/`, `sys/`, `drivers/`, `lib/` | §5.3 |
| Test coverage | kyua results, `tests/kyua/known-failures.txt` | Covering tests and results |

Generated text is not committed. Prose is added by a supplement (`manual/ref/syscall/open.md`) merged under fixed
headings; a supplement for a missing interface is a build error.

### 5.2 The entry shape (our autodoc)

Fixed headings in this order, empty ones omitted:

```
NAME          open — open or create a file
CONTRACT      open(2), FreeBSD 15.x                  (or "this entry", for AbyssBSD-only interfaces)
SYNOPSIS      generated: C prototype, syscall number, per-arch ABI notes
STATUS        implemented | partial | not implemented (ENOSYS) | AbyssBSD only — since <phase/release>
DEVIATIONS    from deviations.md, with the "until" column
NOTES         supplement prose
EXAMPLE       an included example, if any
TESTS         FreeBSD tests that cover it, and their result here
SEE ALSO      library and manual-page links
```

### 5.3 Kernel-internal reference (Volume 5)

A small scanner tokenizes enough Rust to find `pub` items, signatures and doc comments. rustdoc conventions are
mandatory for public kernel-crate items:

- First paragraph is the NAME line.
- `# Errors`, `# Safety`, `# Panics`, `# Locking` (locks held or forbidden), `# Context` (interrupt, sleepable,
  fence-signalling as in [graphics](../graphics/overview.md)), `# Example`, `# See also`.
- The module `//!` opens its section, including its `Behavior reference:` line
  ([engineering](../dev/engineering.md)).

The volume is marked internal and regenerated each build.

## 6. Build and outputs

### 6.1 The tool

`tools/manual` (host, `std`, no crates), run as `cargo xtask manual …`, over `lib/manual` (`no_std` + `alloc`):
parser, node tree, link resolution, index writer and reader, and renderer-neutral block layout. Readers link
`lib/manual` and do not parse markup themselves.

```
 manual/*.md, supplements, generated facts
     → lib/manual: parse → node tree → link check
     → bundle (source + index) · mdoc pages · static HTML · plain 80-column text
```

Commands: `cargo xtask manual build`, `manual check` (part of `cargo xtask check`), `manual read` (host TUI for
writers).

### 6.2 Outputs

| Output | Detail |
|---|---|
| Bundle | §7.1 |
| mdoc | Every Volume 3 and 5 entry and each chapter of 0–2 and 4, under `/usr/share/doc/abyss/man` with a `man.d` file. Base `makewhatis` makes `apropos` work. Sections `2abyss`, `4abyss`, `9abyss`, so `man 2 open` shows FreeBSD's first. To verify: `man.d` and suffix ordering in 15.1 |
| HTML | Static, no scripts required, optional search script on the same index; `html/`, optional package, publishable once hosted |
| Text | One file per chapter, for review and regression tests |

## 7. Installation, search, and readers

### 7.1 The bundle

```
/usr/share/doc/abyss/
  library.cat          format version, kernel version/commit, architectures, volumes, chapters, nodes
  library.idx          search index
  <volume>/<chapter>.md   normalized source, generated parts expanded
  examples/            programs, a Makefile each
  man/                 mdoc pages
  html/                optional
```

Readers parse source at display time, which keeps the bundle small and lets each lay out for its width. The
catalog gives node byte offsets, so opening one node does not parse the chapter.

### 7.2 Search

- Symbols (syscalls, sysctls, ioctls, structures, kernel items, boot options) map straight to nodes.
- Full text: inverted index of lowercased terms, prefix matching, weights title > symbol > heading > *Compat* >
  body. No stemming at first; the format allows it later.
- Results give a node address and snippet range.
- Versioned little-endian offset layout read in place (`mmap`, or a read on the host), no pointers or per-lookup
  allocation. `lib/manual` owns and fuzzes it, since an installed index is input.

Packaging: distribution sets `abyss-doc.txz` and a separate `html/` set; the split holds with pkgbase.

### 7.3 Readers

**`man` and `apropos`** work from D2 with nothing new.

**Terminal reader** (`abyssdoc`, name open, §12): full-screen, VT and `ssh`, Rust over `lib/manual`, termios and
ANSI only.

| Feature | Behaviour |
|---|---|
| Start | Library contents, an address (`abyssdoc sysprog/events`), a symbol (`abyssdoc kevent`) or search (`-k "pipe buffer"`) |
| Navigation | Tab/Enter follow links, Backspace retraces, `[` `]` previous/next node, `c` contents, `i` index |
| Search | `/` in node, `?` in library, `g` to address or symbol |
| Architecture blocks | Running one by default; a key shows all |
| `x` | Writes the example under the cursor and its build line to the current directory |
| State | Bookmarks and history in `~/.abyssdoc`; a damaged file is ignored |
| Terminals | 80×25 with base colours; `--plain` when stdout is not a terminal |

It is a userland Rust program with `std`. On AbyssBSD it is built natively with the pinned toolchain
([installing](../system/installing.md) §2.1); FreeBSD's `rust` package does not build the tree. Cross-building it
from the host depends on the userland Rust target that M-U decides, under the
[toolchain rule](../dev/engineering.md) (no `-Zbuild-std`). On the host it runs via `cargo xtask manual read`.

**Desktop browser** (M-D): an Otorongo application over the same bundle and index (text output or a C interface
to `lib/manual`), same navigation and keys, proportional text, SVG where present.

- **Help protocol:** applications ask for an address (`doc:style/keyboard#focus`) over desktop IPC. F1 or Help in
  any conforming application does this; Volume 6 requires it.
- **Launcher search:** the launcher queries the index and offers nodes beside applications.

### 7.4 Versions

The catalog records kernel version and commit. Readers compare with `kern.version` and say if they differ. Node
ids are stable; a rename leaves an alias so links and bookmarks resolve.

## 8. Correctness

### 8.1 `cargo xtask manual check`

Part of `cargo xtask check`:

- Markup parses; every `doc:` and `man:` link resolves (`man:` against FreeBSD 15.1's page list, recorded on the
  build server).
- Node ids are unique; renamed ones have aliases.
- Coverage: every implemented syscall, recorded sysctl, registered ioctl, boot option and public kernel item has
  an entry with the §5.3 headings. Gaps are listed in a known-gaps file, which may only shrink.
- Every deviations row names an existing interface; every supplement has an entry.

### 8.2 Examples

`manual/examples/<volume>/<name>/` holds complete programs (C on FreeBSD headers; Rust once userland Rust
exists), each with a Makefile and expected output. A test tier builds them on the build server, runs them in QEMU
on both architectures and compares output.

### 8.3 Reviews

Chapters of Volumes 1, 2 and 4 are reviewed like code. A phase's exit criteria include that the manual describes
it: reference is automatic, the narrative chapter is a deliverable of the phase.

## 9. Licensing

- BSD-2-Clause with SPDX front matter. Generated text takes its source's licence (BSD-2-Clause, or MIT).
- FreeBSD pages are linked, not copied; an attributed sentence or table is fine, whole pages would drift.
- Volume 4 describes what our drivers do and cites the clean-room specifications in
  `~/Projects/OS/chinese-wall/specs/` by name without republishing them; publication is decided per spec.
- No GPL source is consulted.

## 10. Repository layout

```
manual/
  library.cat.src         volumes, chapter order, node aliases
  user/  sysprog/  devices/  hardware/  kernel/  style/     one .md per chapter
  ref/<kind>/<name>.md    supplements
  examples/<volume>/<name>/
  known-gaps.txt
lib/manual/               parser, node tree, index, layout
tools/manual/             generators, renderers, checks
user/abyssdoc/            terminal reader (location to match M-U's layout)
```

`library.cat.src` is a small line format parsed by `lib/manual`; there is no TOML parser in the tree.

## 11. Steps

| Step | Contents | Depends on | Exit |
|---|---|---|---|
| D0 | This design | | Reviewed |
| D1 | `lib/manual` with fuzzing; bundle, text, mdoc; Volume 3 for syscalls, ABI structures, sysctls; keyed deviations; `manual check` with known gaps; Volume A | Nothing | `manual build` makes the bundle; check passes |
| D2 | `abyss-doc.txz` and manpath in the image; Volume 0; first Volume 5 chapters; host TUI reader | D1; P11 documentation | A shell case reads an entry with `man` on both architectures |
| D3 | Reader on AbyssBSD; examples tier; Volume 1 chapters for P2–P6; HTML | D2; Rust userland builds | `abyssdoc` runs on the VT on both; every example passes |
| D4 | Volume 2 per device class; Volume 4 with P8 and P12 | Those phases | Per phase |
| D5 | Desktop browser, help protocol, launcher provider, Volume 6 | M-D | F1 opens a help node |

D1 reads the code and changes none of it.

## 12. Open questions

1. Names for the set, the reader and the suffixed sections; avoid Commodore's and Amiga's names.
2. Suffixed sections or a separate manpath searched on request; depends on 15.1's `man`.
3. Reference for a different build (another machine, web): show the bundle version, or one bundle per release with
   an HTML version switcher.
4. Localization: out of scope; ids are language-neutral.
5. PDF: deferred; would need our own typesetter.
6. Where userland Rust lives (crate path and target): M-U.
