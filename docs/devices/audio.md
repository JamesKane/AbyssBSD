# Audio

Status: partly built

The kernel's sound engine, its two user interfaces (FreeBSD's `sound(4)` and a native stream interface), the driver
class and the drivers. Built: the engine, both interfaces, `snd_dummy`, HD Audio (`hdac`/`hdaa`), USB Audio Class 1 and
aggregates. Compressed audio, Bluetooth and effects hosting are out of scope; §11 lists what is designed and not built.

There is **one sound engine in the kernel, with two faces**. A `/dev/dsp` channel and a native stream are streams on the
same device, mixed once; there is no sound server and no second authority over a device.

References: FreeBSD 15.2 as recorded in `tests/corpus/freebsd/sound/`, `sys/dev/sound/`, `sys/sys/soundcard.h`,
`usr.sbin/{mixer,sndctl}`, `lib/libmixer`, and the clean-room specification `~/Projects/OS/chinese-wall/specs/sky1-audio`.

## 1. Goals and non-goals

### 1.1 Goals

| # | Goal |
|---|---|
| G1 | FreeBSD's sound userland runs unmodified: `mixer(8)`, `sndctl(8)`, `beep(1)`, `cat /dev/sndstat`, and ports that use the Open Sound System interface (cubeb, SDL, mpv, the sndio, PipeWire, PulseAudio and JACK back ends) |
| G2 | The capabilities of macOS's audio system (§3), offered natively, without a sound server |
| G3 | The I/O cycle cannot block or allocate. A late cycle is an audible defect |
| G4 | Time is first class: each device has a clock relating sample position to system time, and reported latency is the whole path's |
| G5 | Devices come and go: unplugging or changing the default never kills a stream that could continue, and never panics |
| G6 | Performance parity with FreeBSD's `sound(4)` on the same machine, per component |
| G7 | Drivers are safe Rust; signal processing is pure, host-tested library code |
| G8 | Both architectures from the first driver; nothing assumes a PCI sound card |

### 1.2 Non-goals

- A sound server (ports that are sound servers run as clients).
- ALSA or any Linux sound interface in the kernel. Linux programs use user-space libraries over the OSS interface.
- Effects hosting, spatial rendering and compressed formats. The engine carries linear samples.
- Bluetooth audio (there is no Bluetooth stack).
- FreeBSD drivers for hardware no reference machine has. Drivers are added for hardware in hand.

## 2. One engine, two faces

`sound(4)` stays the system's sound interface, and the native interface extends the same engine. A user-space server
over raw devices (the macOS and Linux shape) was rejected because emulated `/dev/dsp` needs `cuse` and never quite
matches, its death silences the machine, and mixing waits on the scheduling of an ordinary process. Two engines side by
side would be two authorities over one device.

**Additions only.** Everything new is reachable only through new names (`/dev/sound`, new `hw.snd.*` and `dev.pcm.*`
entries, new `devd` events). No existing request number, structure or default changes, and each addition is listed in
[deviations.md](../overview/deviations.md). A program that never opens `/dev/sound` cannot tell this system from
FreeBSD, except by the reported-delay rule of §5.3 (not built).

## 3. Capabilities, and how each is met

| # | Capability | Mechanism | State |
|---|---|---|---|
| C1 | Timestamped I/O cycles | Per-device clock of (sample position, system time, rate ratio), published in a mapped page | Partly: the stream page has the frame count, the cycle's time and nominal deadline; no rate estimate |
| C2 | Shared-memory I/O at periods of a few milliseconds | Native streams: a mapped ring, one wake per cycle (§6) | Built |
| C3 | Honest latency, per part | Latency carried per edge and summed (§4.3, §5.3) | Not built |
| C4 | See and set another program's volume and mute | Stream control through `/dev/sound` (§6.3) | Built |
| C5 | Streams follow the default; a device can leave under a running stream | Rerouting at a cycle boundary, ring kept (§4.4) | Built for native streams |
| C6 | Aggregate devices with drift correction | Asynchronous rate converters on the member clocks' ratio (§4.5) | Built |
| C7 | System and per-program capture taps, with consent | Tap streams, privileged (§6.3) | Built; consent is open (§12) |
| C8 | Real-time I/O threads with a known deadline | `rtprio`, `mlockall`; the deadline in the stream page | Unprivileged use needs `mac_priority`, not built |
| C9 | Exclusive, unconverted access | Bit-perfect mode and exclusive open, as FreeBSD's | Not built (`bitperfect` is only stored and reported) |
| C10 | Property listeners | `devd` events, and `kqueue` on `/dev/sound` for graph changes | `devd` built; `kqueue` on the control descriptor not built |
| C11 | Multichannel layouts, float samples, high rates | Formats, channel matrix and rate conversion in `lib/pcm` (§4.6) | Built |
| C12 | MIDI with timestamps | Raw MIDI devices as FreeBSD's | Not built |
| C13 | An idle device sleeps | No cycle without a running stream, then runtime power management | Runtime power management not built |

## 4. The engine (`sys/sound`)

### 4.1 Overview

```
 userland     mixer sndctl cubeb SDL mpv sndio …            desktop · games runtime · pro audio
 ────────────────┬──────────────────────────────────────────┬────────────────────────────────
 faces           │ sound(4): /dev/dsp* /dev/mixer*          │ native: /dev/sound
                 │ /dev/sndstat hw.snd.* dev.pcm.* devd     │ mapped ring and stream page, kqueue
 ────────────────┴──────────────────────────────────────────┴────────────────────────────────
 sys/sound       devices (Pcm) · channels (Dsp) · native streams · mixer · aggregates · registry
 lib/pcm         formats · channel matrix · volume · mixing · rate conversion · async converter
 drivers/sound/hda/hw   verbs, widget graph, FreeBSD's hdaa configuration model
 ────────────────────────────────────────────────────────────────────────────────────────────
 drivers         sound/dummy   sound/hda/driver (controller + codecs)   usb/uaudio
```

`sys/sound` has no `unsafe` and no kernel dependencies: host tests drive it with a driver that calls the cycle by hand.

### 4.2 Objects

- **Device** (`Pcm`, FreeBSD's `pcmN`): hardware streams with one clock, a mixer, and the channels and native streams
  running on it.
- **Stream**: a ring buffer, format, gain, state and owner. A `/dev/dsp` open makes a play or record channel or both; so
  does a native open.
- **Registry**: the devices, the default unit, and notifications to the kernel face (nodes, events).

### 4.3 The I/O cycle and the clock

- A driver calls `Pcm::cycle` (or `cycle_play` and `cycle_rec`, where the directions have separate clocks) once per
  hardware period from a thread: each running stream is pulled through its converters and mixed into the hardware buffer
  (the reverse for capture).
- **The cycle never sleeps or allocates.** Its memory is made when a channel is opened or configured. It takes only spin
  locks. A client that has not filled its ring contributes silence and an underrun count; it never stalls the cycle.
  A client's position is read once a cycle and bounded.
- Each driver declares how far ahead of its hardware it queues (`latency_us`); aggregates line members up by it.

Designed: a context type (`IoCycleCx`) that nothing sleeping or allocating accepts, so a blocking call in the cycle does
not compile; an immutable graph snapshot per cycle, reclaimed through `sys/epoch`; a filtered device clock with a rate
estimate; latency summed per edge; and a period that follows the smallest any stream asks for.

### 4.4 Rerouting

Moving a stream to another device keeps its ring and retunes its converter; the first cycle on the new device continues
from the sample where the old one stopped. A control request, a device's departure or a change of default causes it. A
native stream opened on the default follows it. When a device leaves, `registry::remove` moves its streams, taps with
them, in one step, so no cycle of the new device sees some and not others; with no device left a stream is held until one
exists.

A `sound(4)` channel stays on its unit and, when the device detaches, its requests fail with `ENXIO`, as on FreeBSD
(see §5.3).

### 4.5 Aggregates

A `pcm` with no driver whose channels are its members' side by side. The first member's cycles are its clock; every
other member goes through a `lib/pcm` asynchronous converter (`async_rate`, `aggregate`), at the ratio of the rates
trimmed by a servo, so members stay aligned indefinitely.

- **Servo:** holds each FIFO at a target fill; critically damped, anti-windup, limited to 3000 ppm and 20 ppm per
  update, and smooths what it reads (the fill swings by hundreds of frames with two drivers' bursts).
- **Alignment:** the clock member is delayed by the followers' target fill, members that queue less than others are
  delayed, followers take nothing until the clock runs and shed surplus priming silence, and a stopped stream drains.
- A member that leaves plays as silence and is marked `(gone)`; the same device plugged back takes its place. The
  aggregate goes with its first member.
- Made and removed with `kern.abyss.snd_aggregate` (`pcm8,pcm11`, `-pcm64`), root only.

Measured on the X870E (Realtek codec at 48 kHz as clock, X-Fi Go! Pro at 44.1 kHz): within 10 samples (0.2 ms) for five
minutes, also after unplug and replug. Host tests cover clocks off by up to 1000 ppm.

Limits: measured with one pair of devices; `uaudio`'s 33.5 ms declared latency is calibrated on that stick (the class's
`bDelay` is not read); capture through an aggregate is not compensated for driver queues and was not measured.

### 4.6 Signal processing (`lib/pcm`)

Pure functions over sample slices, host-tested: format conversion (widths, endianness, 32-bit float, companded), the
channel matrix up to eight channels with FreeBSD's layouts, volume, mixing with saturation, and rate conversion.
Compared with FreeBSD's recorded output where exact equality is meaningful (formats, matrix, volume) and by distortion
otherwise. Vector versions are an optimization behind the same tests.

## 5. The `sound(4)` face

### 5.1 What is reproduced

- **Nodes:** `/dev/dsp`, `/dev/dspN`, `/dev/mixerN`, `/dev/sndstat`, `/dev/midiN.0` (no sequencer behind it), with
  FreeBSD's default-unit behavior (`pcm_best_unit`; choosing one by hand stops it).
- **Requests:** `SNDCTL_*`, `SOUND_MIXER_*`, `SNDSTIOC_*`, including `mmap` of a channel buffer, triggers,
  synchronization groups and the `sndstat` nvlist. Close and `SNDCTL_DSP_SYNC` play what is queued before returning
  (waiting the driver's lead plus 25 ms).
- **Mapped buffers** (PulseAudio plays this way): the protection chooses the channel, playback for a mapping to write.
  `poll` is ready once a block has gone by, `GETOPTR` and `GETIPTR` give the position and the blocks since the last call,
  and the buffer lives until its last mapping goes.
- **Open:** a direction that the device has not is `ENOTSUP`; both, when it has one, is `EBUSY`.
- **Sysctls:** `hw.snd.*`, `dev.pcm.N.*`, `dev.hdaa.N.*`.
- **Events:** `SND` connection events to `devd`.
- **Text:** `/dev/sndstat`'s lines and attach lines, which tools parse.

`snd_dummy` is built in and, like `hidraw`, attaches only once loaded (`kldload snd_dummy`,
`snd_dummy_load=yes`).

The mixer's equalizer controls (`bass`, `treble`, `dev.pcm.N.eq`, `eq_preamp`) exist; no equalizer processes samples.

### 5.2 Ground truth

FreeBSD 15.2 as recorded (`cargo xtask --remote freebsd-record --sound`; the README in
`tests/corpus/freebsd/sound/` indexes the files): no-device text, `snd_dummy` and `snd_hda` attach, tools, sysctl and
widget trees, request results with return values and `errno`s (`soundreq.c`), data-flow, `mmap`, unplug and `devd`
events (`soundflow.c`), and FreeBSD's `tests/sys/sound`. The X870E's stock `snd_hda` is in
`tests/corpus/x870e/freebsd/sound-probe.txt`. In bhyve, `hda` creates a codec only with a host back end.

### 5.3 Reported delay and following the default

Two designed differences from FreeBSD, each a listed deviation. Neither is built, so both behave as FreeBSD does:

1. **Reported delay.** `SNDCTL_DSP_GETODELAY` and the matching `sndstat` and `dev.pcm` figures are to include the mixing
   parent's buffer and every converter on the path, since the request means the delay until a sample written now is
   heard and clients synchronize video with it. Today it reports only the channel's buffer.
2. **Following the default.** A new sysctl `hw.snd.follow_default`, 0 by default (FreeBSD's behavior, which its
   hot-unload test expects), set to 1 by the desktop's profile, reroutes default-opened `sound(4)` streams. The sysctl does not exist yet.

## 6. The native face (`/dev/sound`)

Layouts are in `sys/sound/include/abyss_sound.h`; the engine side is `sys/sound/src/native.rs`, the kernel face
`kernel/src/sound_native.rs`. The node is mode 0666.

### 6.1 Streams

`open("/dev/sound")` is a control descriptor until `SNDIOC_CREATE` makes it a stream (one stream per descriptor), for a
device or the default, a direction (play, capture or tap), a format and a period. One block holds the stream page, a
page the program writes (its position) and the ring; one `mmap` maps all three. Direction is by contract: the engine
writes only the stream page (device clock, engine position, next deadline, underruns) and reads only the program's
position, so a program that scribbles hurts only itself.

The wake is `kevent` on the descriptor (`EVFILT_WRITE` for playback, `EVFILT_READ` for capture and taps), ready when a
period of frames is due. A client's cycle is wake, read the clock, write samples, advance, sleep: no system call moves
audio. A `_umtx_op` wait on a word of the stream page is designed, not built.

Start, stop, drain and gain are requests.

### 6.2 The graph, visible

Requests on any descriptor list devices and streams with stable identities, and set gain or move a stream by identity.
`kqueue` reporting graph changes is not built.

### 6.3 Control and privilege

- **Own streams:** always controllable.
- **Others' streams** (gain, mute, move): the same user in the same jail, or the driver privilege.
- **Taps and capture** of another program's stream or a device's mix need the privilege. A tap on a device that leaves
  moves with the others.
- **Devices** (default, aggregates): the privilege that owns `hw.snd.default_unit`.
- Request structures are sized: shorter callers are zero-extended, longer ones must have zero tails
  (as in [graphics](../graphics/overview.md)).

### 6.4 Who uses it

- The desktop's volume and stream controls (C4, C5, C10).
- The Windows games runtime's audio endpoint ([windows-games.md](../designs/windows-games.md)): per-cycle wake, position
  and latency from the stream page.
- Low-latency back ends (JACK, PipeWire) are possible and are the ports' business.

A small Rust client library with a C interface is designed, not built.

## 7. Drivers

### 7.1 The class

A sound device is often several drivers: a controller that moves samples (HD Audio, or a serial audio port with a DMA
channel), codecs that convert and route, and sometimes a clock provider or amplifier. The driver gives the engine a
`HwSpec`, calls the cycle, takes mixer changes through `MixerHook`, and reports jack presence. Drivers are
`forbid(unsafe)` and use the DMA layer for hardware rings.

### 7.2 Drivers

| Driver | Hardware | State |
|---|---|---|
| `drivers/sound/dummy` (`snd_dummy`) | None | Built |
| `drivers/sound/hda/driver` (`hdac`, `hdacc`, `hdaa`, `pcm`) | HD Audio: QEMU `ich9-intel-hda`, Realtek ALC1220 (X870E), ALC255 (Dell OptiPlex 3060), ALC269VC (Orange Pi 6 Plus, over ACPI) | Built |
| Same, HDMI and DisplayPort pins | AMD Radeon and Intel codecs | Built; needs the display driver ([radeon.md](../graphics/radeon.md), [southern-islands.md](../graphics/southern-islands.md), [intel-uhd630.md](../graphics/intel-uhd630.md)). Plays over DisplayPort on the Mac Pro's D700 and the RX 6750 XT |
| Same | Cirrus Logic CS4208 (Mac Pro) | Internal speaker plays; the jacks, S/PDIF and microphone not tried |
| Same | Realtek ALC897 (Z690-A) | The front jack plays; the rear jacks run, not listened to; inputs not tried |
| `drivers/usb/uaudio` | USB Audio | Class 1 only |
| `platform/qualcomm/lpass` | SC8280XP headphone jack | Plays on the Radxa Dragon Q8B; watches the jack, stops the links when idle; no recording (`docs/hardware/radxa-dragon-q8b/README.md` §2.3) |
| Sky1 DisplayPort audio (I²S, DMA-350, specification 03) | Orange Pi 6 Plus | Not built |

**HD Audio.** `drivers/sound/hda/hw/src/afg/` is a pure model of FreeBSD's `hdaa_configure()` (widget parse, controls,
the `disable_*` passes, associations, traces, channels, names, sound devices, mixer assignment, pin controls, attach
levels) and of mixer and jack changes (`set_level`, `set_recsrc`, `presence`). Host tests give it the X870E's and the
Dell's codec dumps (`tests/corpus/x870e/freebsd/*-full.txt`) and compare with what FreeBSD printed. The driver commits
the model to the codec (only changes, after attach) and makes one `pcm` per sound device named. Each HDMI or
DisplayPort start programs the channel slots, count and audio info frame, as `hdaa_audio_setup`.

- **Streams run on interrupts.** The hardware buffer is 16 KiB in 1024-byte blocks (256 frames) and interrupts at the end
  of each; the filter wakes the device's thread, which runs the cycle from the link position and keeps output 40 ms
  ahead. The thread also wakes after 20 ms without an interrupt. Messages are used unless the controller is one of
  FreeBSD's exceptions, else its pin; with neither, or with `dev.hdac.N.polling=1`, the thread looks every 4 ms.
- **Jacks report themselves** by unsolicited response, which wakes the function group's thread. The headphone redirection
  pin is polled every 250 ms if it cannot report, and every jack while the controller is polled. A change goes through
  `presence`, moves the recording source, logs when verbose and queues `SND CONN`. QEMU's codec has no jack events, and
  the interrupt path has not run on hardware yet.
- Channels are fixed at 48 kHz, 16-bit stereo (feeders convert); the channel matrix is not reported. Streams are
  allocated per device as `hdac_stream_alloc`, so devices play concurrently.
- The `dev.hdaa` pin configuration, quirk, `gpio_config` and `reconfig` values are read-only; `dev.hdac.N.pindump`
  does not exist.
- On the X870E, `sndstat` (eleven devices), all mixers, `dev.hdaa` and `dev.pcm` match stock. Analog output was heard and
  captured by cable. The front headphone jack is silent on stock FreeBSD too (the board's front panel).
- On the Dell the front headphone jack is a deliberate difference: firmware groups it with the internal speaker, stock
  drops both, and `pin_groups` puts it with the line-out. FreeBSD's main branch writes undocumented ALC255 coefficients
  taken from Linux; these are left out.
- A controller has few streams (four each way in QEMU), and any device on it may need one. When none is left, `read` and
  `write` fail with `EBUSY`, as when FreeBSD's `chn_start` fails, but only after about 100 ms: a stream is let go by its
  device's thread, a moment after the close. The channel works again once a stream is free; FreeBSD's is dead until it is
  closed.
- The response ring's status is cleared with each command, although commands are polled: QEMU's controller stops
  answering after `RINTCNT` responses otherwise. The Sky1's cannot be cleared and is left alone.
- On the Mac Pro the firmware leaves the codec's first general purpose pin an output at 0. FreeBSD sets that pin on the
  MacBook Airs with this codec (`HDAA_GPIO_SET(0)`) and has no row for the Mac Pro; `gpio_for` sets it there too, after
  everything else is written (`hdaa_gpio_commit`). The speaker plays with it; it was not tried without.
- A mixer at 0.30 is about 45 dB down and inaudible; mind this when testing by ear.
- **Sky1** (`CIXH6020`): `sky1_audss` brings the subsystem up and serves its clocks, `sky1_audss_rst` its resets;
  `hdac` uses whole-word register access, polling, DMA through the controller's window and the board's codec verbs by
  `cix,model`. **Hazard:** the window's upper gigabyte does not work (rings at bus `0x7F00_0000` were fetched and drew no
  response); the driver uses the first.

**`uaudio`** parses the class descriptors, picks the best rate both directions share (`vchanrate` reports it), follows
the unit chain (selector and feature units: unmuted, playback volume maximum, capture at 0 dB since +6 dB clips a line
signal) and the feedback endpoint for playback. `vol` and `rec` act in the engine, not on feature units; no 24-bit, no
rate change on request. Unplugging wakes every open channel with `ENXIO`. A control request the device does not support
stalls the default pipe, which is then reset. Fixture: `tests/corpus/x870e/usb/xfi-go-pro-descriptors.txt`.

## 8. Crates

| Crate | Contents | `unsafe` |
|---|---|---|
| `lib/pcm` | Formats, matrix, volume, mixing, rate and asynchronous conversion | Forbidden |
| `drivers/sound/hda/hw` | Verbs, widget graph, configuration model | Forbidden |
| `lib/base/abi` | `soundcard.h`, `sndstat` and native layouts (`abi-check`) | Forbidden |
| `sys/sound` | Devices, channels, native streams, aggregates, registry | Forbidden |
| `kernel/src/sound.rs`, `sound_native.rs` | Nodes for both faces, `sndstat`, sysctls, `devd` events, privilege | Minimal (user access) |
| `drivers/sound/{dummy,hda/driver}`, `drivers/usb/uaudio`, `platform/qualcomm/lpass` | Hardware | Forbidden |

## 9. Testing

| Layer | Method |
|---|---|
| Layouts | `cargo xtask abi-check` |
| Signal processing | Host tests in `lib/pcm` |
| Engine | Host tests of `sys/sound` under a simulated device (underruns, rerouting with no lost or repeated sample, aggregate drift, native streams, taps) |
| `sound(4)` face | `tests/user/sound.c`; the `sound` differential scenario (`mixer`, `sndctl`, `sndstat`); `soundreq` and `soundflow` against the corpus; FreeBSD's `sys/sound` under kyua (both guests load `snd_dummy` through `kld_list`) |
| QEMU | `{x86_64,aarch64}-audio` (duplex codec, null back end: play, configure, read capture); `-audio-file` (the WAV QEMU writes must hold a marker and 38,400 exact frames of 1 kHz and 2 kHz sine, checked by `xtask/src/audiocheck.rs`); `-native` (a playing client makes only `kevent` calls; gain, move, detach, taps, other users refused); `x86_64-uaudio`, `-uaudio-unplug`, `{x86_64,aarch64}-uaudio-aggregate` |
| Gaps | Capture content in QEMU (no back end supplies input); inputs and rear jacks of the Z690-A, and the Mac Pro's jacks |

Timing-dependent cases are not compared with FreeBSD's results.

## 10. Performance

Components against FreeBSD's `sound(4)` on the same machine: `snd.write` (processor time per second of audio through
`/dev/dsp`, with and without conversion), `snd.mix` (1, 8, 64 streams), `snd.record`, `snd.ctl` (mixer and `sndstat`
request rates), `snd.open`. Diagnostics, not gates: loopback latency, smallest period with no missed cycle under load,
native-stream cost.

The suite (`cargo xtask --remote perf --suite snd`, `ubench snd`, on `snd_dummy`) measures what needs no paced device:
geometric mean 0.260, passing (`snd.ctl` 1.179, `snd.sndstat` 0.706, `snd.open` 0.064, `snd.write` 0.086). The last two
are so far under FreeBSD's that what each side does should be checked before trusting the margin. `snd.mix`,
`snd.record` and CPU time per second need a paced device (bhyve `hda` with a host back end) and are not measured.

## 11. Not built

| Item | Needs |
|---|---|
| True reported delay, per-edge latency (§5.3, C3) | |
| `hw.snd.follow_default` (§5.3) | |
| `IoCycleCx`, graph snapshots, device clock rate estimate, adaptive period (§4.3) | |
| Exclusive and bit-perfect streams (C9); equalizer processing | |
| `kqueue` for graph changes; `_umtx_op` wake; client library (§6) | |
| HD Audio interrupts and jack events on real controllers | The machines |
| Wider channel formats; idle power | Runtime power management |
| USB Audio Class 2, 24-bit, feature-unit volume | |
| Sky1 DisplayPort audio and its jack sensing (specification 02 §2.2.6) | The board |
| Raw MIDI and the USB MIDI class driver | A USB MIDI keyboard for the check |
| Unprivileged real-time threads | `mac_priority` |

## 12. Open questions

1. **`virtual_oss` and `cuse`.** FreeBSD ships both; unmodified `virtual_oss` would need `cuse`. Wanted for
   compatibility once the engine does natively what it was used for? Not before the native face exists, which it now
   does.
2. **Capture consent.** What the kernel offers the desktop's permission model: a second capture node, a privilege, or a
   MAC hook.
3. **A deadline class in the scheduler.** `rtprio` is enough to start; decide from missed-cycle diagnostics.
4. **MIDI timestamps**, and whether MIDI gets a native face.
5. **Signal processors** (the Sky1's HiFi5; the Q8B's audio processor, to confirm from `specs/qcom-sc8280xp`): the graph
   leaves room for an offloaded mixer.
6. **Per-jail devices:** which devices a jail sees.
