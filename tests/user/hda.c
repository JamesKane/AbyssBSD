/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * hda: sound through an HD Audio codec (docs/devices/audio.md §9). Skips (exits 0) unless
 * /dev/sndstat lists an "(Analog" device (a codec that only plays has its jack type after the word),
 * which only the QEMU audio cases have. Plays a known signal on /dev/dsp0, which QEMU writes to a
 * file that `cargo xtask test` checks afterwards: 8
 * marker frames (left 20000, right -20000), then 0.8 s of a 1 kHz sine on the left (amplitude
 * 16000) and a 2 kHz sine on the right (amplitude 8000), and closes the device at once: the close
 * must let the end of the tone play. Then it opens /dev/dsp0
 * for capture, configures it, and reads a quarter of a second of frames from the codec's input.
 *
 * With more devices than the controller has output streams (the audio case: five, and four streams),
 * it plays to all of them: the last one's write must fail with EBUSY and not wait, as FreeBSD's
 * does, and play again once another has closed.
 *
 * The controller interrupts as blocks of a stream go by, and with dev.hdac.0.polling set plays as
 * well without.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/types.h>
#include <sys/ioctl.h>
#include <sys/kenv.h>
#include <kenv.h>
#include <sys/soundcard.h>
#include <sys/stat.h>
#include <sys/sysctl.h>

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static int failed;

#define	CHECK(cond, ...) do {						\
	if (!(cond)) {							\
		printf("hda: line %d: %s: ", __LINE__, #cond);		\
		printf("" __VA_ARGS__);					\
		printf(" (errno %d)\n", errno);				\
		failed++;						\
	}								\
} while (0)

/* One period of 1 kHz at 48 kHz, amplitude 8000 (tools: drivers/sound/hda/hw's TONE_1KHZ_48K). */
static const int16_t tone[48] = {
	0, 1044, 2071, 3061, 4000, 4870, 5657, 6347, 6928, 7391, 7727, 7932, 8000, 7932, 7727, 7391,
	6928, 6347, 5657, 4870, 4000, 3061, 2071, 1044, 0, -1044, -2071, -3061, -4000, -4870, -5657,
	-6347, -6928, -7391, -7727, -7932, -8000, -7932, -7727, -7391, -6928, -6347, -5657, -4870,
	-4000, -3061, -2071, -1044,
};

#define	RATE		48000
#define	TONE_FRAMES	38400
#define	GAP_FRAMES	9600

static int
is_hda(void)
{
	char buf[1024];
	int fd;
	ssize_t n;

	fd = open("/dev/sndstat", O_RDONLY);
	if (fd < 0)
		return (0);
	n = read(fd, buf, sizeof(buf) - 1);
	close(fd);
	if (n <= 0)
		return (0);
	buf[n] = '\0';
	if (strstr(buf, "(Analog") != NULL)
		return (1);
	/* A USB audio device (the uaudio case) plays and records the same way. */
	{
		char parent[32];
		size_t len = sizeof(parent);

		if (sysctlbyname("dev.pcm.0.%parent", parent, &len, NULL, 0) == 0 &&
		    strncmp(parent, "uaudio", 6) == 0)
			return (1);
	}
	return (0);
}

static int
has_input(void)
{
	int fd, mask = 0;

	fd = open("/dev/mixer0", O_RDONLY);
	if (fd < 0)
		return (0);
	if (ioctl(fd, SOUND_MIXER_READ_RECMASK, &mask) != 0)
		mask = 0;
	close(fd);
	return (mask != 0);
}

static void
level(int mixer, unsigned long req, int percent)
{
	int v = percent | percent << 8;

	CHECK(ioctl(mixer, req, &v) == 0, "mixer level");
}

static void
wait_ms(int ms)
{
	struct timespec ts = { ms / 1000, (ms % 1000) * 1000000L };

	nanosleep(&ts, NULL);
}

static void
play(void)
{
	static int16_t buf[(TONE_FRAMES + GAP_FRAMES + 8) * 2];
	size_t n = 0, i;
	int fd, mixer, v;

	mixer = open("/dev/mixer0", O_RDWR);
	CHECK(mixer >= 0, "open mixer");
	/* The codec's amplifier at 0 dB and the engine's gain at unity. */
	level(mixer, SOUND_MIXER_WRITE_VOLUME, 100);
	level(mixer, SOUND_MIXER_WRITE_PCM, 100);
	{
		int g = 0;

		CHECK(ioctl(mixer, SOUND_MIXER_READ_VOLUME, &g) == 0 && g == 0x6464,
		    "vol reads %#x", g);
	}
	close(mixer);

	fd = open("/dev/dsp0", O_WRONLY);
	CHECK(fd >= 0, "open dsp0 for playback");
	if (fd < 0)
		return;
	v = AFMT_S16_LE;
	CHECK(ioctl(fd, SNDCTL_DSP_SETFMT, &v) == 0 && v == AFMT_S16_LE, "format");
	v = 2;
	CHECK(ioctl(fd, SNDCTL_DSP_CHANNELS, &v) == 0 && v == 2, "channels");
	v = RATE;
	CHECK(ioctl(fd, SNDCTL_DSP_SPEED, &v) == 0 && v == RATE, "speed %d", v);

	for (i = 0; i < GAP_FRAMES; i++, n += 2)
		buf[n] = buf[n + 1] = 0;
	for (i = 0; i < 8; i++, n += 2) {
		buf[n] = 20000;
		buf[n + 1] = -20000;
	}
	for (i = 0; i < TONE_FRAMES; i++, n += 2) {
		buf[n] = 2 * tone[i % 48];
		buf[n + 1] = tone[(2 * i) % 48];
	}

	{
		const char *p = (const char *)buf;
		size_t left = n * sizeof(int16_t);

		while (left > 0) {
			ssize_t w = write(fd, p, left > 8192 ? 8192 : left);

			CHECK(w > 0, "write");
			if (w <= 0)
				break;
			/* A sync in the silence before the marker; the channel starts again after it. */
			if (left == n * sizeof(int16_t))
				CHECK(ioctl(fd, SNDCTL_DSP_SYNC, 0) == 0, "sync");
			p += w;
			left -= (size_t)w;
		}
	}
	/* No sync: the close plays what is queued. */
	close(fd);
	/* QEMU's own buffer empties into the file. */
	wait_ms(300);
}

static void
capture(void)
{
	char buf[8192];
	struct pollfd pfd;
	size_t want = RATE * 4 / 4, got = 0;
	int fd, v, rounds = 0;

	fd = open("/dev/dsp0", O_RDONLY);
	CHECK(fd >= 0, "open dsp0 for capture");
	if (fd < 0)
		return;
	v = AFMT_S16_LE;
	CHECK(ioctl(fd, SNDCTL_DSP_SETFMT, &v) == 0 && v == AFMT_S16_LE, "rec format");
	v = 2;
	CHECK(ioctl(fd, SNDCTL_DSP_CHANNELS, &v) == 0 && v == 2, "rec channels");
	v = RATE;
	CHECK(ioctl(fd, SNDCTL_DSP_SPEED, &v) == 0 && v == RATE, "rec speed");
	/* The first read starts the input; poll for the data, to give up if none comes. */
	while (got < want && rounds++ < 100) {
		ssize_t r;

		pfd.fd = fd;
		pfd.events = POLLIN;
		pfd.revents = 0;
		if (poll(&pfd, 1, 100) <= 0)
			continue;
		r = read(fd, buf, sizeof(buf) < want - got ? sizeof(buf) : want - got);
		CHECK(r > 0, "read");
		if (r <= 0)
			break;
		got += (size_t)r;
	}
	CHECK(got == want, "captured %zu of %zu bytes", got, want);
	close(fd);
}

#define	STREAMS		4	/* QEMU's ich9-intel-hda, each way. */

/* A second of silence: more than any buffer holds, so the write waits for the device. */
static int
silence(int fd)
{
	static int16_t frames[RATE * 2];

	return (write(fd, frames, sizeof(frames)) == (ssize_t)sizeof(frames) ? 0 : errno);
}

static void
all_streams(void)
{
	struct stat st;
	char path[32];
	int fd[STREAMS + 1], i, e;

	for (i = 0; i <= STREAMS; i++) {
		snprintf(path, sizeof(path), "/dev/dsp%d", i);
		if (stat(path, &st) != 0)
			return;
	}
	for (i = 0; i < STREAMS; i++) {
		snprintf(path, sizeof(path), "/dev/dsp%d", i);
		fd[i] = open(path, O_WRONLY);
		CHECK(fd[i] >= 0, "%s", path);
		e = silence(fd[i]);
		CHECK(e == 0, "%s: error %d", path, e);
	}
	snprintf(path, sizeof(path), "/dev/dsp%d", STREAMS);
	fd[STREAMS] = open(path, O_WRONLY);
	CHECK(fd[STREAMS] >= 0, "%s", path);
	alarm(20);
	e = silence(fd[STREAMS]);
	CHECK(e == EBUSY, "%s with no stream left: error %d", path, e);
	close(fd[STREAMS]);
	close(fd[0]);
	fd[STREAMS] = open(path, O_WRONLY);
	e = silence(fd[STREAMS]);
	CHECK(e == 0, "%s once a stream is free: error %d", path, e);
	alarm(0);
	for (i = 1; i <= STREAMS; i++)
		close(fd[i]);
	printf("hda: a device with no stream left says busy\n");
}

/* The interrupts of the HD Audio controller, or -1 if it is not in the list. */
static long
interrupts(void)
{
	static char names[65536];
	static unsigned long counts[8192];
	size_t nlen = sizeof(names), clen = sizeof(counts), i;
	const char *p;

	if (sysctlbyname("hw.intrnames", names, &nlen, NULL, 0) != 0 ||
	    sysctlbyname("hw.intrcnt", counts, &clen, NULL, 0) != 0)
		return (-1);
	for (p = names, i = 0; p < names + nlen && i < clen / sizeof(counts[0]);
	    p += strlen(p) + 1, i++)
		if (strstr(p, "hdac") != NULL)
			return ((long)counts[i]);
	return (-1);
}

/* The interrupts one second of silence takes. */
static long
interrupts_of_a_second(void)
{
	long before, after;
	int fd, v;

	fd = open("/dev/dsp0", O_WRONLY);
	CHECK(fd >= 0, "open dsp0");
	if (fd < 0)
		return (-1);
	v = AFMT_S16_LE;
	CHECK(ioctl(fd, SNDCTL_DSP_SETFMT, &v) == 0, "format");
	v = 2;
	CHECK(ioctl(fd, SNDCTL_DSP_CHANNELS, &v) == 0, "channels");
	v = RATE;
	CHECK(ioctl(fd, SNDCTL_DSP_SPEED, &v) == 0, "speed");
	before = interrupts();
	CHECK(before >= 0, "hdac0 has no interrupt");
	CHECK(silence(fd) == 0, "silence");
	CHECK(ioctl(fd, SNDCTL_DSP_SYNC, 0) == 0, "sync");
	after = interrupts();
	close(fd);
	return (after - before);
}

static void
interrupt_or_poll(void)
{
	size_t len = sizeof(int);
	long n;
	int v = -1;

	if (sysctlbyname("dev.hdac.0.polling", &v, &len, NULL, 0) != 0)
		return;
	CHECK(v == 0, "polling is %d", v);
	n = interrupts_of_a_second();
	/* One a block: at the least a few dozen, whatever the block. */
	CHECK(n >= 30, "%ld interrupts in a second", n);
	printf("hda: %ld interrupts in a second\n", n);
	v = 2;
	CHECK(sysctlbyname("dev.hdac.0.polling", NULL, NULL, &v, sizeof(v)) == -1 &&
	    errno == EINVAL, "polling takes 0 and 1");
	v = 1;
	CHECK(sysctlbyname("dev.hdac.0.polling", NULL, NULL, &v, sizeof(v)) == 0, "set polling");
	n = interrupts_of_a_second();
	CHECK(n == 0, "%ld interrupts while polling", n);
	v = 0;
	CHECK(sysctlbyname("dev.hdac.0.polling", NULL, NULL, &v, sizeof(v)) == 0, "clear polling");
	n = interrupts_of_a_second();
	CHECK(n >= 30, "%ld interrupts in a second after polling", n);
}

int
main(void)
{
	char word[16];

	if (!is_hda()) {
		printf("hda: skipped, no HD Audio device\n");
		return (0);
	}
	/* The native case plays its own signal into the file, and detaches the device. */
	if (kenv(KENV_GET, "abyss.test.native", word, sizeof(word)) >= 0) {
		printf("hda: skipped, the native case\n");
		return (0);
	}
	play();
	/* A codec with no input (QEMU's hda-output) has nothing to record. */
	if (has_input())
		capture();
	all_streams();
	interrupt_or_poll();
	if (failed != 0)
		return (1);
	printf("hda: ok\n");
	return (0);
}
