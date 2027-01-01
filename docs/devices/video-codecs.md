# Video codecs

Status: partly built

Hardware video decoders, as programs use them: a Video for Linux 2 memory-to-memory device, `/dev/videoN`. Built: the
core (`sys/v4l2`), and one driver on it, the Qualcomm Iris decoder of the Radxa Dragon Q8B for H.264, HEVC and VP9
([its notes](../hardware/radxa-dragon-q8b/vpu.md)). Not built: buffers passed as descriptors (`DMABUF`), encoders,
cameras.

References: the Linux media interface documentation (the memory-to-memory stateful decoder interface) and
`<linux/videodev2.h>`, which is BSD-3-Clause for this use; the clean-room specification
`~/Projects/OS/chinese-wall/specs/qcom-iris` chapter 03 for the driver.

## 1. Why this interface

FreeBSD's kernel has none for a hardware codec: its video devices come from `webcamd`, a user-level daemon over `cuse(3)`
that serves this same interface. The programs in FreeBSD's packages that can use a hardware codec therefore speak it
already, through the `v4l_compat` headers: FFmpeg's `h264_v4l2m2m` and its siblings, GStreamer, mpv. AbyssBSD serves the
interface from the kernel, so those programs run as they are ([deviations](../overview/deviations.md) §4).

Requests have FreeBSD's encoding (`sys/ioccom.h`), which is what a program built against `v4l_compat` sends. The layouts
and numbers are in `lib/base/abi/src/v4l2.rs`.

## 2. The core (`sys/v4l2`)

The core is built into the kernel, as the graphics core is: it owns the files and the buffers' memory, which outlive a
driver that is unloaded. A driver registers a `Device`, and gives a `Context` for each open file.

| The core has | The driver has |
|---|---|
| `/dev/videoN` (mode 0660, group `video`), one file state per open | What the device is called |
| The two queues and where each buffer is: the program's, waiting for the queue's start, the device's, done | The formats, sizes and the visible part of a picture |
| A buffer's pages, which the program maps | The device's address for them (a lease), and the cache work before and after the device uses them |
| The waits: `VIDIOC_DQBUF`, `VIDIOC_DQEVENT`, `poll` | The start and stop of a queue, a buffer given to the device |
| Events and who subscribed to them | Telling the file that a buffer is done, that the stream's settings changed, that the stream ended |

Both queues are multi-planar with one plane. The names are the interface's, which are the program's view: the **output**
queue is what the program puts out (a decoder's stream), the **capture** queue what it captures (the pictures).

**Buffers** (`VIDIOC_REQBUFS`, `MMAP` only) are pages of an anonymous memory object each, made when the buffers are and
as large as the queue's format says. The program maps one with the offset `VIDIOC_QUERYBUF` gives. The driver lends the
pages to its device once, when the buffer is made, and the lease ends when the buffers are freed or the file closes. A
mapping the program keeps after that keeps the pages, which the device no longer reaches.

**Requests** of one file run one at a time. The two that wait do not hold the file's turn, so another thread can give a
buffer while one waits for a picture. A file opened with `O_NONBLOCK` gets `EAGAIN` (or `ENOENT` from `VIDIOC_DQEVENT`)
in place of a wait.

`poll` reports `POLLIN` for a picture that is done or a queue that ended, `POLLOUT` for an output buffer the device has
read, `POLLPRI` for an event, and `POLLERR` while neither queue has started.

After the buffer flagged `V4L2_BUF_FLAG_LAST` is taken, `VIDIOC_DQBUF` on the capture queue fails with `EPIPE` until the
queue starts again or the decoder is told to go on (`V4L2_DEC_CMD_START`).

**A device that goes** (its driver unloaded) takes its files with it: the queues stop, the driver's contexts and leases
are dropped before the unload returns, and the files answer `ENXIO` and `POLLHUP` from then on.

| Request | Answer |
|---|---|
| `VIDIOC_QUERYCAP` | `V4L2_CAP_VIDEO_M2M_MPLANE`, `V4L2_CAP_STREAMING` |
| `VIDIOC_ENUM_FMT`, `VIDIOC_ENUM_FRAMESIZES`, `VIDIOC_G_FMT`, `VIDIOC_TRY_FMT`, `VIDIOC_S_FMT` | The driver's; `S_FMT` is `EBUSY` while the queue has buffers |
| `VIDIOC_REQBUFS`, `VIDIOC_QUERYBUF`, `VIDIOC_QBUF`, `VIDIOC_DQBUF`, `VIDIOC_STREAMON`, `VIDIOC_STREAMOFF` | As above |
| `VIDIOC_SUBSCRIBE_EVENT`, `VIDIOC_UNSUBSCRIBE_EVENT`, `VIDIOC_DQEVENT` | `V4L2_EVENT_SOURCE_CHANGE`, `V4L2_EVENT_EOS` |
| `VIDIOC_G_SELECTION`, `VIDIOC_G_CROP` | The visible part of a picture, for every target |
| `VIDIOC_G_CTRL`, `VIDIOC_G_EXT_CTRLS`, `VIDIOC_QUERYCTRL` | `V4L2_CID_MIN_BUFFERS_FOR_CAPTURE` and `..._FOR_OUTPUT`, read only |
| `VIDIOC_DECODER_CMD`, `VIDIOC_TRY_DECODER_CMD` | `V4L2_DEC_CMD_STOP`, `V4L2_DEC_CMD_START` |
| Anything else | `ENOTTY` |

## 3. A decoder's course

As the interface's stateful decoder has it:

1. The program sets the stream's format on the output queue, makes its buffers, starts the queue and gives it the stream.
2. The device reads the stream's settings from the first buffers and raises `V4L2_EVENT_SOURCE_CHANGE`. The capture
   queue's format, the visible part and the least number of buffers are then the stream's.
3. The program makes the capture queue's buffers for that format, gives them all and starts the queue. Pictures come.
4. A program that knows the stream from its container may do step 3 before step 2, with the format the device says for
   the size the program set. If the stream's settings then fit those buffers, pictures come with no more from the
   program; the event is raised either way.
5. At the stream's end the program sends `V4L2_DEC_CMD_STOP`. The pictures the device still holds come, the last
   flagged `V4L2_BUF_FLAG_LAST`, with `V4L2_EVENT_EOS`.
6. When the settings change within the stream, the last picture of the old settings is flagged
   `V4L2_BUF_FLAG_LAST` and the event is raised; the program stops the capture queue, frees and makes its buffers, and
   starts it again.

## 4. Tests

- `sys/v4l2`'s unit tests drive the core with a device that answers by hand: formats, the buffers' pages and leases, the
  order of buffers, the end of a queue, events, and a device that goes.
- `tests/user/v4l2dec.c` decodes an H.264, HEVC or VP9 stream through `/dev/video0` in both orders of §3 and writes the pictures. It skips on
  a machine with no such device, which is every one but the Dragon.

## 5. Not built

- `V4L2_MEMORY_DMABUF`: pictures in buffers a program brings, for display without a copy.
- `kqueue` filters on the device.
- Controls for the stream's profile and level.
- A decoder in QEMU: none of its models has one, so the boot tier does not reach a driver on this core.
