# Action-path probe (PHASE3 P3.0b)

For the owner, on a Mac with Xcode (or the Swift toolchain) installed:

```sh
cd samples/action-probe
swift run ActionProbe
```

Expected: four `true` lines, three calls, and `PROBE OK`. Please report the
full output, and any compiler warnings or errors (a "use #selector" warning
on `Selector("…")` is expected and fine). The Otorongo half runs the same
`main.swift` once AppKit exists (PHASE3 P3.2–P3.5).
