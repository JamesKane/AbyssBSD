/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * uaudio_aggregate: two USB audio devices as one (docs/devices/audio.md §4.5). Runs only in the
 * case that sets `abyss.test.aggregate` (`x86_64-uaudio-aggregate`), with two devices whose
 * output QEMU writes to two files. Makes the aggregate of pcm0 and pcm1 through
 * kern.abyss.snd_aggregate, plays two seconds of four channels on it (1 kHz on the first
 * member's, 500 Hz on the second's), which `cargo xtask test` then finds each in its own file,
 * and takes the aggregate away again.
 *
 * Exits 0 on success; prints what failed otherwise.
 */

#include <sys/types.h>
#include <sys/ioctl.h>
#include <sys/kenv.h>
#include <kenv.h>
#include <sys/soundcard.h>
#include <sys/sysctl.h>

#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define	RATE	48000
#define	FRAMES	(2 * RATE)

/* One period of 1 kHz at 48 kHz, amplitude 8000. */
static const int16_t tone[48] = {
	0, 1044, 2071, 3061, 4000, 4870, 5657, 6347, 6928, 7391, 7727, 7932, 8000, 7932, 7727, 7391,
	6928, 6347, 5657, 4870, 4000, 3061, 2071, 1044, 0, -1044, -2071, -3061, -4000, -4870, -5657,
	-6347, -6928, -7391, -7727, -7932, -8000, -7932, -7727, -7391, -6928, -6347, -5657, -4870,
	-4000, -3061, -2071, -1044,
};

static int
listed(const char *name)
{
	char buf[4096];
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
	return (strstr(buf, name) != NULL);
}

static int
control(const char *what)
{
	return (sysctlbyname("kern.abyss.snd_aggregate", NULL, NULL, what, strlen(what)));
}

int
main(void)
{
	static int16_t buf[1024 * 4];
	char word[16], got[128];
	size_t len = sizeof(got) - 1;
	int fd, i, n, v, at;

	if (kenv(KENV_GET, "abyss.test.aggregate", word, sizeof(word)) < 0) {
		printf("uaudio-aggregate: skipped, not the aggregate case\n");
		return (0);
	}
	alarm(60);
	for (i = 0; i < 100 && !(listed("pcm0:") && listed("pcm1:")); i++)
		usleep(100000);
	if (!listed("pcm0:") || !listed("pcm1:")) {
		printf("uaudio-aggregate: the two devices did not attach\n");
		return (1);
	}
	if (control("pcm0,pcm1") != 0) {
		printf("uaudio-aggregate: cannot make it (errno %d)\n", errno);
		return (1);
	}
	if (sysctlbyname("kern.abyss.snd_aggregate", got, &len, NULL, 0) != 0) {
		printf("uaudio-aggregate: cannot read it (errno %d)\n", errno);
		return (1);
	}
	got[len] = '\0';
	if (strcmp(got, "pcm64=pcm0,pcm1") != 0 || !listed("pcm64:")) {
		printf("uaudio-aggregate: listed as \"%s\"\n", got);
		return (1);
	}
	/* A member is not to be taken twice. */
	if (control("pcm0,pcm1") == 0 || errno != EBUSY) {
		printf("uaudio-aggregate: a second one was not refused (errno %d)\n", errno);
		return (1);
	}
	fd = open("/dev/dsp64", O_WRONLY);
	if (fd < 0) {
		printf("uaudio-aggregate: cannot open dsp64 (errno %d)\n", errno);
		return (1);
	}
	v = AFMT_S16_LE;
	ioctl(fd, SNDCTL_DSP_SETFMT, &v);
	v = 4;
	if (ioctl(fd, SNDCTL_DSP_CHANNELS, &v) != 0 || v != 4) {
		printf("uaudio-aggregate: %d channels\n", v);
		return (1);
	}
	v = RATE;
	ioctl(fd, SNDCTL_DSP_SPEED, &v);
	for (at = 0; at < FRAMES; at += n) {
		n = FRAMES - at < 1024 ? FRAMES - at : 1024;
		for (i = 0; i < n; i++) {
			buf[i * 4] = buf[i * 4 + 1] = tone[(at + i) % 48];
			/* Half the frequency: every other sample lies between two of the table's. */
			buf[i * 4 + 2] = buf[i * 4 + 3] = (int16_t)((tone[((at + i) / 2) % 48] +
			    tone[((at + i + 1) / 2) % 48]) / 2);
		}
		if (write(fd, buf, (size_t)n * 8) != (ssize_t)n * 8) {
			printf("uaudio-aggregate: write (errno %d)\n", errno);
			return (1);
		}
	}
	ioctl(fd, SNDCTL_DSP_SYNC, 0);
	close(fd);
	/* What the members and their converters still hold drains. */
	usleep(500000);
	if (control("-pcm64") != 0 || listed("pcm64:")) {
		printf("uaudio-aggregate: cannot take it away (errno %d)\n", errno);
		return (1);
	}
	if (open("/dev/dsp64", O_WRONLY) >= 0) {
		printf("uaudio-aggregate: /dev/dsp64 still opens\n");
		return (1);
	}
	printf("uaudio-aggregate: ok\n");
	return (0);
}
