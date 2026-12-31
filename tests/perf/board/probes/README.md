# Probes for the board

Small programs for finding where a network benchmark's time goes on the Orange Pi 6 Plus. They are built on the board
(`cc -O2 -o NAME NAME.c`) and run as root on either system, with every cluster at its top frequency as
`perf-run.sh` sets it. CPU numbers are the board's: 0, 1 and 6 to 11 are A720s, 2 to 5 A520s.

| Program | Measures |
|---|---|
| `rrprobe CLIENT ECHO [N]` | `tcp.rr.lo`'s round trip with each side on a chosen CPU (`-1`: wherever it is put): percentiles, each side's context switches and CPU time per trip, the CPUs the client ran on, and each CPU's busy share |
| `rrlegs CLIENT ECHO N MODE` | The same round trip by its legs; `MODE` 1 makes the echo poll instead of sleeping |
| `wcost CPU PEERCPU KIND N GAPUS` | One small send on `CPU`: `t` TCP, `u` UDP, `n` TCP that transmits nothing, `p` a pipe write that wakes a reader; then the time to touch 32 pages and 32 cache lines |
| `lcold CPU KIND N` | How much of the instruction cache a call leaves: 256 functions of one cache line each, timed after every call |
| `cprobe CLIENT PEER [N]` | `tcp.connect.lo` by its calls (socket, connect, read, close), with each side's context switches and CPU time per connection and each CPU's busy share |
