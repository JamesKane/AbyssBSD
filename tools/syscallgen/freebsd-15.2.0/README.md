# FreeBSD 15.2's system call list

`syscalls.master` is `sys/kern/syscalls.master` from FreeBSD's `release/15.2.0` tag, unchanged.
It is the input of `cargo xtask syscallgen`: the ABI target is FreeBSD 15.x
([compatibility.md §1](../../../docs/overview/compatibility.md)). `../freebsd-src` is 16.0-CURRENT, whose list
differs, in which calls capability mode allows among other things.

The file carries no licence header of its own. `COPYRIGHT`, from the same tag, covers it.

Both taken on 2026-12-16 from a clone of `github.com/freebsd/freebsd-src`, tag `release/15.2.0`
(commit `188a89823921`). Against 15.1's list: `pdopenpid` (603), `pddupfd` (604) and
`pdptrace` (605) are new, and `ptrace` (26) and `clock_nanosleep` (244) are allowed in capability
mode.

```
0adae8b517a5fa7ff369a418c0e541569cdbb79e42a43a2adfafdc90812256ee  syscalls.master
4bb0fdcd07d8a7774ba71faecf86d7db64d7a8574ee395f51a86d629c39f77cc  COPYRIGHT
```
