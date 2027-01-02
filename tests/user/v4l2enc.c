/*-
 * SPDX-License-Identifier: BSD-3-Clause
 *
 * v4l2enc: a video encoder through its Video for Linux 2 memory-to-memory device (sys/v4l2),
 * as the stateful encoder interface has a program use it. It takes the first /dev/video0 to
 * video3 that makes the stream's format from NV12 pictures, and skips (exits 0) when the
 * machine has none, or, with no pictures named, once it has asked the device what it is: only
 * the Radxa Dragon Q8B has one, and opening it starts the codec's firmware.
 *
 *	v4l2enc [-b BITS] [-c] [-g FRAMES] [-r RATE] -s WIDTHxHEIGHT pictures.nv12 stream.h264
 *
 * codes the pictures of a file of NV12 frames, each WIDTH by HEIGHT, as the codec the
 * stream's name says: H.264 (any name) or HEVC (.h265, .hevc), in Annex B form. -b is the bit
 * rate (default 2000000), with -c held constant; -g the frames from one key frame to the
 * next; -r the frames in a second (default 30). It sets both queues up, copies each picture
 * into the lines and stride the device says its buffers have, gives them with their number as
 * the time stamp, and ends with the encoder's stop command, which must bring a last buffer,
 * an end of stream event and then EPIPE, with nothing between but empty buffers marked last. It checks that the first buffer of the stream is a
 * key frame, that the stamps come back in order, and that every picture made a buffer.
 *
 * The structures and numbers are those of the interface's header, <linux/videodev2.h>, which
 * is BSD-3-Clause for uses like this one; the system has no copy in its base.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/types.h>
#include <sys/ioccom.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/time.h>

#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct v4l2_capability {
	uint8_t driver[16], card[32], bus_info[32];
	uint32_t version, capabilities, device_caps, reserved[3];
};

struct v4l2_fmtdesc {
	uint32_t index, type, flags;
	uint8_t description[32];
	uint32_t pixelformat, mbus_code, reserved[3];
};

struct v4l2_plane_pix_format {
	uint32_t sizeimage, bytesperline;
	uint16_t reserved[6];
} __packed;

struct v4l2_pix_format_mplane {
	uint32_t width, height, pixelformat, field, colorspace;
	struct v4l2_plane_pix_format plane_fmt[8];
	uint8_t num_planes, flags, ycbcr_enc, quantization, xfer_func, reserved[7];
} __packed;

struct v4l2_format {
	uint32_t type;
	union {
		struct v4l2_pix_format_mplane pix_mp;
		uint8_t raw[200];
		void *align;
	} fmt;
};

struct v4l2_requestbuffers {
	uint32_t count, type, memory, capabilities;
	uint8_t flags, reserved[3];
};

struct v4l2_timecode {
	uint32_t type, flags;
	uint8_t frames, seconds, minutes, hours, userbits[4];
};

struct v4l2_plane {
	uint32_t bytesused, length;
	union {
		uint32_t mem_offset;
		unsigned long userptr;
		int32_t fd;
	} m;
	uint32_t data_offset, reserved[11];
};

struct v4l2_buffer {
	uint32_t index, type, bytesused, flags, field;
	struct timeval timestamp;
	struct v4l2_timecode timecode;
	uint32_t sequence, memory;
	union {
		uint32_t offset;
		unsigned long userptr;
		struct v4l2_plane *planes;
		int32_t fd;
	} m;
	uint32_t length, reserved2;
	union {
		int32_t request_fd;
		uint32_t reserved;
	};
};

struct v4l2_event_subscription {
	uint32_t type, id, flags, reserved[5];
};

struct v4l2_event {
	uint32_t type;
	union {
		struct {
			uint32_t changes;
		} src_change;
		uint8_t data[64];
		int64_t align;
	} u;
	uint32_t pending, sequence;
	struct timespec timestamp;
	uint32_t id, reserved[8];
};

struct v4l2_rect {
	int32_t left, top;
	uint32_t width, height;
};

struct v4l2_selection {
	uint32_t type, target, flags;
	struct v4l2_rect r;
	uint32_t reserved[9];
};

struct v4l2_control {
	uint32_t id;
	int32_t value;
};

struct v4l2_decoder_cmd {
	uint32_t cmd, flags;
	uint32_t raw[16];
};

#define	VIDIOC_QUERYCAP		_IOR('V', 0, struct v4l2_capability)
#define	VIDIOC_ENUM_FMT		_IOWR('V', 2, struct v4l2_fmtdesc)
#define	VIDIOC_G_FMT		_IOWR('V', 4, struct v4l2_format)
#define	VIDIOC_S_FMT		_IOWR('V', 5, struct v4l2_format)
#define	VIDIOC_REQBUFS		_IOWR('V', 8, struct v4l2_requestbuffers)
#define	VIDIOC_QUERYBUF		_IOWR('V', 9, struct v4l2_buffer)
#define	VIDIOC_QBUF		_IOWR('V', 15, struct v4l2_buffer)
#define	VIDIOC_DQBUF		_IOWR('V', 17, struct v4l2_buffer)
#define	VIDIOC_STREAMON		_IOW('V', 18, int)
#define	VIDIOC_STREAMOFF	_IOW('V', 19, int)
#define	VIDIOC_G_CTRL		_IOWR('V', 27, struct v4l2_control)
#define	VIDIOC_DQEVENT		_IOR('V', 89, struct v4l2_event)
#define	VIDIOC_SUBSCRIBE_EVENT	_IOW('V', 90, struct v4l2_event_subscription)
#define	VIDIOC_G_SELECTION	_IOWR('V', 94, struct v4l2_selection)
#define	VIDIOC_DECODER_CMD	_IOWR('V', 96, struct v4l2_decoder_cmd)

#define	CAPTURE			9	/* V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE */
#define	OUTPUT			10	/* V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE */
#define	MEMORY_MMAP		1
#define	MEMORY_DMABUF		4

struct v4l2_exportbuffer {
	uint32_t type, index, plane, flags;
	int32_t fd;
	uint32_t reserved[11];
};
#define	VIDIOC_EXPBUF		_IOWR('V', 16, struct v4l2_exportbuffer)

#define	CAP_M2M_MPLANE		0x00004000
#define	CAP_STREAMING		0x04000000
#define	FOURCC(a, b, c, d)	((a) | (b) << 8 | (c) << 16 | (uint32_t)(d) << 24)
#define	PIX_H264		FOURCC('H', '2', '6', '4')
#define	PIX_HEVC		FOURCC('H', 'E', 'V', 'C')
#define	PIX_NV12		FOURCC('N', 'V', '1', '2')
#define	FLAG_KEYFRAME		0x08
#define	FLAG_LAST		0x00100000
#define	EVENT_EOS		2
#define	SEL_TGT_CROP		0
#define	CID_CODEC		0x00990900
#define	CID_GOP_SIZE		(CID_CODEC + 203)
#define	CID_BITRATE_MODE	(CID_CODEC + 206)
#define	CID_BITRATE		(CID_CODEC + 207)
#define	ENC_CMD_STOP		1

struct v4l2_encoder_cmd {
	uint32_t cmd, flags;
	uint32_t raw[8];
};

struct v4l2_streamparm {
	uint32_t type;
	union {
		struct {
			uint32_t capability, outputmode;
			uint32_t numerator, denominator;
		} output;
		uint8_t raw[200];
	} parm;
};

#define	VIDIOC_S_PARM		_IOWR('V', 22, struct v4l2_streamparm)
#define	VIDIOC_S_CTRL		_IOWR('V', 28, struct v4l2_control)
#define	VIDIOC_ENCODER_CMD	_IOWR('V', 77, struct v4l2_encoder_cmd)
#define	VIDIOC_S_SELECTION	_IOWR('V', 95, struct v4l2_selection)

#define	BUFFERS			4

static int fd = -1;

struct buffers {
	int type;
	unsigned count;
	void *at[32];
	size_t length[32];
};

static struct buffers pictures = { .type = OUTPUT }, streams = { .type = CAPTURE };

static void
ask(unsigned long request, void *arg, const char *name)
{
	if (ioctl(fd, request, arg) != 0)
		err(1, "%s", name);
}

static void
make(struct buffers *b)
{
	struct v4l2_requestbuffers req = { .count = BUFFERS, .type = b->type, .memory = MEMORY_MMAP };

	ask(VIDIOC_REQBUFS, &req, "VIDIOC_REQBUFS");
	if (req.count < BUFFERS || req.count > 32)
		errx(1, "asked for %u buffers, got %u", BUFFERS, req.count);
	b->count = req.count;
	for (unsigned i = 0; i < b->count; i++) {
		struct v4l2_plane plane = { 0 };
		struct v4l2_buffer buf = { .index = i, .type = b->type, .memory = MEMORY_MMAP,
		    .m.planes = &plane, .length = 1 };

		ask(VIDIOC_QUERYBUF, &buf, "VIDIOC_QUERYBUF");
		b->length[i] = plane.length;
		b->at[i] = mmap(NULL, plane.length, PROT_READ | PROT_WRITE, MAP_SHARED, fd,
		    plane.m.mem_offset);
		if (b->at[i] == MAP_FAILED)
			err(1, "mmap of buffer %u", i);
	}
}

static void
give(struct buffers *b, unsigned index, size_t used, unsigned stamp)
{
	struct v4l2_plane plane = { .bytesused = (uint32_t)used, .length = (uint32_t)b->length[index] };
	struct v4l2_buffer buf = { .index = index, .type = b->type, .memory = MEMORY_MMAP,
	    .m.planes = &plane, .length = 1, .timestamp = { .tv_sec = stamp / 1000,
	    .tv_usec = (stamp % 1000) * 1000 } };

	ask(VIDIOC_QBUF, &buf, "VIDIOC_QBUF");
}

/* Opens the first device that takes NV12 pictures and makes `stream`; -1 if there is none. */
static int
find(uint32_t stream)
{
	for (int n = 0; n < 4; n++) {
		char name[32];
		struct v4l2_capability cap;
		int takes = 0, makes = 0;

		snprintf(name, sizeof(name), "/dev/video%d", n);
		if ((fd = open(name, O_RDWR | O_NONBLOCK)) < 0)
			continue;
		if (ioctl(fd, VIDIOC_QUERYCAP, &cap) == 0 &&
		    (cap.device_caps & (CAP_M2M_MPLANE | CAP_STREAMING)) ==
		    (CAP_M2M_MPLANE | CAP_STREAMING)) {
			struct v4l2_fmtdesc d = { .type = OUTPUT };

			for (d.index = 0; ioctl(fd, VIDIOC_ENUM_FMT, &d) == 0; d.index++)
				takes |= d.pixelformat == PIX_NV12;
			d.type = CAPTURE;
			for (d.index = 0; ioctl(fd, VIDIOC_ENUM_FMT, &d) == 0; d.index++)
				makes |= d.pixelformat == stream;
			if (takes && makes) {
				fprintf(stderr, "%s: %s, %s, %s\n", name, cap.card, cap.driver,
				    cap.bus_info);
				return (fd);
			}
		}
		close(fd);
	}
	return (fd = -1);
}

int
main(int argc, char **argv)
{
	struct v4l2_format f = { .type = OUTPUT };
	struct v4l2_selection sel = { .type = OUTPUT, .target = SEL_TGT_CROP };
	struct v4l2_streamparm parm = { .type = OUTPUT };
	struct v4l2_event_subscription sub = { .type = EVENT_EOS };
	struct v4l2_encoder_cmd stop = { .cmd = ENC_CMD_STOP };
	struct v4l2_control control;
	unsigned width = 0, height = 0, rate = 30, gop = 0, bits = 2000000;
	unsigned stride, lines, given = 0, got = 0, free_pictures[32], nfree = 0;
	int ch, constant = 0, type, stopped = 0, last = 0, ended = 0, before = -1, key = 1;
	uint32_t stream = PIX_H264;
	const char *failed = NULL, *dot;
	size_t frame, total = 0;
	uint8_t *picture;
	FILE *in, *out;

	while ((ch = getopt(argc, argv, "b:cg:r:s:")) != -1) {
		if (ch == 'b')
			bits = (unsigned)atoi(optarg);
		else if (ch == 'c')
			constant = 1;
		else if (ch == 'g')
			gop = (unsigned)atoi(optarg);
		else if (ch == 'r')
			rate = (unsigned)atoi(optarg);
		else if (ch == 's' && sscanf(optarg, "%ux%u", &width, &height) == 2)
			;
		else
			errx(2, "usage: v4l2enc [-b BITS] [-c] [-g FRAMES] [-r RATE] "
			    "-s WIDTHxHEIGHT pictures.nv12 stream.h264");
	}
	argc -= optind;
	argv += optind;
	if (argc >= 2 && (dot = strrchr(argv[1], '.')) != NULL &&
	    (strcmp(dot, ".h265") == 0 || strcmp(dot, ".hevc") == 0))
		stream = PIX_HEVC;
	if (find(stream) < 0) {
		printf("v4l2enc: no encoder for the format, skipped\n");
		return (0);
	}
	if (argc < 2 || width == 0 || height == 0) {
		printf("v4l2enc: ok (no pictures given)\n");
		return (0);
	}
	if ((in = fopen(argv[0], "rb")) == NULL)
		err(1, "%s", argv[0]);
	if ((out = fopen(argv[1], "wb")) == NULL)
		err(1, "%s", argv[1]);
	frame = (size_t)width * height * 3 / 2;
	if ((picture = malloc(frame)) == NULL)
		err(1, "malloc");

	/* The pictures first: the stream is of their size. */
	f.fmt.pix_mp.width = width;
	f.fmt.pix_mp.height = height;
	f.fmt.pix_mp.pixelformat = PIX_NV12;
	f.fmt.pix_mp.num_planes = 1;
	ask(VIDIOC_S_FMT, &f, "VIDIOC_S_FMT of the pictures");
	stride = f.fmt.pix_mp.plane_fmt[0].bytesperline;
	lines = f.fmt.pix_mp.height;
	if (stride < width || lines < height ||
	    f.fmt.pix_mp.plane_fmt[0].sizeimage < stride * lines * 3 / 2)
		errx(1, "pictures of %ux%u in %ux%u, %u bytes", width, height, stride, lines,
		    f.fmt.pix_mp.plane_fmt[0].sizeimage);
	sel.r.width = width;
	sel.r.height = height;
	ask(VIDIOC_S_SELECTION, &sel, "VIDIOC_S_SELECTION");
	if (sel.r.width != width || sel.r.height != height)
		errx(1, "a picture of %ux%u, not %ux%u", sel.r.width, sel.r.height, width, height);
	memset(&f, 0, sizeof(f));
	f.type = CAPTURE;
	f.fmt.pix_mp.pixelformat = stream;
	f.fmt.pix_mp.num_planes = 1;
	ask(VIDIOC_S_FMT, &f, "VIDIOC_S_FMT of the stream");
	if (f.fmt.pix_mp.pixelformat != stream || f.fmt.pix_mp.plane_fmt[0].sizeimage == 0)
		errx(1, "a stream of format %#x in buffers of %u bytes", f.fmt.pix_mp.pixelformat,
		    f.fmt.pix_mp.plane_fmt[0].sizeimage);
	fprintf(stderr, "pictures: %ux%u in %ux%u; stream: %ux%u in buffers of %u bytes\n", width,
	    height, stride, lines, f.fmt.pix_mp.width, f.fmt.pix_mp.height,
	    f.fmt.pix_mp.plane_fmt[0].sizeimage);
	parm.parm.output.numerator = 1;
	parm.parm.output.denominator = rate;
	ask(VIDIOC_S_PARM, &parm, "VIDIOC_S_PARM");
	if (parm.parm.output.denominator != rate * parm.parm.output.numerator)
		errx(1, "a rate of %u/%u", parm.parm.output.denominator, parm.parm.output.numerator);
	control = (struct v4l2_control){ .id = CID_BITRATE, .value = (int32_t)bits };
	ask(VIDIOC_S_CTRL, &control, "VIDIOC_S_CTRL of the bit rate");
	control = (struct v4l2_control){ .id = CID_BITRATE_MODE, .value = constant };
	ask(VIDIOC_S_CTRL, &control, "VIDIOC_S_CTRL of the bit rate mode");
	if (gop != 0) {
		control = (struct v4l2_control){ .id = CID_GOP_SIZE, .value = (int32_t)gop };
		ask(VIDIOC_S_CTRL, &control, "VIDIOC_S_CTRL of the key frames' distance");
	}
	control = (struct v4l2_control){ .id = CID_BITRATE };
	ask(VIDIOC_G_CTRL, &control, "VIDIOC_G_CTRL");
	if (control.value != (int32_t)bits)
		errx(1, "a bit rate of %d, not %u", control.value, bits);
	ask(VIDIOC_SUBSCRIBE_EVENT, &sub, "VIDIOC_SUBSCRIBE_EVENT");

	make(&pictures);
	make(&streams);
	for (unsigned i = 0; i < pictures.count; i++)
		free_pictures[nfree++] = i;
	for (unsigned i = 0; i < streams.count; i++)
		give(&streams, i, 0, 0);
	type = OUTPUT;
	ask(VIDIOC_STREAMON, &type, "VIDIOC_STREAMON of the pictures");
	type = CAPTURE;
	ask(VIDIOC_STREAMON, &type, "VIDIOC_STREAMON of the stream");

	while (!last && failed == NULL) {
		struct pollfd p = { .fd = fd, .events = POLLIN | POLLOUT | POLLPRI };
		struct v4l2_event event;
		int n;

		while (!stopped && nfree > 0) {
			unsigned index = free_pictures[nfree - 1];
			uint8_t *to = pictures.at[index];

			if (fread(picture, 1, frame, in) != frame) {
				ask(VIDIOC_ENCODER_CMD, &stop, "VIDIOC_ENCODER_CMD");
				stopped = 1;
				break;
			}
			nfree--;
			/* Luma, then the two chroma samples side by side, below the buffer's lines. */
			for (unsigned y = 0; y < height; y++)
				memcpy(to + (size_t)y * stride, picture + (size_t)y * width, width);
			for (unsigned y = 0; y < height / 2; y++)
				memcpy(to + (size_t)(lines + y) * stride,
				    picture + (size_t)(height + y) * width, width);
			give(&pictures, index, (size_t)stride * lines * 3 / 2, ++given);
		}
		if ((n = poll(&p, 1, 5000)) < 0)
			err(1, "poll");
		if (n == 0)
			errx(1, "nothing in 5 s: %u pictures given, %u buffers of the stream, stopped %d",
			    given, got, stopped);
		if (p.revents & POLLERR)
			errx(1, "poll says POLLERR");
		if (p.revents & POLLPRI) {
			while (ioctl(fd, VIDIOC_DQEVENT, &event) == 0) {
				if (event.type == EVENT_EOS)
					ended = 1;
			}
		}
		if (p.revents & POLLOUT) {
			struct v4l2_plane plane = { 0 };
			struct v4l2_buffer buf = { .type = OUTPUT, .memory = MEMORY_MMAP,
			    .m.planes = &plane, .length = 1 };

			while (ioctl(fd, VIDIOC_DQBUF, &buf) == 0)
				free_pictures[nfree++] = buf.index;
			if (errno != EAGAIN)
				err(1, "VIDIOC_DQBUF of the pictures");
		}
		if (p.revents & POLLIN) {
			struct v4l2_plane plane = { 0 };
			struct v4l2_buffer buf = { .type = CAPTURE, .memory = MEMORY_MMAP,
			    .m.planes = &plane, .length = 1 };

			while (!last && ioctl(fd, VIDIOC_DQBUF, &buf) == 0) {
				if (plane.bytesused != 0) {
					int stamp = (int)(buf.timestamp.tv_sec * 1000 +
					    buf.timestamp.tv_usec / 1000);

					if (got == 0 && (buf.flags & FLAG_KEYFRAME) == 0)
						key = 0;
					if (stamp <= before)
						failed = "the stamps are out of order";
					before = stamp;
					got++;
					total += plane.bytesused;
					fwrite(streams.at[buf.index], 1, plane.bytesused, out);
				}
				if (buf.flags & FLAG_LAST)
					last = 1;
				else
					give(&streams, buf.index, 0, 0);
			}
			if (!last && errno != EAGAIN && errno != EPIPE)
				err(1, "VIDIOC_DQBUF of the stream");
		}
	}
	if (failed == NULL) {
		struct v4l2_plane plane = { 0 };
		struct v4l2_buffer buf = { .type = CAPTURE, .memory = MEMORY_MMAP, .m.planes = &plane,
		    .length = 1 };
		struct v4l2_event event;

		/* A buffer given after the last one came may come back, empty and marked last too. */
		while (ioctl(fd, VIDIOC_DQBUF, &buf) == 0) {
			if (plane.bytesused != 0 || (buf.flags & FLAG_LAST) == 0)
				failed = "a buffer of the stream after the last";
		}
		if (errno != EPIPE && failed == NULL)
			failed = "no EPIPE after the last buffer";
		while (ioctl(fd, VIDIOC_DQEVENT, &event) == 0) {
			if (event.type == EVENT_EOS)
				ended = 1;
		}
		if (!ended && failed == NULL)
			failed = "no end of stream event";
		if (got != given && failed == NULL)
			failed = "not every picture made a buffer of the stream";
		if (!key && failed == NULL)
			failed = "the stream does not begin with a key frame";
	}
	type = OUTPUT;
	ask(VIDIOC_STREAMOFF, &type, "VIDIOC_STREAMOFF of the pictures");
	type = CAPTURE;
	ask(VIDIOC_STREAMOFF, &type, "VIDIOC_STREAMOFF of the stream");
	close(fd);
	fclose(out);
	fprintf(stderr, "%u pictures, %u buffers of the stream, %zu bytes\n", given, got, total);
	if (failed != NULL)
		errx(1, "%s", failed);
	printf("v4l2enc: ok\n");
	return (0);
}
