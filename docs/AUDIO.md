# Audio

- Status: **Draft**. A forward design for sound on AbyssBSD. Its stages are part of Release 2
  ([ADR-0033](adr/0033-release-2-scope.md), [RELEASE2.md](RELEASE2.md) §4); its decisions become an
  ADR at stage A0.
- Date: 2026-11-23
- Scope: the kernel's sound engine, its two user interfaces (FreeBSD's `sound(4)` and a native
  stream interface), the driver class, and the order of drivers. Video, codecs for compressed
  audio, Bluetooth, and effects hosting are out of scope (§1.2).
- Inputs: [DESKTOP.md](DESKTOP.md) (§11.3, §14 question 4), [WINDOWS-GAMES.md](WINDOWS-GAMES.md)
  (§7.5), [DRIVER-MODEL.md](DRIVER-MODEL.md), [USB.md](USB.md), [HARDWARE.md](HARDWARE.md),
  [ADR-0004](adr/0004-abi-target.md), [ADR-0007](adr/0007-license-and-clean-implementation.md),
  [ADR-0011](adr/0011-performance-parity.md),
  [ADR-0014](adr/0014-performance-parity-per-component.md), the monorepo desktop's findings
  (`https://github.com/JamesKane/AbyssBSD/tree/7fd8e016698e/desktop/docs/API-STUDY.md`, Phase 14; ADR-0026 has since replaced that
  desktop), the clean-room specification
  `~/Projects/OS/chinese-wall/specs/sky1-audio`, and FreeBSD's `sound(4)` as the behavioral
  reference (`../freebsd-src/sys/dev/sound/`, `sys/sys/soundcard.h`, `usr.sbin/{mixer,sndctl}`,
  `lib/libmixer`).

The short version: **one sound engine in the kernel, with two faces.** The first face is
FreeBSD's `sound(4)`, reproduced as userland sees it: `/dev/dsp`, `/dev/mixer`, `/dev/sndstat`,
the `hw.snd` and `dev.pcm` trees, virtual channels. Everything in FreeBSD's base and ports plays
and records unmodified. The second face is a small native stream interface for what the Open
Sound System interface cannot express and macOS's audio system is valued for: timestamped I/O
cycles, shared-memory streams with no system call per buffer, control of another program's
stream, live rerouting, and aggregate devices. Both faces are views of the same streams in the
same device graph, mixed once, so there is never a second authority over a device.

---

## 1. Goals and non-goals

### 1.1 Goals

| # | Goal | Why |
|---|---|---|
| G1 | **FreeBSD's sound userland runs unmodified**: `mixer(8)`, `sndctl(8)`, `beep(1)`, `cat /dev/sndstat`, and every port that speaks the Open Sound System interface (Firefox through cubeb, SDL, mpv, the sndio, PipeWire, PulseAudio, and JACK back ends) | The ABI target is FreeBSD userland ([ADR-0004](adr/0004-abi-target.md)); the desktop is built on it ([DESKTOP.md](DESKTOP.md) §11.3) |
| G2 | **The capabilities of macOS's audio system** (§3), offered natively, without a sound server in user space | The request; and the monorepo desktop's study concluded that a server which mixes again "is a second authority, not a first" |
| G3 | **The I/O cycle cannot block or allocate, by construction** | A late cycle is an audible defect. This is audio's version of the fence rule in [GRAPHICS.md](GRAPHICS.md) G3 |
| G4 | **Time is first class**: every device has a clock that relates sample position to system time, and every latency the system reports is the whole path's | Synchronization with video, aggregate devices, and honest latency all follow from it |
| G5 | **Devices come and go**: unplugging a device, or changing the default, never kills a stream that could continue elsewhere, and never panics | [DRIVER-MODEL.md](DRIVER-MODEL.md) G2, G7 |
| G6 | **Performance parity** with FreeBSD 15.1's `sound(4)` on the same machine, per component | [ADR-0011](adr/0011-performance-parity.md), [ADR-0014](adr/0014-performance-parity-per-component.md) |
| G7 | **Drivers are safe Rust**, and the signal-processing code is pure, host-tested library code | DRIVER-MODEL.md G2; ENGINEERING.md |
| G8 | **Both instruction sets from the first driver**; nothing assumes a PCI sound card | The Sky1's audio is an island of a controller, serial audio ports, a DMA engine, and a signal processor |

### 1.2 Non-goals

- **A sound server.** No daemon mixes, routes, or holds device state. Ports that are sound
  servers still run, as clients.
- **ALSA, or any Linux sound interface, in the kernel.** Linux programs under the Linux
  personality reach sound as they do on FreeBSD, through user-space libraries that speak the
  Open Sound System interface.
- **Effects hosting, spatial rendering, and compressed formats.** The equivalents of macOS's
  Audio Units and codec services are libraries above this design. The engine carries linear
  samples.
- **Bluetooth audio.** There is no Bluetooth stack. When there is one, a Bluetooth device is
  one more device in the graph.
- **`virtual_oss(8)` in the first version.** It needs `cuse(3)`, which the tree lacks, and the
  engine provides natively what the desktop wanted it for (§3 rows C4, C5, C7). Supporting it
  for compatibility is §12 question 3.
- **The FreeBSD drivers for hardware no reference machine has** (the `sys/dev/sound/pci` back
  catalog). Drivers are added for hardware in hand
  ([ADR-0023](adr/0023-hardware-scope-consumer-decade.md)).

---

## 2. One engine, two faces

**Decision proposed: `sound(4)` stays the system's sound interface, and the native interface is
an extension of the same engine, not a layer over or under it.**

| Alternative | Why not |
|---|---|
| `sound(4)` only | Meets G1. Fails G2: the monorepo desktop's study found that another program's volume cannot be set, that reported delay leaves out the mixing stage, and that small periods behave badly. Every desktop on FreeBSD works around these with a server |
| A user-space server over raw devices, with an Open Sound System emulation on top (the macOS and Linux shape) | Reaches G2. Breaks G1's fidelity (emulated `/dev/dsp` needs `cuse` and never quite matches), adds a process whose death silences the machine, and puts mixing behind scheduling of an ordinary process |
| Two engines, old and new, side by side | Two authorities over one device: which one owns the hardware, the volume, the default? |
| **One engine, two faces** | A `/dev/dsp` channel and a native stream are the same object. FreeBSD already mixes in the kernel (virtual channels), so this is FreeBSD's own architecture, extended |

**Additions policy.** Everything new is additive and reachable only through new names: one new
device node (`/dev/sound`, §6), new `hw.snd.*` and `dev.pcm.*` entries, and new `devd` events.
No existing request number, structure, or default changes. Each addition is recorded in
[compat-deviations.md](compat-deviations.md). A program that never opens `/dev/sound` cannot
tell this system from FreeBSD, with the one exception argued in §5.3 (reported delay). Rerouting
of `sound(4)` streams is off unless `hw.snd.follow_default` is set.

---

## 3. What "the power of macOS" means, row by row

| # | Capability on macOS | `sound(4)` today | Mechanism here | Test |
|---|---|---|---|---|
| C1 | Every I/O cycle carries a timestamp relating sample time to host time | Position and delay requests, per call; no shared clock | A **device clock** per device: (sample position, system time, rate ratio) pairs taken at the hardware interrupt and published in a mapped page, read without a system call, like the timehands in `shared_page` (§4.3) | Host tests of the clock filter; in QEMU, recorded position against the capture file |
| C2 | Shared-memory I/O, pulled by the device's cycle, at buffer sizes of a few milliseconds or less | `read`/`write` copies; `mmap` of a channel's buffer, with restrictions | **Native streams**: a ring mapped into the client, filled or drained by the engine in the cycle; the client is woken once per cycle (§6) | Loopback latency and missed-cycle counts under load (§10) |
| C3 | Honest latency: device, safety offset, buffer, and stream latency reported separately | The delay request counts the program's channel buffer and not the mixing parent's | Latency is a property of each graph edge and is summed along the path (§4.3, §5.3) | Reported delay against measured loopback delay |
| C4 | Another program (the system's sound panel) sees and sets each stream's volume and mute | Readable through `sndstat`; settable only by the stream's own process | Stream control through `/dev/sound`, with an ownership rule (§6.3) | A test client of ours; then Scoria's mixer widget, once it adopts it (§6.4) |
| C5 | Streams follow the default device; a device can be unplugged under a running stream | A channel is bound to its unit at open; a detached device fails its channels | **Rerouting**: the graph is replaced at a cycle boundary, with the stream's ring kept and a rate converter inserted if the rates differ (§4.4) | Unplug and default-change tests under continuous playback, checked for gaps in the capture |
| C6 | Aggregate devices: several devices as one, with drift correction | None in the kernel | An **aggregate** node: one member is the clock; the others are resampled by the measured ratio of their clocks (§4.5) | Two emulated devices with a deliberate rate offset: no drift over an hour of simulated time on the host |
| C7 | System and per-program capture ("taps"), with user consent | Loopback through `virtual_oss` | **Tap** edges in the graph, readable as capture streams, gated by a privilege (§6.3) | Tap capture equals the mix, sample for sample |
| C8 | Real-time I/O threads with a known deadline | `rtprio(2)` for the superuser | `rtprio` and `mlockall` exist in the tree; unprivileged use needs `mac_priority` (planned for M-D.2). The cycle's deadline is published in the stream's page. A scheduler deadline class is §12 question 5 | Missed-cycle count with the system under load |
| C9 | Exclusive, unconverted access ("hog mode") | Bit-perfect mode and exclusive open | The same, as FreeBSD has them: an exclusive stream bypasses mixing and conversion | Output bytes equal input bytes |
| C10 | Property listeners: devices, defaults, jacks, formats | `devd` events for connection changes; polling otherwise | The same `devd` events, plus `kqueue` on `/dev/sound` for graph changes (§6.2) | Events recorded against FreeBSD's for the shared set |
| C11 | Multichannel layouts, floating-point samples, high rates | Up to eight channels with a channel matrix, 32-bit float, rate conversion at several qualities | The same formats and matrix, in `lib/pcm` (§4.6) | Host tests against outputs recorded from FreeBSD |
| C12 | MIDI with timestamps | Raw MIDI devices | Raw MIDI devices as FreeBSD 15.1 has them, later (§11 A6). Timestamps are §12 question 6 | |
| C13 | An idle device sleeps; silence costs nothing | A channel stops when not triggered | A device with no running stream stops its cycle and enters runtime power management (DRIVER-MODEL.md §8) | No interrupts from an idle device |

---

## 4. The engine (`sys/sound`)

### 4.1 Overview

```
 userland     mixer(8) sndctl(8) cubeb SDL mpv sndio …        the desktop · games runtime · pro audio
──────────────────────┬──────────────────────────────────────────┬──────────────────────────────
 faces                │ sound(4): /dev/dsp* /dev/mixer*          │ native: /dev/sound
                      │ /dev/sndstat  hw.snd.*  dev.pcm.*        │ stream descriptors: mapped ring,
                      │ devd SND events                          │ mapped clock page, kqueue
──────────────────────┴──────────────────────────────────────────┴──────────────────────────────
 sys/sound    Stream (one object behind both faces) · Graph (immutable snapshot per cycle)
              Device · DeviceClock · Mixer node · Converter node · Aggregate · Tap
              control plane (may sleep)            ║  I/O cycle (IoCycleCx: cannot sleep or allocate)
──────────────────────────────────────────────────╨───────────────────────────────────────────────
 lib/pcm      formats · channel matrix · volume · equalizer · rate conversion · clock filter
 drivers/sound/hda/hw      High Definition Audio: verbs, widget graph, pin and association parsing
──────────────────────────────────────────────────────────────────────────────────────────────────
 drivers      snd-dummy   hda (controller) + hda codecs   uaudio   sky1-audio (serial audio + DMA)
```

### 4.2 Objects

- **Device**: a set of hardware streams with one clock. What FreeBSD names `pcmN`.
- **Stream**: a ring buffer, a format, a gain, a state (an enum: prepared, running, draining,
  rerouting, orphaned, closed), and an owner (process, credential, jail). A `/dev/dsp` open
  creates one or two (play and record); so does a native open.
- **Graph**: for each device, the nodes between its streams and its hardware: per-stream
  converters, a mixer for playback, a splitter for capture, taps, the device's own volume and
  equalizer. The graph the cycle runs is an **immutable snapshot**. The control plane builds the
  next snapshot, with all memory allocated in advance, and publishes it. The cycle picks it up at
  its next boundary, and the old one is reclaimed through `sys/epoch`.

### 4.3 The I/O cycle and the clock

- A device's cycle runs in its interrupt thread at real-time priority, once per hardware period:
  read the hardware position, update the clock, pull each running stream through its converters,
  mix, and write to the hardware buffer (the reverse for capture).
- **`IoCycleCx`** is the context every function on that path takes. Nothing that sleeps,
  allocates, or takes a sleepable lock accepts it, so a blocking call in the cycle does not
  compile (G3). Client rings are single-producer, single-consumer and lock-free. A client that
  has not filled its ring contributes silence and an underrun count. It never stalls the cycle.
- **The device clock** filters (position, time) pairs into a rate estimate and publishes them in
  a read-only page under a sequence count. From it any party computes the time at which a given
  sample will be heard, or was captured (C1).
- **Latency** is carried per edge: hardware, converter delay, mix period, ring fill. A stream's
  reported latency is the sum along its path (C3).
- **Period size** is per device and follows the smallest period any running stream asks for,
  within the device's limits and `hw.snd.latency`'s profiles for `sound(4)` clients. When the
  low-latency stream leaves, the period grows again and idle cost with it.

### 4.4 Rerouting

Moving a stream between devices is a graph change like any other: the stream keeps its ring, a
rate converter is inserted or retuned, and the first cycle on the new device continues from the
sample where the old one stopped. Three things trigger it: a control request (C4's panel), a
device's departure (the stream becomes **orphaned**, and is moved to the default device or held
silent until one exists), and a change of default for streams opened on the default.

Native streams are always rerouted. A `sound(4)` stream is rerouted only when
`hw.snd.follow_default` is set (§5.3). Otherwise it behaves as on FreeBSD: it stays on its unit,
and when the device detaches its requests fail as FreeBSD's do, which FreeBSD's hot-unload test
expects.

### 4.5 Aggregates

An aggregate is a virtual device whose channels are the members' channels side by side. One
member is its clock. For every other member the engine compares the two device clocks and drives
an asynchronous rate converter by their ratio, so the members stay sample-aligned indefinitely
(C6). The same converter serves USB devices that run on their own clock, and rerouting between
devices at different rates.

### 4.6 Signal processing (`lib/pcm`)

Pure functions over sample slices, with no `unsafe`, tested on the host: format conversion
(integer widths, endianness, 32-bit float, the legacy companded formats), the channel matrix up
to eight channels with FreeBSD's layouts, volume, the equalizer, mixing with saturation, and
rate conversion at FreeBSD's quality levels. Outputs are compared with ones recorded from FreeBSD
where exact equality is meaningful (formats, matrix, volume) and by measured distortion where it
is not (rate conversion). Vector implementations are an optimization behind the same tests.

---

## 5. The `sound(4)` face

### 5.1 What is reproduced

- **Device nodes**: `/dev/dsp`, `/dev/dspN`, `/dev/mixerN`, `/dev/sndstat`, with FreeBSD's
  cloning and default-unit behavior.
- **Requests**: the `SNDCTL_*`, `SOUND_MIXER_*`, and `SNDSTIOC_*` families as FreeBSD 15.1
  implements them, including `mmap` of a channel buffer, triggers, synchronization groups, and
  the `sndstat` nvlist interface.
- **Sysctls**: `hw.snd.*` (default unit, virtual channel counts, latency profiles, rate
  quality, verbosity), `dev.pcm.N.*` (play and record virtual channels, bit-perfect, the
  per-device mixer and equalizer controls), and the codec drivers' own trees (`dev.hdaa.N.*`).
- **Events**: the `SND` connection events to `devd`.
- **Text**: `/dev/sndstat`'s lines and `dmesg`'s attach lines, which tools parse. The desktop
  parses the sentence a machine with no device prints.

A virtual channel is a stream on the device's mixer. `dev.pcm.N.play.vchans` limits how many
exist. Bit-perfect mode is an exclusive stream (C9). What `sndstat` reports per channel (process,
command, volume, format) comes from the stream's own fields.

### 5.2 Ground truth

`../freebsd-src` is 16-CURRENT, and `sound(4)` has changed quickly: `snd_dummy`, `sndctl(8)`,
and the `sndstat` nvlist requests are recent, and the sequencer is gone. Details this document
takes from the 16-CURRENT tree (32-bit float samples, the `SND` connection events, the test
list) are confirmed against 15.1 at A0. The reference is
**FreeBSD 15.1 as recorded** on the build server: node lists, `sndstat` text and nvlists,
`mixer(8)` and `sndctl(8)` output, the sysctl trees, and request results, for `snd_dummy` and
for `snd_hda` under bhyve, kept in `tests/corpus/freebsd/sound/`. Recording it is the first work
of the first stage (§11 A0).

**Recorded so far (2026-12-10):** `tests/corpus/freebsd/sound/` (README there), from `cargo xtask --remote freebsd-record --sound`: the no-device text, `snd_dummy` and `snd_hda` attach, the tools, the sysctl and widget trees, and the list of 15.1's own `sys/sound` tests. Request results are in (`soundreq-*.txt`: file operations, the `SNDCTL_DSP_*`, `SNDCTL_*INFO` and `SOUND_MIXER_*` requests with their return values and `errno`s, from `tests/corpus/freebsd/sound/soundreq.c`). The rest is in too (`soundflow*.txt`, `kyua-sound-results.txt`): the `sndstat` nvlist requests, sync groups, triggers and readiness with data flowing, `mmap`, capture, a device unloaded under an open channel with the `devd` events, and 15.1's own `sys/sound` tests (10 of 10 pass on `snd_dummy`). Unplug of a non-module device waits for the A2 vehicle. bhyve needs a host back end before its HD Audio device has a codec.

### 5.3 Where exact behavior is in question

1. **Reported delay.** FreeBSD's delay request leaves out the mixing parent's buffer. With G4
   the engine knows the true figure. Proposal: report the true delay, and list it as a
   deviation. Clients use this number to synchronize sound with picture, and the request's
   definition is the true delay. Settled in [ADR-0035](adr/0035-sound-engine.md) decision 4 (proposed).
2. **Following the default device, and surviving a detach.** On FreeBSD a channel stays on the
   unit it opened and fails when that device goes. Proposal: `hw.snd.follow_default` (new), off
   by default so behavior matches FreeBSD exactly, and turned on by the desktop's profile, where
   it is then a listed deviation. Settled in ADR-0035 decision 5.

---

## 6. The native face (`/dev/sound`)

### 6.1 Streams

`open("/dev/sound")` gives a control descriptor. A request on it creates a **stream descriptor**
for a device (or "the default"), a direction, a format, and a requested period. The descriptor
supports:

- `mmap` of the **ring** (read-write) and of the **stream page** (read-only: the device clock,
  the ring's engine-side position, the next cycle's deadline, underrun counts);
- a wake once per cycle, by `kqueue` or by a `_umtx_op` wait on a word in the stream page, so a
  client's real-time thread sleeps and wakes with no other system call;
- start, stop, drain, and gain requests.

A client's steady state is: wake, read the clock, write samples into the ring, advance its
position, sleep. No system call moves audio.

**As built (A3).** The tree's devfs has no way for a request to make a descriptor, so the create
request *binds the descriptor it is made on*: `open("/dev/sound")` is a control descriptor until
`SNDIOC_CREATE` makes it a stream (one stream a descriptor); the others' requests (list, gain,
move) work on any descriptor and name a stream by identity. One block holds the stream page,
a page the program writes (its position), and the ring; one `mmap` maps all three (the pages'
direction is by contract: the engine writes only the stream page, reads only the program's
position, once a cycle, and bounds it, so a program that scribbles hurts only itself). The wake
is `kevent` on the descriptor (`EVFILT_WRITE` for playback, `EVFILT_READ` for capture and taps),
ready when a period of frames is due; the `_umtx_op` wait on a word of the page is not done. The
layouts are in `sys/sound/include/abyss_sound.h`; the engine side is `sys/sound/src/native.rs`
and the face `kernel/src/sound_native.rs`. A tap whose device leaves moves with the others to
the default device. Left for later: `kqueue` on the control descriptor for changes of the graph
(C10), the Rust client library, the clock's rate estimate (the page carries the device's frame
count and the time of the cycle that moved it, and the nominal deadline).

### 6.2 The graph, visible

Requests on the control descriptor enumerate devices, streams, and their latencies and formats;
`kqueue` on it reports changes (C10). This is `sndstat`'s content with identities that stay
stable while things move.

### 6.3 Control and privilege

- **Own streams**: always controllable.
- **Others' streams** (gain, mute, move): the same user, or a holder of the privilege the
  desktop's settings helper runs with; never across jails, except from a parent jail.
- **Devices** (aggregates, default, format): the privilege that owns `hw.snd.default_unit` on
  FreeBSD.
- **Taps and capture**: a tap on another program's stream, or on a device's mix, needs an
  explicit privilege. Whether capture from a microphone needs consent beyond permission on the
  device node is a desktop policy question, and the kernel's part is §12 question 4.
- Request structures follow the rules [GRAPHICS.md](GRAPHICS.md) §2 adopted: sized, with
  shorter callers zero-extended and longer ones required to have zero tails, so the interface
  can grow.

### 6.4 Who uses it

- **The desktop**: Scoria's mixer widget, quick settings, and stream buses (C4, C5, C10).
  Adopting `/dev/sound` is a change in `desk/`, weighed with [DESKTOP.md](DESKTOP.md) §14
  question 4 (stream audio without `virtual_oss`).
- **The Windows games runtime**: the audio endpoint of [WINDOWS-GAMES.md](WINDOWS-GAMES.md)
  §7.5 is a native stream. Its event-driven mode is the per-cycle wake, and its position and
  latency queries read the stream page. This answers the question that document left here.
- **Low-latency programs**: a JACK or PipeWire back end over native streams is possible and is
  the ports' business. Their Open Sound System back ends work from the first stage.

A small client library in Rust, with a C interface, wraps the requests. Where it lives is the
userland question M-U already has.

---

## 7. Drivers

### 7.1 The class

A sound device is usually an **aggregate of drivers**, as a display is in GRAPHICS.md §7.2: a
controller that moves samples (a High Definition Audio controller, or a serial audio port with a
direct memory access (DMA) channel), one or more codecs that convert and route them, and sometimes a clock provider or
an amplifier. The class traits are:

- `PcmHw`: hardware streams with their formats and period limits, start and stop, and the
  position read the clock needs. Its cycle-path methods take `IoCycleCx`.
- `MixerHw`: the controls a codec exposes, mapped onto FreeBSD's mixer device names.
- `JackHw`: presence detection, feeding the connection events and rerouting.

Drivers are `forbid(unsafe)` and use the DMA layer's buffers for hardware rings.

### 7.2 Order

| Order | Driver | Hardware | Baseline | Why here |
|---|---|---|---|---|
| 1 | `snd-dummy` | None | FreeBSD 15.1 `snd_dummy` | The whole `sound(4)` face with no hardware; what the kyua sound tests and the desktop's volume collector need first |
| 2 | `hda` controller + generic codec (`drivers/sound/hda/hw`) | QEMU `ich9-intel-hda` with `hda-duplex`, on both instruction sets; bhyve's `hda` | FreeBSD 15.1 `snd_hda` | The QEMU-first vehicle: QEMU writes what was played to a file, and bhyve gives the performance baseline. FreeBSD 15.1 has no virtio sound driver, so there is nothing to compare one with |
| 3 | `hda` on metal: Realtek codecs, analog | X870E (`1022:15e3`), Z690-A (ALC897) | `snd_hda` on the same machine | The desktop's metal target |
| 4 | Digital audio over DisplayPort and HDMI | The RDNA2 outputs: X870E (`1002:1640`), Z690-A (`1002:ab28`) | `snd_hda` with `drm-kmod` | Needs the display driver to hand over the monitor's audio capabilities; follows M-G.6. The X870E's NVIDIA card (`10de:22bc`) waits for a display driver, as GRAPHICS.md §13 question 1 defers it |
| 5 | `uaudio` (USB Audio Class 1 and 2) | Any | FreeBSD `snd_uaudio` | Needs isochronous transfers, which [USB.md](USB.md) left out. The first consumer of §4.5's converter |
| 6 | `sky1-audio`: the High Definition Audio controller and ALC269VC, then I²S serial audio with the DMA-350 into the DisplayPort transmitters | Orange Pi 6 Plus | None: FreeBSD has no driver | From `specs/sky1-audio`. The specification marks the signal processor optional, so the first driver leaves it in reset |

The controller slice of row 2 landed ahead of A0 and A1 (2026-11-24): `drivers/sound/hda/driver` has `hdac`, `hdacc`
and `hdaa` attach in QEMU (`x86_64-audio`, `aarch64-audio`), with the controller's rings polled, no streams, and the
widget graph read through `drivers/sound/hda/hw`. Output streams followed (2026-11-25): a polled, looped test tone
(`dev.hdaa.N.tone`) plays through a codec's output pin, verified in QEMU on both architectures and through the
Radeon's HDMI codec on the X870E (row 4's hardware path; GRAPHICS.md §16.11). The mixer, input streams,
interrupts, and `pcmN` wait for the engine.

High Definition Audio codecs are parsed the way FreeBSD's `hdaa` does it: walk the widget graph,
group pins into associations, and derive devices and mixer controls from them, with per-board
corrections as data. The device names, `dev.hdaa` trees, and `sndstat` lines must match
`snd_hda` on the same hardware.

---

## 8. Crates

| Crate | Contents | Tested | `unsafe` |
|---|---|---|---|
| `lib/pcm` | Formats, channel matrix, volume, equalizer, mixing, rate conversion, the clock filter | host, fuzzed | **forbidden** |
| `drivers/sound/hda/hw` | Verb encoding, widget graph, pin and association parsing, board corrections | host, against codec dumps | **forbidden** |
| `lib/base/abi` (extended) | `soundcard.h` and `sndstat` layouts and request numbers; the native interface's structures | host, `abi-check` | forbidden |
| `sys/sound` | Streams, graph snapshots, the cycle, device clocks, aggregates, taps, the class traits | host (engine under a simulated device), kernel | small (rings, mapped pages) |
| `kernel/src/sound/` | Device nodes for both faces, `sndstat`, sysctls, `devd` events, privilege checks | kernel (`#[ktest]`), QEMU | minimal (user access) |
| `drivers/snd-dummy`, `drivers/sound/hda/driver`, `drivers/uaudio`, `drivers/sky1-audio` | Hardware | QEMU, hardware | **forbidden** |

---

## 9. Testing

| Layer | Method |
|---|---|
| **Layouts** | `cargo xtask abi-check` for `soundcard.h` and `sndstat` against FreeBSD 15.1's headers |
| **Signal processing** | Host tests in `lib/pcm` against recorded FreeBSD outputs and distortion bounds (§4.6) |
| **Engine** | `sys/sound` runs on the host under a simulated device with a scripted clock: underruns, rerouting with no lost or repeated sample, aggregate drift, snapshot replacement under load |
| **`sound(4)` face** | Differential against the recorded corpus (§5.2). FreeBSD's own tests through kyua, compared with 15.1's results as every suite is (16-CURRENT has `tests/sys/sound` with read and write, `mmap`, polling, `sndstat`, and hot unload; which of them 15.1 has is recorded at A0). Unmodified `mixer`, `sndctl`, and `beep` |
| **End to end in QEMU** | Play known signals through the emulated controller with QEMU's file back end; check the file for level, frequency, channel order, and gaps. Capture content needs a back end that supplies a known signal (A2) |
| **Ports** | `sox`, `mpv`, and Firefox's cubeb back end play under the desktop in QEMU |
| **Hot plug** | Detach and attach a device under playback in QEMU through the driver model (C5), and unplug a USB device once `uaudio` exists: no panic, no leaked buffers; the stream continues or fails according to `hw.snd.follow_default` |
| **Robustness** | Request fuzzing on both faces; hostile codec responses in `drivers/sound/hda/hw` |

Tests that depend on wall-clock timing are not compared with FreeBSD's results, by the standing
rule. Timing is measured in §10.

---

## 10. Performance

Components ([ADR-0014](adr/0014-performance-parity-per-component.md)), each against FreeBSD
15.1's `sound(4)` on the same machine (in bhyve with its emulated controller, then on the X870E
and the Z690-A):

- `snd.write`: processor time per second of audio played through `/dev/dsp`, with and without
  format and rate conversion;
- `snd.mix`: the same with 1, 8, and 64 concurrent streams on one device;
- `snd.record`: capture, likewise;
- `snd.ctl`: mixer and `sndstat` request rates;
- `snd.open`: open, configure, first sample, close.

Diagnostics, not gates: round-trip loopback latency on hardware, the smallest period that runs
an hour with no missed cycle while the system is loaded, and native-stream cost against
`sound(4)` for the same work. FreeBSD has no counterpart to native streams, so they are
measured against the `sound(4)` path here, and against published macOS figures only as context.
Where FreeBSD has no driver (Sky1), results are recorded under whatever rule GRAPHICS.md §13
question 7 arrives at.

---

## 11. Prerequisites and phasing

| Needs | From | For |
|---|---|---|
| `devd` events, device nodes, sysctl trees, `kqueue` | Done (P3 to P6) | A1 |
| `mmap` of a device node's buffer by an unprivileged client | To confirm in the tree (`sys/drm` maps buffers; the general device path is unverified) | A1 (`sound(4)` `mmap`), A3 |
| `mac_priority`, for unprivileged real-time threads | M-D.2 | A3 on the desktop |
| Isochronous transfers in the xHCI driver | USB track, unscheduled | A5 |
| Runtime power management | DRIVER-MODEL.md §8 | A4 (idle devices) |
| The display's audio capabilities from the graphics driver | M-G.6 | A4 (digital outputs) |

| Stage | Work | Exit criterion |
|---|---|---|
| **A0** | FreeBSD 15.1's behavior recorded (§5.2); the ADR with §12 questions 1 and 2 | The corpus exists; the ADR is accepted |
| **A1** | `lib/pcm`, `sys/sound` (streams, graph, cycle, mixer, the device clock driven by `snd-dummy`'s timer), the `sound(4)` face, `snd-dummy` | `mixer`, `sndctl`, and `cat /dev/sndstat` match the corpus; FreeBSD's sound tests match 15.1 under kyua |
| **A2** | `drivers/sound/hda/hw`, the `hda` driver, clocks from hardware position | In QEMU on both instruction sets, a played signal arrives intact in the file QEMU writes; capture is opened, configured, and read (a known input signal needs a QEMU back end that supplies one, to find at A0; if none, capture content is first checked in bhyve or at A4); `snd.*` within the gate in bhyve |
| **A3** | The native face: streams, the stream page, control, rerouting, taps | A native test client plays in QEMU with one wait and no other system call per cycle; a second test client sets the first one's gain and moves it; detaching the device under playback (a driver-model detach, since the tree has no PCI hot unplug) moves the stream to `snd-dummy`; a tap equals the mix |
| **A4** | Metal: Realtek codecs, jack detection, idle power; digital outputs once M-G.6 has the RDNA2 driver | Analog sound on the X870E and the Z690-A, with `sndstat` and the mixer matching FreeBSD on the same machine: M-D.4's built-in audio. Sound over the RDNA2 DisplayPort output when M-G.6 is there |
| **A5** | `uaudio`, the asynchronous converter, aggregates | A USB headset works and survives unplugging; an aggregate of two devices holds alignment |
| **A6** | `sky1-audio`; raw MIDI | Sound from the Orange Pi 6 Plus's jack and over DisplayPort; a USB MIDI keyboard is readable as on FreeBSD |

**A4 status (2026-12-12): closed for the AMD box by the user's ruling; the analog and HDMI/DisplayPort devices match FreeBSD on the X870E, and the rear output was heard and captured (the list at the end says what stays open).** `sysctl dev.hdaa.0`, `.1` and `.2` (all 1036 lines of node text, pin configurations, quirks, `gpio_*`) are identical to stock apart from `tone` (ours, a diagnostic) and the values being read-only here (FreeBSD lets root write the pin configurations, quirks, `gpio_config` and `reconfig` to reprocess the group; this driver does not reprocess one with sound devices attached). `hdaa`'s `%pnpinfo` and `%location` are FreeBSD's too. The `gpio_state` values are as old as one jack-poll round (250 ms).
`drivers/sound/hda/hw/src/afg/` is a pure model of FreeBSD's `hdaa_configure()` (widget parse, controls, the
`disable_*` passes, associations, the traces, channels, names, sound devices, mixer assignment, pin controls, and each
mixer's levels as attach leaves them), and of what a mixer change or a plugged-in jack does afterwards (`set_level`,
`set_recsrc`, `presence`: the headphone redirection and the automatic recording source). Given the widget inputs of the
three codecs of the X870E it reproduces what stock FreeBSD 15.1 printed for them on the same machine: every widget's
state, association, OSS names, connections and pin control, the eleven sound devices' names and locations, and all
eleven mixers (`cargo test -p hda`; the dumps are `tests/corpus/x870e/freebsd/alc1220-full.txt` and `hdmi-full.txt`).
The driver runs on it: `hdaa` commits the configuration to the codec (power, selectors, amplifiers, pin controls,
external amplifiers; later only what changed), makes one `pcm` per sound device the configuration names, and a mixer
change goes through the configuration to the amplifiers. The engine grew what that needs: per-control starting levels,
whether the engine or the hardware applies `pcm`, whether a device plays and records (`sndstat`, `mixer(8)`'s mode,
the audio information), FreeBSD's default-unit rule (`pcm_best_unit`; choosing one by hand stops it), and `dev.pcm.N`
in FreeBSD's order with its `nid=` location and buffer size.

On the box (stock key and AbyssBSD side by side, 2026-12-11/12): `sndstat` lists the same eleven devices with the same
modes and the default on the analog device (`hw.snd.default_unit` 8); `mixer -f /dev/mixerN` for all eleven is
identical to stock (the first three NVIDIA devices read 0.40 for a while only because `/etc/rc.d/mixer` restored a
level the old driver had saved; with the saved state cleared they read 1.00 as stock does); `sysctl dev.pcm.8..10` is
identical but for the PCI bus number in `%parent`. Two seconds of tone through `/dev/dsp8` take 1.93 s with nothing in
the log. The QEMU cases (`audio`, `audio-file`, `native`, both instruction sets) pass on the new driver.

Jack detection polls (a thread per function group, every 250 ms, over the pins that can sense a plug): the driver has
no interrupt, where FreeBSD takes unsolicited responses and polls only the headphone pin. A change goes through
`presence`, is written to the codec, moves the recording source in the engine's mixer, is logged when booted verbose
(`HDA_BOOTVERBOSE`), and queues the `SND CONN` event for `devd` when this codec has the default unit. The twelve pins it watches on the
box (four on each codec) all read "disconnected": nothing is plugged into the analog jacks or the display outputs.

**A5 plan (2026-12-12).** Two parts that do not depend on each other, so the one that needs no hardware goes first.

*Part 1, the engine (host tests).* The asynchronous converter: a stage that takes samples written at one device clock's rate and delivers them at another's, retuned continuously by the measured ratio of the two clocks (`DeviceClock`'s filtered rate), with `lib/pcm`'s `Resampler` as the kernel and a smoothing loop so the ratio moves slowly (no audible pitch steps) and the fill of the stage's ring is held near half. The aggregate (section 4.5): a node whose channels are its members' side by side, one member the clock. Exit for the part: on the host, under the simulated device with a scripted clock, two members with a deliberate rate offset (the C6 test: 100 ppm and 1000 ppm) stay within one sample of each other over an hour of simulated time, with no repeated or dropped sample outside the converter's own correction, and a member that leaves is replaced by silence without stalling the cycle.

*Part 2, USB.* (a) Isochronous transfers: a `Transfer` that carries a list of frame lengths, one isochronous transfer descriptor per frame (xHCI 1.2 section 4.11.2.5), started as soon as possible and then continuing, with the actual length of each frame given back; the Isoch TRB, its TBC and TLBPC burst fields, the endpoint context's interval and burst fields (already present in `hw/src/context.rs`) and the missed-service and ring-underrun codes. Reference for behaviour: FreeBSD's `xhci_setup_generic_chain` isochronous branch and `usb_isoc_time_expand`. (b) `drivers/uaudio`: USB Audio Class 1 first (QEMU's `usb-audio` is class 1), class 2 after; descriptor parse into alternate settings, the streaming interface selected by rate and format, the feedback or adaptive endpoint as the device clock, the device clock fed to the engine by the frames moved, hot unplug as a driver-model detach. Exit for the part: a QEMU guest on both instruction sets plays a tone through `usb-audio` and the file QEMU writes holds it; unplugging (`device_del`) under playback leaves no panic and no leaked buffers; on the X870E, any USB headset or digital-to-analogue converter plays, and unplugging it mid-stream is clean.

**A5 progress (2026-12-12).** Part 1's pure pieces are in `lib/pcm`: `async_rate` (a Catmull-Rom converter whose ratio is set per call, and the servo that holds a FIFO at a target fill: critically damped, anti-windup, limited to 3000 parts per million and 20 per update) and `aggregate` (a master that passes through and followers that go through a converter and FIFO, both directions, leaving and rejoining), with host tests against clocks off by up to 1000 parts per million: the fill settles within 24 frames, a ramp signal shows no lost or repeated frame, and the standing offset is learned. Not yet done for part 1: wiring an aggregate into `sys/sound` as a device (the registry, the sound devices' channels and the clock page). For part 2, the user plugged a Creative Sound Blaster X-Fi Go! Pro (`041e:30dd`, full speed, four interfaces, class 1 audio) into the X870E; its descriptors are in `tests/corpus/x870e/usb/xfi-go-pro-descriptors.txt` as the class parser's fixture, and it comes with a line-out to line-in cable for the capture loopback.

**A5 part 2 on the real stick (2026-12-12).** The USB stack has alternate settings (`HostController::reconfigure`, `UsbDevice::set_interface`: endpoints dropped and added as two commands, as the controller requires) and isochronous transfers (`Transfer::isochronous`: one transfer descriptor per frame, the per-frame lengths back in `IsocActual`; the xHCI driver builds Isoch TRBs with burst counts, the frame identifier and start-isochronous-as-soon-as-possible). `uaudio` parses the class descriptors itself, picks the best rate both directions have (the X-Fi Go! Pro has only 44.1 kHz, so it runs at that and the engine's `vchanrate` says so), follows the unit chain from the stream's terminal (selector units, feature units: unmuted, volume at the maximum) and follows the device's feedback endpoint for playback. In QEMU, `usb-audio` plays through it into a checked file (case `x86_64-uaudio`; QEMU's device is playback only). On the X870E, a full-scale 440 Hz tone played on the stick came back through the line-out to line-in cable at exactly 440.0 Hz in both channels, with the tone carrying 47.3 of the 48.0 root-mean-square counts (no visible distortion). The returned level is about 50 decibels below what was sent (30000 out, about 90 back), with both feature units at their maximum: that is the stick's analog stage or the cable, not measured against stock FreeBSD. A control request the device does not support stalls the default pipe, which is now reset so the next request runs.

**A5 status (2026-12-12): the exit criterion is met.** The user accepted the X-Fi Go! Pro stick as the USB headset.

- *The headset.* It plays and records (a tone through a line-out to line-in cable). Removing a device wakes every open channel, whose read or write then fails with `ENXIO` (QEMU case `x86_64-uaudio-unplug`, which pulls the device out with `device_del` under playback). On the X870E the stick was pulled during playback: the write failed with "Device not configured", and plugged in again it attached, played and recorded.
- *Aggregates* (`sys/sound`'s `aggregate`). A `pcm` with no driver whose channels are the members' side by side; the first member's cycles are its clock, the others go through `lib/pcm`'s converters (at the ratio of their rates, trimmed by the servo). The clock member is delayed by the followers' target fill; followers take nothing until the clock runs and shed surplus priming silence; each driver declares how far ahead of its hardware it queues and the aggregate delays the members that queue less; a stopped stream drains. A member that leaves is silence (marked `(gone)`), the same device plugged in again takes its place back, and the aggregate goes with its first member. It is made and removed with `kern.abyss.snd_aggregate` (`pcm8,pcm11`, `-pcm64`), an AbyssBSD addition, root only.
- *Alignment held, measured at the jacks* on the X870E: the Realtek codec (48 kHz, the clock) and the stick (44.1 kHz), a click a second to both, each output in turn cabled to the Realtek's input. The stick's clicks lay within 10 samples (0.2 ms) either side of the codec's for five minutes, with no drift, and again after the stick was pulled out and plugged back in. An earlier run started 0.4 ms apart.
- *What the measurement corrected.* With `uaudio`'s queue taken as 24 ms the stick played 11.6 ms late; and the servo, reading a ring whose fill swings by hundreds of frames with the two drivers' bursts, held it 12 frames low in the model and on hardware crept by 1 ms over five minutes. The servo now smooths what it reads, and `uaudio` declares 33.5 ms.
- *Other evidence.* Host tests with clocks off by up to 1,000 parts per million; QEMU cases `x86_64-uaudio-aggregate` and `aarch64-uaudio-aggregate` (two USB devices, each member's tone found in its own file).
- *Levels.* A capture feature unit is left at 0 decibels: its top, +6 dB on the stick, clips a line signal.

**Limits:** alignment was measured with one pair of devices; `uaudio`'s 33.5 ms is calibrated on that stick, and another device's own delay will differ by a little (the class's `bDelay` is not read). Capture through an aggregate is not compensated for the drivers' queues and was not measured. The mixer's `vol` and `rec` work in the engine, not as the device's feature units; 24-bit samples and rate changes on request are not offered.

**Left in A4, honestly.** (1) Done on 2026-12-12: the rear analog output was heard on headphones on stock FreeBSD and on this driver (a steady 440 Hz tone), and a line-out to line-in cable captured it through `/dev/dsp8`: silence, then a clean 440 Hz sine of constant amplitude with no 1 kHz leakage, then silence. The front headphone jack is silent on stock FreeBSD too (same tone, same volume), so that is the board's front panel and not this driver. The mixer volume matters: at 0.30 the DAC gain is about 45 dB down, which is inaudible; mind this when testing by ear. A plug event was watched live on the rear line-out (nid 20): with `debug.bootverbose=1` the log showed `Pin sense: nid=20 (disconnected)` then `(connected)`, as FreeBSD's does, now with its `sense=` word too. (2) The Z690-A has not been run. (3) `dev.hdac.N.polling` and `pindump` are not there: the driver has no interrupt, so it always polls
(FreeBSD's `polling` would read 1, not its default 0), and `pindump` needs the live pin states. (4) Channels are fixed at 48 kHz, 16 bits, stereo (FreeBSD's `hdaa` offers more; the engine's
feeders convert), and the channel matrix FreeBSD only reports is not. (5) Idle power waits for runtime power
management (v1.0 deferred it) and the digital outputs over the RDNA2 driver wait for M-G.6.

**The OptiPlex 3060 (2026-12-24).** The Dell's Realtek ALC255 and Intel HDMI codec sit on one controller, and
comparing them with stock 15.2 on the same machine found five faults, all fixed:

- `disable_crossas` cut the inputs of the shared beep mixer (FreeBSD allows any input to it), which lost the
  `speaker` and `igain` controls and left `vol` at 85 where FreeBSD has 71. Both codecs are host-test fixtures now.
- Every device of a controller used its first output stream, so only one could play at a time. Streams are allocated as
  `hdac_stream_alloc` does, bidirectional ones included.
- Closing a sound device dropped what was queued. It plays first, as `chn_flush` does; `x86_64-audio-file` and
  `aarch64-audio-file` end their tone with a plain close to keep it so.
- `SNDCTL_DSP_SYNC` returned when the queue was empty, up to 40 ms before the hardware had played it.
  It and the close now wait for the driver's lead and 25 ms more; a 10-second tone takes 10.03 to 10.06 s (stock 10.03).
- The end of every playback counted as an underrun, and `SNDCTL_DSP_GETERROR` did not clear the counts.

Left out on purpose: FreeBSD's main branch (not 15.2) writes undocumented coefficients to the ALC255, which its comment
says come from Linux. The front headphone jack is a deliberate difference: the firmware groups it with the internal speaker, whose only
converter the line-out has, so stock drops both and the jack is silent. `pin_groups` puts it with the line-out, as
`hdac_pin_patch` does for other machines, and the tone was heard on it. The line-out was heard too, and the switch to it on unplug.

Sound over HDMI came the same day, with `i915kms` telling the codec of the monitor (docs/INTEL-GPU.md). `pcm` now
does for an HDMI or DisplayPort pin what `hdaa_audio_setup` does at each start of a stream: the channels' slots, their
count, and the audio info frame. Until then only the Radeon's test tone sent one.

**A1 is done (2026-12-10).** `lib/pcm`, `lib/data/nv`, `sys/sound`, `kernel/src/sound.rs` (the nodes, `sndstat`, sysctls, events), and `drivers/sound/dummy`
(`snd_dummy`, loaded by name with `kldload` as `hidraw` is). The requests match the recordings (`soundreq` and `soundflow` run on AbyssBSD diff clean but for
fresh mixer levels and a `system()` step the boot shell cannot run); `tests/user/sound.c` passes on both instruction sets; the `sound` differential scenario
(`mixer`, `sndctl`, `cat /dev/sndstat`) matches FreeBSD's output; and `sys/sound`'s ten cases pass under kyua, as they do on 15.1 (both guests load `snd_dummy` through
`kld_list`; the baseline's lines for the five cases that need it were re-recorded with it loaded: `cargo xtask --remote kyua --only
sys/sound` reports 10 of 10, no unlisted failures). The `sound` differential scenario matches on x86_64 (bhyve) and
aarch64 (QEMU). `ABYSS_BOOT_EXTRA=snd_dummy_load=yes` loads the module at boot for the shell cases.

**A2 (2026-12-11), what is in and what is not.** `pcm` on `hdaa` (`drivers/sound/hda/driver/src/audio.rs`): the output and input
paths are found in the widget graph, the mixer is built from them (`vol`, `pcm`, `line` or `mic`, `rec`, starting at FreeBSD's
40, 100, 100, 100 percent), and a thread runs the engine's cycle from each stream's link position (output kept 40 ms ahead,
input taken as it is captured; the two directions cycle on their own clocks, `Pcm::cycle_play` and `cycle_rec`). It is polled at
4 ms while a stream runs, not interrupt driven; the hardware buffer is 16 KiB in four fragments, where FreeBSD's is 512 bytes
with an interrupt per block (a recorded deviation in compat-deviations.md). `sndstat`, the mixer and the request results on
QEMU's `hda-duplex` match FreeBSD's recordings (`soundreq-default.txt`, `soundflow.txt`) except the hardware buffer's size and
the lines that are about the other device in the recording (`snd_dummy` was loaded as `pcm1`) and the `cat` that needs a shell.
The audio boot cases: `{x86_64,aarch64}-audio` (duplex codec, null back end) play, configure and read capture
(`tests/user/hda.c`); `{x86_64,aarch64}-audio-file` (output-only codec writing a WAV file) check that the signal arrives
whole: the marker, 38,400 frames of a 1 kHz left and a 2 kHz right sine, every sample exact (`xtask/src/audiocheck.rs`). Capture
content is not checked: QEMU's file back end has no input, and the null one gives silence.

The `snd` performance suite (`cargo xtask --remote perf --suite snd`, `ubench snd`) measures, on `snd_dummy` loaded in both
systems, what needs no real time to pass: `snd.ctl`, `snd.sndstat`, `snd.open`, and `snd.write` (the write call filling a
channel whose trigger is off). Processor time per second of audio, `snd.mix` and `snd.record` need a paced device and, for
the HD Audio device, bhyve's `hda` with a host sound back end (the user's decision, see
`tests/corpus/freebsd/sound/README.md`); they are not measured yet.

First `snd` run (2026-12-11, bhyve, 10 runs a side, exit/p11-121-g57d6735d): geometric mean 0.260, gate passed. `snd.ctl` 1.179 (the
mixer request pair, a diagnostic; not yet looked into), `snd.sndstat` 0.706, `snd.open` 0.064, `snd.write` 0.086. The last two are
far under FreeBSD's, which is a reason to check what each side's write and open do before trusting the size of the win.

**A3 (2026-12-11).** The native face is in: `/dev/sound` (mode 0666), streams for playback, capture and taps, rerouting
(explicit, on a change of the default, and when a device leaves: `registry::remove` moves the streams, taps with them,
in one step so no cycle of the new device sees some and not the others), gain and move on others' streams for the same
user in the same jail or with the driver privilege, taps only with it. Host tests: eight in `sys/sound` (play and
position, a lying position, gain, move, detach and orphan and return, tap equals mix, capture, the default). Boot cases
`x86_64-native` and `aarch64-native` (`tests/user/native.c`, in QEMU with the HD Audio codec as `pcm0` and `snd_dummy` as
`pcm1`): one client plays on `pcm0` and `ktrace` shows the system calls of a 27-wait window to be exactly 27 `kevent`s
and nothing else; the signal arrives whole in the file QEMU writes (the A2 check); a second descriptor sets the first's
gain (the list, the page and a tap show it) and moves it to `pcm1` and back, the first frame on `pcm1` being the one
after the last on `pcm0` (the tap's samples, one apart); another user is refused both; `devctl detach pcm0` under
playback moves the stream and the tap to `pcm1`, and a tap that held the ramp across the detach shows no jump. A tap
equals the mix byte for byte (host test) and within the mixer's rounding (QEMU).

A1 is all that M-D.3 waits on. A3 is what [WINDOWS-GAMES.md](WINDOWS-GAMES.md) stage W4 uses,
though the games runtime can start on the `sound(4)` face after A2.

---

## 12. Open questions (to settle in the ADR)

1. **Reported delay** (§5.3): the true figure, as a listed deviation. *Settled in ADR-0035.*
2. **Following the default device** for `sound(4)` clients (§5.3): off by default, on in the desktop's profile. *Settled in ADR-0035.*
3. **`virtual_oss` and `cuse`.** FreeBSD 15.1 ships both. Unmodified `virtual_oss` would need
   `cuse` in the kernel. Is it wanted for compatibility once the engine does natively what it
   was used for?
4. **Capture consent.** What the kernel offers the desktop's permission model: a second device
   node for capture, a privilege, or a hook in the MAC framework when that arrives.
5. **A deadline class in the scheduler.** `rtprio` is enough to start. Whether client threads
   should declare their cycle deadline to `sys/sched`, as macOS's time-constraint threads do,
   depends on what the missed-cycle diagnostics show.
6. **MIDI timestamps**, and whether MIDI gets a native face at all.
7. **Signal processors.** The Sky1's HiFi5 and the Q8B's audio processor can mix and process in
   hardware. The graph leaves room for a device whose mixer is offloaded. Whether to use them is
   a question for when a board needs it (the Q8B's audio appears to run through its processor;
   to confirm from `specs/qcom-sc8280xp`).
8. **Per-jail devices.** Whether a jail sees the host's devices, a subset, or an aggregate made
   for it, and how that fits jails such as the Windows games runtime's.

---

## 13. While the Orange Pi is away (2026-12-10)

The Orange Pi 6 Plus is lent to VectraOS, so A6 cannot start. What the rest of the stages need, and
where each can be developed and checked, from what the tree and the captured corpus
(`tests/corpus/x870e/`) show. The X870E's audio was listed live on 2026-12-10, read-only, over `ssh` to `root@192.168.0.15`,
which was booted into stock FreeBSD 15.1 (`fbsd-bench`; identity checked by CPU and the two NVMe
models): `tests/corpus/x870e/freebsd/sound-probe.txt` holds the `dmesg` lines, `/dev/sndstat`, `mixer`,
`hw.snd.*`, the `dev.hdaa.N` widget trees, and `usbconfig list`. Reaching the box stays the user's call
(CLAUDE.md).

**Verified on the box, under stock `snd_hda`** (the same-machine baseline A4's exit asks for, so no reboot
is needed for it): `hdac0` NVIDIA `10de:22bc` with four `pcm` (HDMI/DP 8ch, `pcm0` to `pcm3`); `hdac1`
Radeon `1002:1640` with four (`pcm4` to `pcm7`, "ATI R6xx (HDMI)"); `hdac2` Ryzen `1022:15e3` ("AMD Raven
HDA Controller") with the Realtek ALC1220 as `pcm8` Analog (play and record, the default unit), `pcm9`
Front Analog Headphones (play), `pcm10` Rear Digital (play, SPDIF optical, pin `0x1e`). The mixer on
`pcm8` shows vol, pcm, speaker, mic, mix, rec, igain, ogain and monitor. The USB side has only a keyboard, a
mouse, a Wi-Fi/Bluetooth dongle and an ITE device: **no USB audio or MIDI device is attached now.**

**What the X870E has** (corpus `linux/lspci.txt`, `linux/dmesg.txt`, `abyssbsd/devinfo.txt`): three
High Definition Audio controllers, all of which attach today (`hdac0` to `hdac2`, each with `hdacc`
and `hdaa`).

| Controller | Codec | Today | Can be tested here |
|---|---|---|---|
| `1022:15e3`, the Ryzen's | Realtek ALC1220: one line out (pin `0x14`), one headphone (`0x1b`), rear and front mic (`0x18`, `0x19`), a digital out (`0x1e`) | Attaches and the widget graph is read; no stream has been run through it | Streams, mixer controls, jack sense, rerouting between line out and headphone (A4 row 3). The part that needs a person or a cable is hearing or capturing the analog output |
| `1002:1640`, the Radeon 610M's | Radeon HDMI codec | **Plays**: a 1 kHz tone through the Dell ST2421L's audio-out, clean at 1080p60, 720p60 and 640x480 (GRAPHICS.md §16.11) | The digital path with its monitor's capabilities (short audio descriptors, speaker allocation, the codec's ELD buffer, which a test can read with no one present); audio following a mode set |
| `10de:22bc`, the RTX 4070's | NVIDIA HDMI codec | Attaches | Nothing past attach: it waits for a display driver for the card (GRAPHICS.md §13 question 1) |

The box also has AMD xHCI controllers with real USB 3 ports, which A5 needs.

**By stage** (the vehicle for each stage is already in §9):

| Stage | Where it goes on | What the X870E adds |
|---|---|---|
| A0 recorded behavior, ADR | The build server (stock FreeBSD 15.1 in bhyve with its `hda` device: `sndstat`, `mixer`, `sndctl`, `dev.hdaa`, FreeBSD's `tests/sys/sound`). The ADR is prose | The *same-machine* baseline that A4's exit asks for (`sndstat` and `dev.hdaa.N` for the ALC1220 and the Radeon codec under stock `snd_hda`): stock FreeBSD 15.1 is installed on the box's second NVMe (`fbsdroot`), booted once with BootNext. One boot, read-only, but it is the user's decision |
| A1 `lib/pcm`, `sys/sound`, `snd-dummy`, the `sound(4)` face | Host tests and QEMU only | Nothing: no hardware is involved |
| A2 the HD Audio driver on the engine | QEMU on both architectures (`x86_64-audio`, `aarch64-audio`; the file back end) and bhyve's `hda` for the performance gate | Nothing needed; a run on the Radeon codec is a cheap second opinion that interrupts and position reads behave on silicon |
| A3 the native face | QEMU. Its one outside dependency, `mac_priority`, is software (M-D.2) | Nothing |
| A4 Realtek codecs, jacks, digital outputs | **Needs the machine** | This is the stage the X870E is for. Automatic checks (no person): the mixer's amplifier gains read back through the verbs, pin sense changing when a cable is plugged, the HDMI codec's ELD matching the EDID, the hardware position advancing at the stream's rate, no underrun over a long play. The analog waveform itself needs a line-out to line-in cable, or a listener. Idle power waits for runtime power management (v1.0 deferred it) |
| A5 `uaudio`, aggregates | The USB audio class driver and its tests in QEMU (`usb-audio` on an xHCI controller). Isochronous transfers in the USB 3 driver come first, and QEMU can test them | Real isochronous timing on AMD's xHCI, with any USB headset or DAC plugged in; unplugging under playback |
| A6 `sky1-audio`, raw MIDI | The `sky1-audio` driver can be written from `specs/sky1-audio` and unit-tested on the host; it cannot be run. Raw MIDI and the USB MIDI class driver follow A5's USB work | A USB MIDI keyboard on the X870E's xHCI covers A6's MIDI exit ("a USB MIDI keyboard is readable as on FreeBSD"); the Orange Pi is needed only for its jack and its DisplayPort |

**So** A0 to A3 and most of A5 need no hardware, and the X870E is the vehicle for A4, for real
isochronous timing in A5, and for A6's MIDI half. Only `sky1-audio`'s running and its exit wait for the board.

**A6 on the board (2026-12-20).** The Orange Pi 6 Plus's analog codec plays: `sky1_audss` brings the
audio subsystem up and serves its clocks, `sky1_audss_rst` its resets, and `hdac` attaches on ACPI to
`CIXH6020` (whole-word register access, the command ring's read-pointer handshake, polled, DMA
through the controller's window, the board's codec verbs by `cix,model`). `hdacc0` finds the Realtek
ALC269 and `pcm0` drains at the stream's rate. One board finding the specification lacks: the
window's upper gigabyte does not work (rings at bus `0x7F00_0000` were fetched but drew no
response), so the driver uses its first gigabyte. Left for A6: DisplayPort audio (the I2S, DMA-350 and
signal processor path, specification 03), jack sensing by polling (02 §2.2.6), and raw MIDI.

**What would need the user:** booting AbyssBSD on the box (BootNext, then back) whenever A4 work needs it; what
is plugged into the ALC1220's jacks, and whether a line-out to line-in cable can join two of them; a USB audio
device and a USB MIDI keyboard for the A5 and A6 checks (none are attached). The A0 same-machine baseline no
longer needs a boot: it is in the corpus.

**The next piece of work that moves things**, in order: A0's corpus and ADR (host and build server); then A1,
which every later stage stands on.
