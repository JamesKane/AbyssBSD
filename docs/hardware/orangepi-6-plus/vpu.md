# Orange Pi 6 Plus video codec: Arm Linlon (mvx)

Status: reference

Hardware and porting facts for the Sky1's video codec, from a LinuxKPI port on FreeBSD (`vpu-kmod`: `lkpi_v4l2.ko` and
`amvx.ko`; not in this repository). No AbyssBSD driver is written.

## 1. Hardware

- `\_SB.VPU0` (`CIXH3010`): two 64 KB windows, RCSU `0x14230000` (power, clock, reset) and codec `0x14240000`; interrupt
  GSIV `0x166`; `_CCA` 0.
- Linlon v5276, four cores, four LSIDs; SVN revision `0xe0c1afe1` (`MVE_SVN_ENPWOFF`): cores power off when the codec's
  reset is asserted and **need memory repair after each power-up**.
- Power: `PPRS` (block) and `PRS0`–`PRS3` (cores `CRE0`–`CRE3`); each `_ON` releases its core through `DMRP` (masks 2, 4,
  8, `0x10` at `0x14230000`). Each core also has `REPR` (memory repair); `_PR3` lists the same resource as `_PR0` and its
  `_STA` is always 0, so switching cores' power does not repeat the repair: call it on resume.
- `CLKT` `vpu_clk` (SCMI `0x43`); `RSTL` `vpu_reset` (RST0 `0x0E`), `vpu_rcsu_reset` (RST0 `0x8E`); SCMI performance
  domain 9 `vpu_dfs`: 150, 300, 480, 600, 800, 1200 MHz.
- **Not behind an SMMU** (no IORT node). The codec has its own MMU and takes 40-bit physical addresses.

## 2. Software

| Layer | What | Licence | Source |
|---|---|---|---|
| Driver | `amvx.ko` (~30,000 lines: device, core scheduler, firmware, MMU, sessions) plus a V4L2 memory-to-memory layer (~6,000) | GPL-2.0-only (with Arm China boilerplate) | cixtech/cix_opensource__vpu_driver (2026Q3; also Armbian, deepin) |
| Firmware | One blob per codec, per session, 5.4 MB: decode AV1, HEVC, H.264, VP9, VP8, MPEG-2/4, VC-1, AVS, AVS2, JPEG; encode H.264, HEVC, VP8, VP9, JPEG | binary, no licence file | `cix-vpu-driver` (radxa-pkg/cix-prebuilt), `/lib/firmware/*.fwb` |
| Tools | `mvx_decoder`, `mvx_encoder`, `mvx_info` | binary, glibc | `cix-vpu-test` |

FreeBSD has V4L2 on the user side (ports' FFmpeg, GStreamer, mpv) and no kernel V4L2. The port carries Linux's V4L2 core
and videobuf2 through LinuxKPI (about 15,000–17,000 lines, reusable for other SoCs and cameras).

Nodes: `/dev/video0` decodes (H.263, H.264, HEVC, MPEG-2/4, VP8, VP9, AV1), `/dev/video1` encodes (H.264, HEVC, VP8, VP9),
`/dev/video2`/`3` JPEG. Stock FFmpeg 9.0.1 `*_v4l2m2m`: H.264 and HEVC 1080p and VP9 720p decode bit-exactly (~120 1080p
fps with copy back); encode H.264 720p 53.6/52.1/52.2 dB, 1080p 45.8/44.2/44.6, HEVC 1080p 46.2/44.9/45.3 (Y/U/V PSNR).

## 3. Porting facts

- LinuxKPI needed: a kobject added without a parent panicked (`kernel_kobj`); platform devices had no sysfs node;
  `dma_sync_single_*()` synced only a mapping found by exact start and nothing for untracked 1:1 mappings, so a
  non-snooping device's firmware never saw its queues or page tables; `poll` could wait on one queue only, and V4L2 polls
  three (panic on the third). cdevs need the V4L2 device's name.
- **V4L2 plane layout:** CIX's driver gave NV12, NV21, YUV420 and P010 one V4L2 plane per colour plane, where V4L2 defines
  one plane with chroma after luma (only the `M` variants have separate planes). FFmpeg fills them as defined: the encoder
  read no chroma and YUV420 crashed FFmpeg. Present them as one plane.
- Raw `.h264` input gives FFmpeg no timestamps (Linux too): use a container.
- A `devfs` rule gives `/dev/video*` to group `video` (0660).
- Not done there: dma-buf export to the display, DVFS, several sessions on four cores, USERPTR, secure video.
- Open: the firmware's terms; why `v4l2-ctl` does not recognize the device (probably sysfs).
