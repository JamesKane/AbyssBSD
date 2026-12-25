/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * uaudio_unplug: a USB audio device pulled out while a program plays on it (docs/devices/audio.md
 * stage A5). Runs only in the case that sets `abyss.test.unplug` (`x86_64-uaudio-unplug`), where
 * `cargo xtask test` unplugs the device when this program prints "uaudio-unplug: now". The
 * program must see its writes fail (not hang), be able to close the descriptor, and then find the
 * device gone from /dev/sndstat and /dev/dsp0.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/types.h>
#include <sys/ioctl.h>
#include <sys/kenv.h>
#include <kenv.h>
#include <sys/soundcard.h>

#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define	RATE	48000

static double
now(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return ((double)ts.tv_sec + (double)ts.tv_nsec / 1e9);
}

static int
listed(void)
{
	char buf[2048];
	ssize_t n;
	int fd;

	fd = open("/dev/sndstat", O_RDONLY);
	if (fd < 0)
		return (0);
	n = read(fd, buf, sizeof(buf) - 1);
	close(fd);
	if (n <= 0)
		return (0);
	buf[n] = '\0';
	return (strstr(buf, "pcm0") != NULL);
}

int
main(void)
{
	static int16_t buf[4096];
	char word[16];
	double marked = 0, failed_at = 0, t;
	int fd, v, writes = 0, i;

	if (kenv(KENV_GET, "abyss.test.unplug", word, sizeof(word)) < 0) {
		printf("uaudio-unplug: skipped, not the unplug case\n");
		return (0);
	}
	/* A hung write is a failed test: the case's own timeout is long. */
	alarm(60);
	for (i = 0; i < 4096; i += 2)
		buf[i] = buf[i + 1] = (int16_t)(((i / 64) & 1) ? 6000 : -6000);
	/* The device may still be attaching: wait for it, as long as the attach test would. */
	t = now();
	while ((fd = open("/dev/dsp0", O_WRONLY)) < 0 && now() - t < 20)
		usleep(50000);
	if (fd < 0) {
		printf("uaudio-unplug: no /dev/dsp0 to play on (errno %d)\n", errno);
		return (1);
	}
	v = AFMT_S16_LE;
	ioctl(fd, SNDCTL_DSP_SETFMT, &v);
	v = 2;
	ioctl(fd, SNDCTL_DSP_CHANNELS, &v);
	v = RATE;
	ioctl(fd, SNDCTL_DSP_SPEED, &v);
	for (;;) {
		ssize_t w = write(fd, buf, sizeof(buf));

		t = now();
		if (w <= 0) {
			failed_at = t;
			break;
		}
		writes++;
		if (writes == 6 && marked == 0) {
			/* Playing: the harness pulls the device out now. */
			printf("uaudio-unplug: now\n");
			fflush(stdout);
			marked = t;
		}
		if (marked != 0 && t - marked > 20) {
			printf("uaudio-unplug: writes still succeed 20 s after the unplug\n");
			return (1);
		}
	}
	if (marked == 0) {
		printf("uaudio-unplug: a write failed before the unplug (errno %d)\n", errno);
		return (1);
	}
	printf("uaudio-unplug: the write failed %.2f s after the unplug (errno %d)\n",
	    failed_at - marked, errno);
	if (close(fd) != 0 && errno != ENXIO && errno != EIO)
		printf("uaudio-unplug: close: errno %d (accepted)\n", errno);
	/* The device node and its listing go with the device. */
	for (i = 0; i < 50 && listed(); i++)
		usleep(100000);
	if (listed()) {
		printf("uaudio-unplug: pcm0 is still in /dev/sndstat\n");
		return (1);
	}
	fd = open("/dev/dsp0", O_WRONLY);
	if (fd >= 0) {
		printf("uaudio-unplug: /dev/dsp0 still opens\n");
		return (1);
	}
	printf("uaudio-unplug: ok\n");
	return (0);
}
