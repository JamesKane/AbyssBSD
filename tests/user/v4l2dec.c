/*-
 * SPDX-License-Identifier: BSD-3-Clause
 *
 * v4l2dec: a video decoder through its Video for Linux 2 memory-to-memory device (/dev/video0,
 * sys/v4l2), as the stateful decoder interface has a program use it. Skips (exits 0) when the
 * machine has no such device, and, with no stream named, once it has asked the device what it
 * is: only the Radxa Dragon Q8B has one, and opening it starts the codec's firmware.
 *
 *	v4l2dec [-deix] [-g WIDTHxHEIGHT] [-k N] stream.h264 [pictures.nv12]
 *
 * decodes a stream of the codec its name says: H.264 (any name) or HEVC (.h265, .hevc) in
 * Annex B form, whose pictures each begin with an access unit delimiter, or VP9 in an IVF file
 * (.ivf). It writes the visible part of every picture as NV12. It sets the stream's queue
 * up, feeds it, waits to be told the stream's settings, sets the pictures' queue up for them,
 * and ends the stream with the decoder's stop command, which must bring a last buffer, an end
 * of stream event and then EPIPE. With -e it sets the pictures' queue up before the first
 * stream buffer instead, as a program that knows the stream from its container does, and keeps
 * its buffers when the stream's settings come if they are large and many enough. -g is the size
 * it says the stream has, which may be wrong. With -k it seeks once N pictures have come: it
 * stops both queues, starts them again and gives the stream from its beginning, and only the
 * pictures from then on are written. Pictures of more than 8 bits are written as P010. When the
 * stream's settings change on the way, it takes the pictures up to the one marked last and
 * then sets the pictures' queue up anew; with -i it does so at once, losing those. With -x
 * the pictures' buffers are exported and read through their descriptors; with -d they are
 * buffers of the first graphics card (/dev/dri/card0 to card3), given to the decoder by descriptor.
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

/* The two requests of a graphics card this needs. */
struct drm_mode_create_dumb {
	uint32_t height, width, bpp, flags, handle, pitch;
	uint64_t size;
};
struct drm_prime_handle {
	uint32_t handle, flags;
	int32_t fd;
};
#define	DRM_IOCTL_PRIME_HANDLE_TO_FD	_IOWR('d', 0x2d, struct drm_prime_handle)
#define	DRM_IOCTL_MODE_CREATE_DUMB	_IOWR('d', 0xb2, struct drm_mode_create_dumb)
#define	CAP_M2M_MPLANE		0x00004000
#define	CAP_STREAMING		0x04000000
#define	FOURCC(a, b, c, d)	((a) | (b) << 8 | (c) << 16 | (uint32_t)(d) << 24)
#define	PIX_H264		FOURCC('H', '2', '6', '4')
#define	PIX_HEVC		FOURCC('H', 'E', 'V', 'C')
#define	PIX_VP90		FOURCC('V', 'P', '9', '0')
#define	PIX_NV12		FOURCC('N', 'V', '1', '2')
#define	PIX_P010		FOURCC('P', '0', '1', '0')
#define	FLAG_ERROR		0x40
#define	FLAG_LAST		0x00100000
#define	EVENT_EOS		2
#define	EVENT_SOURCE_CHANGE	5
#define	SEL_TGT_COMPOSE		0x100
#define	CID_MIN_CAPTURE		(0x00980900 + 39)
#define	DEC_CMD_STOP		1

#define	STREAM_BUFFERS		4
#define	MOST_BUFFERS		32

static int fd;
static const char *failed;

struct buffers {
	int type;
	unsigned count;
	void *at[MOST_BUFFERS];
	size_t length[MOST_BUFFERS];
	/* How the buffers are had: mapped from the device, exported, or another device's. */
	enum { MAPPED, EXPORTED, IMPORTED } how;
	int fds[MOST_BUFFERS];
};

static struct buffers streams = { .type = OUTPUT }, pictures = { .type = CAPTURE };
static unsigned stride, lines, sample = 1;
static struct v4l2_rect visible;
static int pictures_on;
static unsigned picture_bytes;
static int card = -1;

static void
ask(unsigned long request, void *arg, const char *name)
{
	if (ioctl(fd, request, arg) != 0)
		err(1, "%s", name);
}

/* Makes `count` buffers of a queue and maps them. */
static void
make(struct buffers *b, unsigned count)
{
	struct v4l2_requestbuffers req = { .count = count, .type = b->type,
	    .memory = b->how == IMPORTED ? MEMORY_DMABUF : MEMORY_MMAP };

	ask(VIDIOC_REQBUFS, &req, "VIDIOC_REQBUFS");
	if (req.count < count || req.count > MOST_BUFFERS)
		errx(1, "asked for %u buffers, got %u", count, req.count);
	b->count = req.count;
	for (unsigned i = 0; i < b->count; i++) {
		struct v4l2_plane plane = { 0 };
		struct v4l2_buffer buf = { .index = i, .type = b->type, .memory = req.memory,
		    .m.planes = &plane, .length = 1 };
		int from = fd;
		off_t offset;

		b->fds[i] = -1;
		if (b->how == IMPORTED) {
			/* A buffer of the card, of whole pages. */
			struct drm_mode_create_dumb dumb = { .width = 1024, .bpp = 32,
			    .height = (picture_bytes + 4095) / 4096 };
			struct drm_prime_handle prime = { .flags = O_CLOEXEC | O_RDWR };

			/* The first card there is. */
			for (int n = 0; card < 0 && n < 4; n++) {
				char name[32];

				snprintf(name, sizeof(name), "/dev/dri/card%d", n);
				card = open(name, O_RDWR);
			}
			if (card < 0)
				err(1, "/dev/dri/card0 to card3");
			if (ioctl(card, DRM_IOCTL_MODE_CREATE_DUMB, &dumb) != 0)
				err(1, "a buffer of the card");
			prime.handle = dumb.handle;
			if (ioctl(card, DRM_IOCTL_PRIME_HANDLE_TO_FD, &prime) != 0)
				err(1, "a descriptor for the card's buffer");
			b->fds[i] = from = prime.fd;
			b->length[i] = dumb.size;
			offset = 0;
		} else {
			ask(VIDIOC_QUERYBUF, &buf, "VIDIOC_QUERYBUF");
			b->length[i] = plane.length;
			offset = plane.m.mem_offset;
			if (b->how == EXPORTED) {
				struct v4l2_exportbuffer e = { .type = b->type, .index = i,
				    .flags = O_CLOEXEC | O_RDWR };

				ask(VIDIOC_EXPBUF, &e, "VIDIOC_EXPBUF");
				b->fds[i] = from = e.fd;
				offset = 0;
			}
		}
		b->at[i] = mmap(NULL, b->length[i], PROT_READ | PROT_WRITE, MAP_SHARED, from,
		    offset);
		if (b->at[i] == MAP_FAILED)
			err(1, "mmap of buffer %u (%zu bytes at %#jx)", i, b->length[i],
			    (uintmax_t)offset);
	}
}

static void
unmake(struct buffers *b)
{
	struct v4l2_requestbuffers req = { .count = 0, .type = b->type,
	    .memory = b->how == IMPORTED ? MEMORY_DMABUF : MEMORY_MMAP };

	for (unsigned i = 0; i < b->count; i++) {
		munmap(b->at[i], b->length[i]);
		if (b->fds[i] >= 0)
			close(b->fds[i]);
	}
	b->count = 0;
	ask(VIDIOC_REQBUFS, &req, "VIDIOC_REQBUFS of none");
}

static void
give(struct buffers *b, unsigned index, size_t used, unsigned stamp)
{
	struct v4l2_plane plane = { .bytesused = (uint32_t)used, .length = (uint32_t)b->length[index] };
	struct v4l2_buffer buf = { .index = index, .type = b->type,
	    .memory = b->how == IMPORTED ? MEMORY_DMABUF : MEMORY_MMAP,
	    .m.planes = &plane, .length = 1, .timestamp = { .tv_sec = stamp / 1000,
	    .tv_usec = (stamp % 1000) * 1000 } };

	if (b->how == IMPORTED)
		plane.m.fd = b->fds[index];

	ask(VIDIOC_QBUF, &buf, "VIDIOC_QBUF");
}

/*
 * Sets the pictures' queue up for the stream as the device now says it is. With `keep`, the
 * buffers there are stay if they do for it.
 */
static void
start_pictures(int keep)
{
	struct v4l2_format f = { .type = CAPTURE };
	struct v4l2_selection sel = { .type = CAPTURE, .target = SEL_TGT_COMPOSE };
	struct v4l2_control least = { .id = CID_MIN_CAPTURE };
	int type = CAPTURE;

	ask(VIDIOC_G_FMT, &f, "VIDIOC_G_FMT of the pictures");
	ask(VIDIOC_G_CTRL, &least, "VIDIOC_G_CTRL");
	keep = keep && pictures_on && f.fmt.pix_mp.plane_fmt[0].sizeimage <= picture_bytes &&
	    (unsigned)least.value <= pictures.count;
	if (pictures_on && !keep) {
		ask(VIDIOC_STREAMOFF, &type, "VIDIOC_STREAMOFF of the pictures");
		unmake(&pictures);
	}
	if ((f.fmt.pix_mp.pixelformat != PIX_NV12 && f.fmt.pix_mp.pixelformat != PIX_P010) ||
	    f.fmt.pix_mp.num_planes != 1)
		errx(1, "pictures of format %#x in %u planes", f.fmt.pix_mp.pixelformat,
		    f.fmt.pix_mp.num_planes);
	sample = f.fmt.pix_mp.pixelformat == PIX_P010 ? 2 : 1;
	stride = f.fmt.pix_mp.plane_fmt[0].bytesperline;
	lines = f.fmt.pix_mp.height;
	ask(VIDIOC_G_SELECTION, &sel, "VIDIOC_G_SELECTION");
	visible = sel.r;
	if ((visible.left + visible.width) * sample > stride ||
	    visible.top + visible.height > lines)
		errx(1, "a visible part of %ux%u at %d,%d in %ux%u", visible.width, visible.height,
		    visible.left, visible.top, stride, lines);
	fprintf(stderr, "pictures: %ux%u in %ux%u, %u bytes a sample, %u bytes, at least %d buffers%s\n",
	    visible.width, visible.height, stride, lines, sample,
	    f.fmt.pix_mp.plane_fmt[0].sizeimage, least.value, keep ? ", buffers kept" : "");
	if (keep)
		return;
	picture_bytes = f.fmt.pix_mp.plane_fmt[0].sizeimage;
	make(&pictures, (unsigned)least.value + 2);
	for (unsigned i = 0; i < pictures.count; i++)
		give(&pictures, i, 0, 0);
	ask(VIDIOC_STREAMON, &type, "VIDIOC_STREAMON of the pictures");
	pictures_on = 1;
}

/* Writes the visible part of a picture. */
static void
write_picture(FILE *out, const uint8_t *p, size_t used)
{
	size_t need = (size_t)stride * lines + (size_t)stride * (visible.top + visible.height) / 2;

	if (used < need) {
		failed = "a picture shorter than its format";
		return;
	}
	if (out == NULL)
		return;
	for (unsigned y = 0; y < visible.height; y++)
		fwrite(p + (size_t)(visible.top + y) * stride + visible.left * sample, 1,
		    visible.width * sample, out);
	p += (size_t)stride * lines;
	for (unsigned y = 0; y < visible.height / 2; y++)
		fwrite(p + (size_t)(visible.top / 2 + y) * stride + visible.left * sample, 1,
		    visible.width * sample, out);
}

static uint32_t codec = PIX_H264;

/*
 * Where the picture that begins at `from` ends: at the next access unit delimiter, or for an
 * IVF file at the end of the frame whose header is at `from`; `*skip` is then that header's
 * length.
 */
static size_t
next_unit(const uint8_t *s, size_t from, size_t len, size_t *skip)
{
	*skip = 0;
	if (codec == PIX_VP90) {
		size_t size;

		if (from + 12 > len)
			return (len);
		size = s[from] | s[from + 1] << 8 | s[from + 2] << 16 | (size_t)s[from + 3] << 24;
		*skip = 12;
		return (from + 12 + size > len ? len : from + 12 + size);
	}
	for (size_t i = from + 4; i + 4 <= len; i++) {
		int delimiter = codec == PIX_HEVC ? ((s[i + 3] >> 1) & 0x3f) == 35 :
		    (s[i + 3] & 0x1f) == 9;

		if (s[i] == 0 && s[i + 1] == 0 && s[i + 2] == 1 && delimiter)
			return (i > 0 && s[i - 1] == 0 ? i - 1 : i);
	}
	return (len);
}

int
main(int argc, char **argv)
{
	struct v4l2_capability cap;
	struct v4l2_fmtdesc desc = { .type = OUTPUT };
	struct v4l2_format f = { .type = OUTPUT };
	struct v4l2_event_subscription sub = { 0 };
	struct v4l2_decoder_cmd stop = { .cmd = DEC_CMD_STOP };
	int early = 0, type = OUTPUT, ch, stopped = 0, last = 0, ended = 0;
	unsigned free_streams[STREAM_BUFFERS], nfree = 0, given = 0, got = 0, bad = 0, changes = 0;
	unsigned width = 0, height = 0, seek_after = 0;
	int at_once = 0, changing = 0, ahead = 0;
	size_t first = 0;
	uint8_t *stream;
	size_t len, at = 0;
	FILE *in, *out = NULL;

	while ((ch = getopt(argc, argv, "deg:ik:x")) != -1) {
		if (ch == 'e')
			early = 1;
		else if (ch == 'd')
			pictures.how = IMPORTED;
		else if (ch == 'i')
			at_once = 1;
		else if (ch == 'x')
			pictures.how = EXPORTED;
		else if (ch == 'k')
			seek_after = (unsigned)atoi(optarg);
		else if (ch == 'g' && sscanf(optarg, "%ux%u", &width, &height) != 2)
			errx(1, "-g WIDTHxHEIGHT");
	}
	argc -= optind;
	argv += optind;
	if (access("/dev/video0", F_OK) != 0) {
		printf("v4l2dec: no /dev/video0, skipped\n");
		return (0);
	}
	if (argc < 1) {
		printf("v4l2dec: no stream named, skipped\n");
		return (0);
	}
	if ((in = fopen(argv[0], "rb")) == NULL)
		err(1, "%s", argv[0]);
	fseek(in, 0, SEEK_END);
	len = (size_t)ftell(in);
	rewind(in);
	if ((stream = malloc(len)) == NULL || fread(stream, 1, len, in) != len)
		err(1, "reading %s", argv[0]);
	fclose(in);
	if (argc > 1 && (out = fopen(argv[1], "wb")) == NULL)
		err(1, "%s", argv[1]);
	if (strstr(argv[0], ".h265") != NULL || strstr(argv[0], ".hevc") != NULL)
		codec = PIX_HEVC;
	else if (strstr(argv[0], ".ivf") != NULL) {
		codec = PIX_VP90;
		/* The file's own header. */
		at = len < 32 ? len : 32;
	}
	first = at;

	if ((fd = open("/dev/video0", O_RDWR | O_NONBLOCK)) < 0)
		err(1, "/dev/video0");
	ask(VIDIOC_QUERYCAP, &cap, "VIDIOC_QUERYCAP");
	if ((cap.device_caps & (CAP_M2M_MPLANE | CAP_STREAMING)) != (CAP_M2M_MPLANE | CAP_STREAMING))
		errx(1, "capabilities %#x", cap.device_caps);
	fprintf(stderr, "%s, %s, %s\n", cap.card, cap.driver, cap.bus_info);
	for (desc.index = 0; ; desc.index++) {
		if (ioctl(fd, VIDIOC_ENUM_FMT, &desc) != 0) {
			printf("v4l2dec: the decoder has no format %#x, skipped\n", codec);
			return (0);
		}
		if (desc.pixelformat == codec)
			break;
	}
	f.fmt.pix_mp.pixelformat = codec;
	f.fmt.pix_mp.width = width;
	f.fmt.pix_mp.height = height;
	ask(VIDIOC_S_FMT, &f, "VIDIOC_S_FMT of the stream");
	if (f.fmt.pix_mp.pixelformat != codec || f.fmt.pix_mp.plane_fmt[0].sizeimage == 0)
		errx(1, "the stream's format came back as %#x of %u bytes", f.fmt.pix_mp.pixelformat,
		    f.fmt.pix_mp.plane_fmt[0].sizeimage);
	sub.type = EVENT_SOURCE_CHANGE;
	ask(VIDIOC_SUBSCRIBE_EVENT, &sub, "VIDIOC_SUBSCRIBE_EVENT");
	sub.type = EVENT_EOS;
	ask(VIDIOC_SUBSCRIBE_EVENT, &sub, "VIDIOC_SUBSCRIBE_EVENT");
	make(&streams, STREAM_BUFFERS);
	for (unsigned i = 0; i < STREAM_BUFFERS; i++)
		free_streams[nfree++] = i;
	ask(VIDIOC_STREAMON, &type, "VIDIOC_STREAMON of the stream");
	if (early)
		start_pictures(0);

	while (!last && failed == NULL) {
		struct pollfd p = { .fd = fd, .events = POLLIN | POLLOUT | POLLPRI };
		struct v4l2_event event;
		int n;

		if (seek_after != 0 && got >= seek_after && pictures_on) {
			/* A seek: both queues stop, and the stream comes again from its start. */
			type = OUTPUT;
			ask(VIDIOC_STREAMOFF, &type, "VIDIOC_STREAMOFF for the seek");
			type = CAPTURE;
			ask(VIDIOC_STREAMOFF, &type, "VIDIOC_STREAMOFF for the seek");
			seek_after = 0;
			got = 0;
			stopped = 0;
			at = first;
			nfree = 0;
			for (unsigned i = 0; i < STREAM_BUFFERS; i++)
				free_streams[nfree++] = i;
			if (out != NULL && (fflush(out) != 0 || ftruncate(fileno(out), 0) != 0 ||
			    fseek(out, 0, SEEK_SET) != 0))
				err(1, "truncating the pictures");
			type = OUTPUT;
			ask(VIDIOC_STREAMON, &type, "VIDIOC_STREAMON after the seek");
			for (unsigned i = 0; i < pictures.count; i++)
				give(&pictures, i, 0, 0);
			type = CAPTURE;
			ask(VIDIOC_STREAMON, &type, "VIDIOC_STREAMON after the seek");
		}

		while (at < len && nfree > 0) {
			size_t skip, end = next_unit(stream, at, len, &skip);
			unsigned index = free_streams[--nfree];

			at += skip;
			if (at >= end) {
				nfree++;
				at = end;
				continue;
			}
			if (end - at > streams.length[index])
				errx(1, "a picture of %zu bytes, a buffer of %zu", end - at,
				    streams.length[index]);
			memcpy(streams.at[index], stream + at, end - at);
			give(&streams, index, end - at, ++given);
			at = end;
		}
		if (at == len && !stopped) {
			ask(VIDIOC_DECODER_CMD, &stop, "VIDIOC_DECODER_CMD");
			stopped = 1;
		}
		if ((n = poll(&p, 1, 5000)) < 0)
			err(1, "poll");
		if (n == 0)
			errx(1, "nothing in 5 s: %u of the stream given, %u pictures, stopped %d", given,
			    got, stopped);
		if (p.revents & POLLERR)
			errx(1, "poll says POLLERR");
		if (p.revents & POLLPRI) {
			while (ioctl(fd, VIDIOC_DQEVENT, &event) == 0) {
				if (event.type == EVENT_SOURCE_CHANGE) {
					changes++;
					if (ahead)
						/* Its last picture was taken before it was read. */
						ahead = 0;
					else if (pictures_on && !at_once && changes > 1)
						changing = 1;
					else
						start_pictures(early && changes == 1);
				} else if (event.type == EVENT_EOS)
					ended = 1;
			}
		}
		if (p.revents & POLLOUT) {
			struct v4l2_plane plane = { 0 };
			struct v4l2_buffer buf = { .type = OUTPUT, .memory = MEMORY_MMAP,
			    .m.planes = &plane, .length = 1 };

			while (ioctl(fd, VIDIOC_DQBUF, &buf) == 0)
				free_streams[nfree++] = buf.index;
			if (errno != EAGAIN)
				err(1, "VIDIOC_DQBUF of the stream");
		}
		if (p.revents & POLLIN) {
			struct v4l2_plane plane = { 0 };
			struct v4l2_buffer buf = { .type = CAPTURE, .memory = MEMORY_MMAP,
			    .m.planes = &plane, .length = 1 };

			int anew = 0;

			while (!last && !anew && ioctl(fd, VIDIOC_DQBUF, &buf) == 0) {
				if (buf.flags & FLAG_ERROR)
					bad++;
				else if (plane.bytesused != 0) {
					got++;
					write_picture(out, pictures.at[buf.index], plane.bytesused);
				}
				if (buf.flags & FLAG_LAST) {
					if (changing || !stopped) {
						/*
						 * The last of the old size. It may be taken here before
						 * the event that tells of the change is read above.
						 */
						ahead = !changing;
						changing = 0;
						start_pictures(0);
						anew = 1;
						continue;
					}
					last = 1;
				} else
					give(&pictures, buf.index, 0, 0);
			}
			if (!last && !anew && errno != EAGAIN && errno != EPIPE)
				err(1, "VIDIOC_DQBUF of the pictures");
		}
	}
	if (failed == NULL) {
		struct v4l2_plane plane = { 0 };
		struct v4l2_buffer buf = { .type = CAPTURE, .memory = MEMORY_MMAP, .m.planes = &plane,
		    .length = 1 };
		struct v4l2_event event;

		/* After the last buffer there is nothing more, and the program was told so. */
		if (ioctl(fd, VIDIOC_DQBUF, &buf) == 0 || errno != EPIPE)
			failed = "no EPIPE after the last buffer";
		while (ioctl(fd, VIDIOC_DQEVENT, &event) == 0) {
			if (event.type == EVENT_EOS)
				ended = 1;
		}
		if (!ended && failed == NULL)
			failed = "no end of stream event";
	}
	type = OUTPUT;
	ask(VIDIOC_STREAMOFF, &type, "VIDIOC_STREAMOFF of the stream");
	type = CAPTURE;
	ask(VIDIOC_STREAMOFF, &type, "VIDIOC_STREAMOFF of the pictures");
	unmake(&streams);
	unmake(&pictures);
	close(fd);
	if (out != NULL)
		fclose(out);
	fprintf(stderr, "%u pictures (%u not shown), settings %u times\n", got, bad, changes);
	if (failed != NULL)
		errx(1, "%s", failed);
	if (got == 0)
		errx(1, "no pictures");
	printf("v4l2dec: ok\n");
	return (0);
}
