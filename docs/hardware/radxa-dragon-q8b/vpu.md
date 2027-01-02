# Q8B: video codec (Qualcomm Iris, VPU 2.0)

Status: reference

SC8280XP's "Venus"/"Iris" VPU 2.0. In the sibling FreeBSD project it decodes H.264, HEVC and VP9 bit-exactly and encodes
H.264/HEVC through LinuxKPI (`qcom_iris.ko` on `lkpi_v4l2.ko`, `GENERIC-IOMMU`; GPL, not in this repository). AbyssBSD
brings the codec up by hand, in stages (`dev.msm.N.video` of `msm`): its power, with `qcom_rpmh` for the rails, which
ends with its version read; the memory it shares with its firmware, through the main SMMU (`smmuv2`, streams `0x2a00`
and `0x2a07` under the mask `0x400`, memory from `0x25800000` up); and its firmware, loaded by the secure world
(`qcom_scm`, peripheral 9, then the protected addresses), started, and sent the first message; and a decoder session
driven from inside the kernel (`video=5`, below). Programs decode H.264, HEVC and VP9 through `/dev/video0` and encode
H.264 and HEVC through `/dev/video1` (below). On the board the power stage
works, and so does the memory stage: the hypervisor takes both stream matches
(matches 10 and 11, bank 8). The firmware stage (2027-01-01) loads and starts the firmware, whose status word reads `0x3`, and
sends it the three first messages (system initialization, a request for its version, power collapse between frames); it answers
with its version, `video-firmware.2.4.2`, which the driver reads in the codec's interrupt (the device's sixth, GSIV 206). The queues must start on
a 4 MiB boundary and be told as 4 MiB long, or the firmware refuses them (status `0x4`). Of the bus bandwidth votes
(`qcom_rpmh::bandwidth`) one is sent, before the firmware is loaded: 15,000,000 kB/s at `MM1`, the manager the codec alone
uses and the figure Linux votes at power-on.
The others carry the CPUs' and the display's traffic too, a write replaces the system's whole vote, and UEFI's cannot be
read; the codec's registers answer with them as UEFI leaves them. A non-zero status of the protected-addresses call's own
fails the start. Once the secure world has loaded the firmware the codec's power stays as it is until the machine restarts:
`video=0` is refused, and a driver stop leaves the codec and the memory it shares alone. Taking its power without the secure
world's shutdown call resets the board; neither that call nor the handshake that Linux makes for a power-off with the image kept
is made. `video=4` again sends the first message again.

**Decoder sessions** (`driver/src/video/session.rs`; messages and buffer sizes from `qcom_iris::session` and `sizes`): a
session's user opens it for a codec, starts the stream's port, and gives stream buffers by their address as the codec
sees it; the firmware answers the first with the stream's settings, on which the user starts the pictures' port and
gives picture buffers; stream buffers that were read and pictures that are done are taken back, each picture with its
time stamp, its type and whether it is to be shown. The buffers the firmware works in and the pictures it keeps for
reference are the session's own, made again when the settings change. Up to 16 sessions are open at once; the codec's
interrupt thread sorts what the firmware sends to each. A drain marks the last picture; both ports are stopped and the
session closed before its memory goes.

**For programs** (`driver/src/video/program.rs` on `sys/v4l2`, [video codecs](../../devices/video-codecs.md)) the
decoder is `/dev/video0`, a Video for Linux 2 memory-to-memory device (`Iris Decoder`, driver `iris_driver`): H.264, HEVC or VP9 on
the output queue, NV12 on the capture queue, both with mapped buffers. The first open starts the firmware, which then
stays. An open file is one session, opened when the stream's queue first starts. A picture's format is the stream's
size with its width rounded up to 128 and its height to 32, the visible part by the selection; a stream of no stated
size is taken for 320 by 240. A buffer's pages are lent to the codec through the SMMU, and the caches are cleaned
before the codec reads a stream buffer and invalidated around its writing of a picture. What the firmware sends goes to
the file from the codec's interrupt thread; the pictures' port is started by the program's `VIDIOC_STREAMON`, or by the
driver's thread when the program set its queue up before the stream's settings came and its buffers fit them. The
drain is sent without waiting for its answer: the firmware gives that only once it holds a buffer for the last
picture. A file closed with its session open has the session closed by the driver's thread, and leases dropped while
the firmware might use their pages stay until then; a new stream waits up to 5 s for such closes while the firmware
has its sixteen sessions. On the Q8B (2027-01-01) `tests/user/v4l2dec.c` decodes the three
test streams in eleven orders of set-up (pictures' queue before or after the settings, a guessed size right, too
large and too small), 275 sessions with every picture equal to a software decode's; stock FFmpeg 
(`ffmpeg -c:v h264_v4l2m2m`) decodes them and a 640x360 MP4 with B pictures to the same pictures and time stamps as
its software decoder, and two at once. HEVC and VP9 streams of 320x240 and 1280x720 (8 bits) decode the same way, from
the test program (raw HEVC, VP9 in IVF; 108 runs in nine orders) and from FFmpeg's `hevc_v4l2m2m` and `vp9_v4l2m2m`
(MP4 and WebM; 60 runs), every picture and time stamp a software decode's.

**More of the decoder** (Q8B, 2027-01-01; every picture a software decode's):

- **10 bits.** A stream of more than 8 bits (HEVC Main 10, VP9 profile 2) has its pictures in `P010`: 16 bits a sample,
  lines of twice the width rounded up to 256 bytes. The capture format becomes that when the stream's settings come,
  whatever the program chose. Four streams of 320x240 and 1280x720 in three orders of set-up. A stream's first four
  buffers each wait up to a quarter of a second for the firmware to say the settings, because FFmpeg asks for the
  pictures' format right after them and keeps the answer: told NV12 for such a stream, it made buffers no picture fits
  and waited for ever. It is now told `P010`, takes all sixty pictures from the device and refuses each ("An invalid
  frame was output by a decoder"): the table of picture formats in FFmpeg 9.0.2's `libavcodec` that its V4L2 code
  goes by has 8-bit formats, `Y16` and Bayer ones, and neither `P010` nor any other format of 10 bits, so it has no
  name for what it was given. The codec gives a 10-bit stream in 10-bit formats only (`03` §3), as Linux's driver
  does, so FFmpeg's hardware decoders are for 8-bit streams; the pictures themselves are right, as the test program
  shows.
- **A change of settings within a stream.** The firmware pauses the stream's port, gives the pictures of the old
  settings, the last flagged, and says the change again on the pictures' port. The driver raises the event at once and
  passes the flag; the program's new start of its queue takes the stream's working buffers back, gives new ones and
  resumes the port. A program that stops its queue the moment it hears of the change is waited for (up to 0.5 s) until
  the firmware has said the change on the pictures' port. H.264 and HEVC streams that go between 320x240 and 1280x720
  four times, in both manners.
- **A seek.** The stream's queue, or both, stopped and started again: the firmware gives a stopped port's working
  buffers back by itself (without the flag that marks an answer to asking for them), and asking for one it has given
  back is a session error (`0x4000006`). The new start sends the stream's settings as they are known, frees what came
  back and gives working buffers anew. H.264, HEVC, VP9 and 10-bit streams, sought once pictures had come.
- **Buffers by descriptor.** Pictures read through descriptors from `VIDIOC_EXPBUF`, and pictures decoded into the
  graphics card's dumb buffers given with `V4L2_MEMORY_DMABUF`, 8 and 10 bits, streams that change size among them.
- **Which of its buffers the firmware has let go** is told by kind, number and address together. By address alone, a
  reference picture that went when its port stopped left its address to a new working buffer, which was then freed
  under the firmware: it wrote to memory it no longer reached (the SMMU keeps the address, `dev.smmuv2.0.state`,
  "bank 8: a fault at"), gave no more pictures and then raised its own failure interrupt.
- **A file closed in mid-stream** (a program killed) keeps its session where its leases find it until the firmware has
  closed it: the file's buffers go while the driver's thread stops the ports, and a lease given up in that time is
  kept. Taken away at once, the firmware wrote to them, as above. An encode and a decode killed after three seconds
  leave the codec working.
- **A session's own buffers** are made of runs of at most 2 MiB that the SMMU shows the codec as one: an encoder's
  largest is 24 MiB, and memory below 4 GiB is not to be had in one run of that.

**The encoder** (`driver/src/video/encoder.rs`, `session/encode.rs`; settings and buffer sizes from `qcom_iris::encode`)
is `/dev/video1` (`Iris Encoder`): NV12 pictures on the output queue, H.264 or HEVC on the capture queue. A picture is
stored in lines of its width rounded up to 128 and in its height rounded up to 32 lines, the two chroma samples below
those lines; the crop selection says what part is coded. The session opens and both of the firmware's ports start when
both queues have started: the pictures' port first, with the size, the crop, the lines and the colour description, then
the stream's with the coded size and the frame rate; the settings (profile, level, rate control, bit rate, key frame
distance, quantiser limits, entropy coding, headers before every key frame) go before each. The controls are those of
the interface for these; the bit rate, the key frame distance and a key frame on request act while pictures are coded.
The firmware says which buffers are key frames only when asked (a subscription to the picture type on the stream's
port, which it acts on and never answers). The encoder's stop command drains on the pictures' port; the last buffer is
flagged. On the Q8B `tests/user/v4l2enc.c` and FFmpeg's `h264_v4l2m2m` and `hevc_v4l2m2m` code sixty pictures of
320x240, 640x360, 640x480, 1280x720 and 1920x1080 at 2 Mbit/s: every stream decodes in software to the pictures given,
39 dB (1920x1080) to 55 dB (320x240), and the decoder above decodes them to the same pictures as software. FFmpeg's
own streams of 320x240 are wrong: it writes lines of the picture's width, not of the line length the format says, so
only widths that are multiples of 128 come out right from it. FFmpeg's encoder wants a raw stream as its output
(`-f h264`, `-f hevc`).

**A line length that is not a multiple of 128 was tried once** (the picture's own width, for FFmpeg's sake): that boot
ended with the firmware's failure and a reset of the machine into its crash-dump mode. The cause was not looked for
further; the driver gives the firmware only multiples of 128.

Not built or not tried: the compressed picture formats (`QC08C`, `QC10C`), 10-bit encoding, layers, rotation, B
pictures from the encoder, more than a second or two of encoding at a time, what the bit rate comes to over a long
stream.

**The test from inside the kernel** (`video=5`, `6`, `7`, with the firmware running; `driver/src/video/decode.rs`) puts
an H.264 stream from `/boot/firmware/test/` (`one.h264`, `many.h264`, `hd.h264`: our own test data, one access unit
after each delimiter) through a session, four stream buffers in flight, and sums the visible samples of the pictures in
the order they come (FNV-1a, 64 bits: the sum of the pictures written one after the other as raw NV12). On the Q8B
(2027-01-01) all three give the sum of a software decode: one 320x240 picture (`0x1500dec216b67416`), sixty with B
pictures in display order (`0x944b9115d21235d8`), and thirty of 1280x720 in two stages (`0xf8734a40df0750b7`); 120
sessions ran in one boot. NV12 comes in lines of the width rounded up to 128, in rows of the height rounded up to 32.
The firmware reports 6 reference pictures for these streams. It answers the count of co-located motion vector buffers
with "unsupported", which is harmless. A stream buffer with no picture in it is answered with "data corrupt".

**A pause before the close.** The driver waits for the drain's last buffer and the answers to both stops, then 100 ms,
before it closes a session. With the close sent at once after the stops, one session in 20 to 70 decoded its picture and
then had its close go unanswered: the firmware read no further command, its processor not waiting for an interrupt, no
watchdog, and a doorbell did not wake it; only a restart of the machine brought it back. With the pause 200 sessions
ran in one boot. Why is not known; Linux sends the close at once.

**The bridge to the core must be reset by the host.** After the core's domain is handed to the firmware, the driver
writes 3, 2, 0 to the bridge reset register (`0xa0160`: bit 0 resets the bridge, bit 1 keeps the hardware from resetting
it), as mainline Linux does and the kernel the board ships with does not. Without it the firmware fails when it first
switches the core on, 30 to 40 ms after a session's first buffer, with `Err_Fatal - venusCoreController.c:496`, whatever
the buffer holds. The bus vote, the domains' wait counts (the driver sets 2, 8, 2 as Linux does) and the number of
stages make no difference to that.

## 1. Hardware

Windows' ACPI hides it inside the GPU: `\_SB.GPU0` (`QCOM0636`) `RESI` names the last two `_CRS` entries: `VIDEO_REGS` 2 MB
at `0x0AA00000` (Linux maps 1 MB) and `VIDC_INTERRUPT` GSIV 206 (SPI 174, level-high). Clocks, domains and votes are PEP's,
so they come from Linux (`sc8280xp.dtsi`):

- Clocks: `GCC_VIDEO_AXI0_CLK` (GCC `0x28010`, reset bit 2 of the same register); video clock controller `videocc`
  (`0x0ABF0000`, SM8350 layout with SC8280XP offsets): `MVS0C_CLK` (`0xc34`, reset bit 2), `MVS0_CLK` (`0xd34`), from
  `video_pll0` (Lucid 5LPE, `0x42c`). Core levels 240, 338, 366, 444, 533, 560 MHz.
- Power: GDSCs `MVS0C` (`0xbf8`), `MVS0` (`0xd18`); RPMh rails MX and MMCX at the level the clock needs. **videocc is in
  MMCX: reading its registers with MMCX off resets the SoC** ([lessons.md](lessons.md)). The Command DB gives `mmcx.lvl`
  (`0x30080`) the levels 0, 64, 128, 192, 256, 384, 416, and `mx.lvl` (`0x30010`) 0, 16, 128, 192, 224, 256, 320, 384,
  416, 480. **The rails are not enough:** the video block's register bus has two clocks in the global clock
  controller, `0x128004` and `0x128028`, which UEFI leaves off (they read `0x80000008` and `0x80000000`). Without
  bit 0 of both set, the first read of videocc resets the SoC; with them the wrapper version reads `0x60100608`.
- GDSC registers as read: on `0xf8226800` (the register after it `0x70000`), off `0x00226801` (`0x88000`). Off is bit
  31 clear; bit 16 of the second register does not say it. **A domain comes on only while the clocks' source runs:** with
  the source still at `video_pll0` and the PLL stopped, `MVS0C` stays half on (`0x68226800`). Put the source back on
  the crystal (`0xb98` = 0, update) before the PLL stops.
- `GCC_VIDEO_AXI0_CLK` reads `0x221` running and `0x80000220` off; it is not waited for.
- ACPI's 2 MB window holds both: the codec's registers in the first megabyte and videocc in the last 64 KiB
  (`0x0ABF0000`), so a driver maps the one window.
- Interconnect: `cpu-cfg` and `video-mem` (to DDR) bandwidth votes.
- SMMU: apps SMMU streams `0x2a00` and `0x2a07`, mask `0x400`; devicetree says `dma-coherent`.
- Firmware carve-out `video-region@8c600000` (7 MB, already outside FreeBSD's memory); authenticated by TrustZone as PAS 9.
- **IOVA:** TrustZone protects `0`–`0x25800000`; DMA mask ends `0xe0000000`: buffers must be translated into
  `0x25800000`–`0xe0000000`.
- Core wrapper version `0x60100608` (6.16). UEFI leaves the PLL unconfigured and both domains off, so the driver must program
  the PLL. No AV1.

## 2. Software and firmware

| Layer | What |
|---|---|
| Driver | `qcom-iris`, ~17,800 lines GPL-2.0 (HFI gen1/gen2, VPU 2.0/3.x, V4L2 stateful, videobuf2-dma-contig). Radxa's kernel (`linux-7.0.11`) has `sc8280xp_data`; upstream 7.3 binds it as SM8250 (gen1) |
| Firmware | `qcom/vpu/vpu20_p4_gen2_s6.mbn` (gen2 HFI), from Radxa's `radxa-firmware` 0.2.42; also `qcom/sc8280xp/qcvss8280.mbn`. Fetched from Radxa's releases for a local image; not in this repository |

**Firmware and driver platform data must match:** gen2 firmware with gen1 HFI fails at `SYS_INIT`.

## 3. Bring-up recipe (order)

1. MX nominal, MMCX turbo (never lower below what UEFI's display needs), always-on clocks, `video_pll0` 1599 MHz, core clock
   source, MVS0C and clocks with resets pulsed, MVS0 and its clock; read the wrapper version.
2. DMA through the apps SMMU: claim the streams, translate only claimed devices, IOVA window as above; the hypervisor accepts
   the streams (bank 7).
3. Firmware: claim streams, videocc, one MM1 bandwidth vote, load through PAS 9 into the carve-out;
   `qcom_scm_mem_protect_video_var()` is the `tz_cp_config` call. Opening the decoder boots firmware
   (`video-firmware.2.4.2-... PROD`).
4. LinuxKPI fixes needed: coherent DMA addresses aligned as behind an IOMMU (firmware refuses an unaligned queue table);
   `disable_irq_nosync()` must not sleep or wait; runtime PM status queries without the device lock; `dma_mmap_attrs()`
   records ranges for the device pager (`remap_pfn_range()` panics before the VM object exists).

**DVFS:** each level is a `video_pll0` rate (core = PLL/3, L `0x25`/`0x34`/`0x39`/`0x45`/`0x53`/`0x57`) with MX/MMCX levels:
raise rails before the clock, lower after. Aggregate RPMh votes (rail: highest; BCM: summed average, highest peak). Stand in
for UEFI's unreadable display votes: **MMCX nominal** and MX SVS. Decoding 4K MMCX goes to 416, idle 256.

**Bandwidth (measured on Linux):** the display's path is MM0 (BCM kept alive); MM1 is idle with the codec idle, and Iris votes
only 1000 kB/s average decoding 4K. No floor on MM1. MM1: unit 2400000, width 64 from the command DB, node 32 bytes.

## 4. Behaviour and results

| 120 frames | FreeBSD | Linux |
|---|---|---|
| H.264 1080p, B-frames | 0.90 s | 0.89 s |
| HEVC 1080p | 0.76 s | 0.95 s |
| VP9 720p | 0.46 s | 0.47 s |
| H.264 2160p | 3.22 s | |

- Encode (NV12, 720p to 4K): 1080p H.264 8 Mbit/s 7.3× real time, 45.4 dB (HEVC 46.6; 4K 20 Mbit/s 43.2/43.6).
  **Write raw streams** (`-f h264`/`-f hevc`): FFmpeg's V4L2 encoder has no headers before the first packet, so MP4/MKV
  fails to write its header and hangs.
- **FFmpeg loses the last frame:** it ends a drain at the first capture buffer with no bytes, and Iris returns empty `ERROR`
  buffers while the last frame is still encoding. Fix: return an empty `ERROR`-and-not-`LAST` buffer to the driver and keep
  draining (patched in the sibling project's FFmpeg port; not sent upstream).
- VP9 hidden frames come back as `V4L2_BUF_FLAG_ERROR` by design; FFmpeg logs `driver decode error`. Harmless.
- Linux's FFmpeg 8.0.1 encoder segfaults at once; v4l2-ctl encodes.
- firmware(9) loads images only for privileged callers, so load firmware at attach; give `/dev/video*` to group `video`
  (0660).
- Open: what stream `0x2a07` is for.
