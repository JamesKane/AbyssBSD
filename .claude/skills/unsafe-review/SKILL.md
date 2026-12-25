---
name: unsafe-review
description: Review changed unsafe Rust and assembly in AbyssBSD and bring its record (docs/UNSAFE-REVIEW.md, docs/unsafe-review.tsv) up to date. Use it whenever a change adds, edits, moves or removes an unsafe block, unsafe fn, unsafe impl, extern block or global_asm!, when cargo xtask check or cargo xtask unsafe-review reports a file as stale, never reviewed or without a section, and when a merge conflicts in either record file.
---

# Review `unsafe` code and record it

`cargo xtask check` fails while a file's `unsafe` code differs from the digest in `docs/unsafe-review.tsv`. The
digest is there to make someone read the code again. Recording without reading turns the check into a false
statement, so the review comes first, always.

Do it as part of the change and commit both together. A separate "record the review" commit leaves `check`
failing in between.

## 1. Find what is stale

```sh
cargo xtask unsafe-review
```

Do this once the code is settled: every later edit to an `unsafe` body makes the file stale again. Comments and
safe code do not count towards the digest.

## 2. Review

Read each changed site, the invariants in the file's existing section, and the callers and definitions the
argument depends on. Safe code can break an `unsafe` block's argument without changing the digest, so read the
whole diff.

For anything beyond a small or mechanical change, give it to a review agent that did not write it. Its brief: the
diff and the file list, read only (no edits, builds, ssh or git commands that change state), the checklist and
finding classes below, and the output format of step 4. Do not tell it what you believe is correct. A small change
the author may review alone, and the record then says so.

Check that each `// SAFETY:` comment is true and sufficient, for every caller:

- **Pointers:** valid, aligned, alive; nothing dangling after an unmap, a free or a reallocation.
- **Aliasing:** `&mut` to state that an interrupt, another CPU or re-entry can reach; `UnsafeCell` without the
  lock the comment claims; a reference over a page others can change.
- **`Send` and `Sync`:** justified for every type parameter.
- **Untrusted numbers:** lengths and offsets from user memory, device registers, DMA buffers, firmware tables or
  disks; overflow in that arithmetic.
- **Uninitialized memory:** read, or shown to user space through padding.
- **User memory:** touched only through the copy routines.
- **Assembly:** clobbers, stack alignment, interrupt state, fault fix-up, privilege transitions left open.
- **Casts:** `transmute`, `from_raw_parts`, `zeroed` on types with invalid bit patterns.
- **Safe functions** that let a safe caller cause undefined behavior.

Try to refute each finding before keeping it. Report the ones that survive with file, line and a concrete
scenario:

| Class | Meaning |
|---|---|
| BUG | Undefined behavior or a memory error that can happen |
| UNSOUND | A safe interface that permits misuse; nothing misuses it today |
| COMMENT | The code is right; the `SAFETY` comment is wrong, incomplete or missing |

## 3. Resolve

Fix every BUG, with a test where one is possible. Fix an UNSOUND in the types if you can; otherwise document the
callers' rule at the site. Fixes are new `unsafe` code: read them again, and say in the record if nobody but their
author did.

## 4. Write the section

In `docs/UNSAFE-REVIEW.md`, add a dated section at the end for the change, or correct the file's own section where
its invariants are no longer true. Do not leave a statement in the file that the change made false.

```markdown
## <the change> (<date>)

<Who reviewed, reading only or not, how many rounds, and who read the fixes.>

### <path> (<the part that changed>)
- Invariants: <what the sites rely on; one to five lines>
- Findings: none.
```

or

```markdown
- Findings:
  - BUG <what, and the scenario>. Resolution: <fixed how, and the test that covers it>.
```

A file with no section yet needs a heading that is exactly `### <path>`, with nothing after the path: the check
looks for that line. A suffix as above is fine only once such a heading exists.

## 5. Record

```sh
cargo xtask unsafe-review --record path/a.rs,path/b.rs --commit "$(git rev-parse --short=8 HEAD)+" \
  --by "a review agent (<model>), reading only, one round; fixes by the author, tested"
cargo xtask unsafe-review          # must now say every module is as it was reviewed
```

- `<commit>+` means that commit plus the uncommitted change that was reviewed.
- `--by` states what happened. If you alone read your own change, write that:
  `the change's author (<model>), reading; tested`.
- Name the paths. `--record all` would mark files nobody read.
- If a file no longer has `unsafe` code, any `--record` drops its line.

## After a merge

Both record files conflict often, as branches append to the same places.

- `UNSAFE-REVIEW.md`: keep both sides' sections.
- `unsafe-review.tsv`: keep one line per path, then run `cargo xtask unsafe-review`. A file it still lists was
  changed on both sides, and nobody has reviewed the combination: review that file, then record it.
