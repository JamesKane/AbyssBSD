/* SPDX-License-Identifier: BSD-2-Clause */
/* Sets every mode of every connected monitor, and checks with nobody looking that
 *  - flips take as long as the mode's frames;
 *  - the driver's own report (dev.drmn.0.display) names the size, and no plane ran dry
 *    (dev.drmn.0.events);
 *  - two pictures have two checksums, and the first has its own again after the display
 *    slept;
 *  - a display that sleeps has no pipe on;
 *  - a second pipe, into an HDMI port with nothing on it, runs beside the first, and goes
 *    on and off without the first missing a frame.
 * A driver without dev.drmn.0.checksum is not asked for the sizes and checksums.
 * cc -o modescheck modescheck.c -I/usr/local/include -I/usr/local/include/libdrm -L/usr/local/lib -ldrm
 * Usage: modescheck /dev/dri/card1 [seconds to show each mode, 0] */
#include <sys/types.h>
#include <sys/mman.h>
#include <sys/sysctl.h>
#include <err.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <xf86drm.h>
#include <xf86drmMode.h>

static int fd, bad;
struct buf { uint32_t fb, handle, pitch; uint64_t size; uint32_t *p; };

static void drawn(struct buf *b, int w, int h, uint32_t tint) {
	uint64_t off;
	if (drmModeCreateDumbBuffer(fd, w, h, 32, 0, &b->handle, &b->pitch, &b->size)) err(1, "dumb");
	if (drmModeMapDumbBuffer(fd, b->handle, &off)) err(1, "map");
	b->p = mmap(0, b->size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, off);
	if (b->p == MAP_FAILED) err(1, "mmap");
	/* A white frame at the very edge, bars, and grey steps. */
	for (int y = 0; y < h; y++)
		for (int x = 0; x < w; x++) {
			uint32_t grey = (uint32_t)(x * 256 / w) * 0x010101;
			uint32_t bar = (uint32_t)(x * 8 / w), c = 0;
			if (bar & 1) c |= 0xff; if (bar & 2) c |= 0xff00; if (bar & 4) c |= 0xff0000;
			int edge = !x || !y || x == w - 1 || y == h - 1;
			b->p[y * (b->pitch / 4) + x] = edge ? 0xffffff : (y > h * 3 / 4 ? grey : c) ^ tint;
		}
	if (drmModeAddFB(fd, w, h, 24, 32, b->pitch, b->handle, &b->fb)) err(1, "addfb");
}

static void drop(struct buf *b) {
	drmModeRmFB(fd, b->fb);
	munmap(b->p, b->size);
	drmModeDestroyDumbBuffer(fd, b->handle);
}

static char *text(const char *name) {
	static char s[4][16384]; static int n;
	char *t = s[n++ % 4]; size_t len = sizeof s[0] - 1;
	if (sysctlbyname(name, t, &len, 0, 0)) err(1, "%s", name);
	t[len] = 0;
	return t;
}

/* Whether the driver sums up its frames and describes its pipes. */
static int reports(void) {
	return !sysctlbyname("dev.drmn.0.checksum", 0, &(size_t){ 0 }, 0, 0);
}

/* The checksum itself, without the frame's number. */
static char *checksum(void) {
	if (!reports()) return "";
	char *s = text("dev.drmn.0.checksum"), *p = strchr(s, ' ');
	if (p) p = strchr(p + 1, ' ');
	return p ? p : s;
}

static long underruns(void) {
	long total = 0, u;
	for (char *p = text("dev.drmn.0.events"); (p = strstr(p, "frames, ")); p++)
		if (sscanf(p, "frames, %ld", &u) == 1) total += u;
	return total;
}

static int flipped;
static void on_flip(int f, unsigned seq, unsigned s, unsigned us, void *data) {
	(void)f; (void)seq; (void)s; (void)us; (void)data; flipped = 1;
}

static int flip(uint32_t crtc, uint32_t fb) {
	drmEventContext ev = { .version = 2, .page_flip_handler = on_flip };
	struct pollfd p = { .fd = fd, .events = POLLIN };
	if (drmModePageFlip(fd, crtc, fb, DRM_MODE_PAGE_FLIP_EVENT, 0)) { warn("flip"); return -1; }
	for (flipped = 0; !flipped; drmHandleEvent(fd, &ev))
		if (poll(&p, 1, 1000) < 1) { warnx("no frame within a second"); return -1; }
	return 0;
}

static double now(void) {
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec + t.tv_nsec / 1e9;
}

static void complain(const char *what) { printf("  BAD: %s\n", what); bad++; }

/* Connector `one` shows its first mode, `two` (empty) the same on the second pipe. */
static void beside(drmModeRes *r, drmModeConnector *one, drmModeConnector *two) {
	drmModeModeInfo *mode = &one->modes[0];
	double hz = mode->clock * 1000.0 / mode->htotal / mode->vtotal;
	uint32_t p = r->crtcs[0], q = r->crtcs[1];
	struct buf a, b;
	drawn(&a, mode->hdisplay, mode->vdisplay, 0); drawn(&b, mode->hdisplay, mode->vdisplay, 0x202020);
	if (drmModeSetCrtc(fd, p, a.fb, 0, 0, &one->connector_id, 1, mode)) err(1, "the first pipe");
	flip(p, a.fb); flip(p, a.fb);
	char *alone = strndup(checksum(), strcspn(checksum(), "\n"));
	long dry = underruns();
	double longest = 0;
	for (int n = 0; n < 40; n++) {
		if (drmModeSetCrtc(fd, q, b.fb, 0, 0, &two->connector_id, 1, mode)) err(1, "the second pipe");
		if (!n && !strstr(text("dev.drmn.0.display"), "pipe B")) complain("no second pipe");
		for (int k = 0; k < 4; k++) {
			double t = now();
			flip(p, a.fb);
			t = now() - t;
			if (t > longest) longest = t;
			flip(q, k & 1 ? a.fb : b.fb);
		}
		if (strncmp(checksum(), alone, strlen(alone))) { complain("the first pipe's picture changed"); break; }
		drmModeSetCrtc(fd, q, 0, 0, 0, 0, 0, 0);
		flip(p, a.fb);
	}
	dry = underruns() - dry;
	if (dry) complain("underruns");
	if (longest > 2.1 / hz) complain("the first pipe waited");
	printf("a second pipe on and off 40 times: longest flip %.1f ms, %ld underruns\n", longest * 1e3, dry);
	drmModeSetCrtc(fd, p, 0, 0, 0, 0, 0, 0);
	drop(&a); drop(&b);
}

int main(int argc, char **argv) {
	setvbuf(stdout, 0, _IOLBF, 0);
	fd = open(argc > 1 ? argv[1] : "/dev/dri/card0", O_RDWR);
	if (fd < 0) err(1, "open");
	int hold = argc > 2 ? atoi(argv[2]) : 0;
	drmModeRes *r = drmModeGetResources(fd);
	if (!r || !r->count_crtcs) err(1, "resources");
	uint32_t crtc = r->crtcs[0];
	drmModeConnector *lit = 0, *empty = 0;
	for (int i = 0; i < r->count_connectors; i++) {
		drmModeConnector *c = drmModeGetConnector(fd, r->connectors[i]);
		printf("connector %u (type %u): %s, %ux%u mm, %d modes\n", c->connector_id, c->connector_type,
		    c->connection == DRM_MODE_CONNECTED ? "connected" : "not connected", c->mmWidth, c->mmHeight, c->count_modes);
		for (int m = 0; c->connection == DRM_MODE_CONNECTED && m < c->count_modes; m++) {
			drmModeModeInfo *mode = &c->modes[m];
			int w = mode->hdisplay, h = mode->vdisplay;
			double hz = mode->clock * 1000.0 / mode->htotal / mode->vtotal;
			struct buf a, b;
			drawn(&a, w, h, 0); drawn(&b, w, h, 0x202020);
			long dry = underruns();
			double t0 = now();
			if (drmModeSetCrtc(fd, crtc, a.fb, 0, 0, &c->connector_id, 1, mode)) {
				printf("%dx%d at %.2f Hz:", w, h, hz); fflush(stdout); warn("not set"); bad++;
				drop(&a); drop(&b); continue;
			}
			double t1 = now();
			char want[64];
			snprintf(want, sizeof want, ": %dx%d (total %dx%d)", w, h, mode->htotal, mode->vtotal);
			if (reports() && !strstr(text("dev.drmn.0.display"), want)) complain("the driver shows something else");
			flip(crtc, a.fb); flip(crtc, a.fb);
			char *first = checksum();
			double t2 = now(); int n = 0;
			for (; n < 60 && !flip(crtc, n & 1 ? a.fb : b.fb); n++) ;
			double rate = n / (now() - t2);
			flip(crtc, b.fb); flip(crtc, b.fb);
			if (reports() && !strcmp(first, checksum())) complain("two pictures, one checksum");
			if (rate < hz * 0.99 || rate > hz * 1.01) complain("the wrong rate");
			drmModeSetCrtc(fd, crtc, 0, 0, 0, 0, 0, 0);
			if (reports() && strstr(text("dev.drmn.0.display"), "pipe ")) complain("off, and a pipe is on");
			if (drmModeSetCrtc(fd, crtc, a.fb, 0, 0, &c->connector_id, 1, mode)) complain("does not wake");
			flip(crtc, a.fb); flip(crtc, a.fb);
			if (strcmp(first, checksum())) complain("another checksum after a sleep");
			if (hold) sleep(hold);
			dry = underruns() - dry;
			if (dry) complain("underruns");
			printf("%dx%d at %.2f Hz, %u kHz: set in %.0f ms, %.2f flips a second, %ld underruns\n",
			    w, h, hz, mode->clock, (t1 - t0) * 1e3, rate, dry);
			drop(&a); drop(&b);
		}
		if (c->connection == DRM_MODE_CONNECTED) lit = c;
		else if (c->connector_type == DRM_MODE_CONNECTOR_HDMIA) empty = c;
	}
	if (lit && empty && r->count_crtcs > 1) beside(r, lit, empty);
	printf(bad ? "%d bad\n" : "all good\n", bad);
	return bad != 0;
}
