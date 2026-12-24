/* SPDX-License-Identifier: BSD-2-Clause */
/* Checks a display that sums up its frames (dev.drmn.0.checksum), with nobody looking:
 *  - flips take a frame each, and complete with an event;
 *  - the same picture in another buffer has the same checksum, so what the processor
 *    drew reached the display whole, and nothing older was shown;
 *  - a cursor drawn by the display gives the checksum of the same cursor drawn into the
 *    picture, at the edges too;
 *  - many cursor images within a frame do no harm.
 * cc -o kmscheck kmscheck.c -I/usr/local/include -I/usr/local/include/libdrm -L/usr/local/lib -ldrm
 * Usage: kmscheck /dev/dri/card1 [cursor images, 5000] */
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
#include <drm_fourcc.h>

static int fd, w, h, bad;
static uint32_t crtc;

struct buf { uint32_t fb, handle, pitch; uint64_t size; uint32_t *p; };

static struct buf make(int bw, int bh, uint32_t format) {
	struct buf b = {0};
	if (drmModeCreateDumbBuffer(fd, bw, bh, 32, 0, &b.handle, &b.pitch, &b.size)) err(1, "dumb");
	uint64_t off;
	if (drmModeMapDumbBuffer(fd, b.handle, &off)) err(1, "map");
	b.p = mmap(0, b.size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, off);
	if (b.p == MAP_FAILED) err(1, "mmap");
	uint32_t hs[4] = { b.handle }, ps[4] = { b.pitch }, os[4] = {0};
	if (drmModeAddFB2(fd, bw, bh, format, hs, ps, os, &b.fb, 0)) err(1, "addfb");
	return b;
}

static void drop(struct buf *b) {
	drmModeRmFB(fd, b->fb);
	munmap(b->p, b->size);
	drmModeDestroyDumbBuffer(fd, b->handle);
}

static uint32_t noise(uint32_t x) {
	x ^= x << 13; x ^= x >> 17; return x ^ x << 5;
}

/* Every pixel depends on the seed: a line of the cache not written back shows. */
static void draw(struct buf *b, uint32_t seed) {
	uint32_t v = seed * 2654435761u | 1;
	for (int y = 0; y < h; y++)
		for (int x = 0; x < w; x++)
			b->p[y * (b->pitch / 4) + x] = (v = noise(v)) & 0xffffff;
}

static uint32_t cursor_pixel(int x, int y) {
	return (x + y) & 8 ? 0xff20c040 : 0;
}

static unsigned flips; static double last, longest, first;
static void flipped(int f, unsigned seq, unsigned s, unsigned us, void *data) {
	(void)f; (void)seq;
	double t = s + us / 1e6;
	if (flips++ == 0) first = t;
	else if (t - last > longest) longest = t - last;
	last = t;
	*(int *)data = 1;
}

static void flip(uint32_t fb) {
	int done = 0;
	drmEventContext ev = { .version = 2, .page_flip_handler = flipped };
	if (drmModePageFlip(fd, crtc, fb, DRM_MODE_PAGE_FLIP_EVENT, &done)) err(1, "flip");
	while (!done) {
		struct pollfd p = { .fd = fd, .events = POLLIN };
		if (poll(&p, 1, 1000) != 1) errx(1, "no flip event within a second");
		drmHandleEvent(fd, &ev);
	}
}

static char *sum(void) {
	static char b[8][256]; static int n;
	char *s = b[n++ & 7];
	/* What is shown now was programmed up to a frame ago: three frames on. */
	usleep(50000);
	size_t len = 255;
	if (sysctlbyname("dev.drmn.0.checksum", s, &len, 0, 0)) err(1, "checksum");
	s[len] = 0;
	char *c = strchr(s + 2, ' ');
	if (!c) errx(1, "no checksum: %s", s);
	return c;
}

static void expect(const char *what, const char *a, const char *b, int same) {
	if ((strcmp(a, b) == 0) != same) {
		printf("BAD %s: %s against %s", what, a, b);
		bad++;
	}
}

int main(int argc, char **argv) {
	setvbuf(stdout, 0, _IOLBF, 0);
	fd = open(argc > 1 ? argv[1] : "/dev/dri/card0", O_RDWR);
	if (fd < 0) err(1, "open");
	drmModeRes *r = drmModeGetResources(fd);
	if (!r) err(1, "resources");
	drmModeConnector *c = drmModeGetConnector(fd, r->connectors[0]);
	if (!c || !c->count_modes) errx(1, "no mode");
	drmModeModeInfo m = c->modes[0];
	crtc = r->crtcs[0]; w = m.hdisplay; h = m.vdisplay;
	printf("%dx%d at %.3f Hz\n", w, h, m.clock * 1e3 / m.htotal / m.vtotal);

	struct buf a = make(w, h, DRM_FORMAT_XRGB8888), b = make(w, h, DRM_FORMAT_XRGB8888);
	draw(&a, 1); draw(&b, 2);
	if (drmModeSetCrtc(fd, crtc, a.fb, 0, 0, &c->connector_id, 1, &m)) err(1, "set mode");
	char want[4][256];
	strcpy(want[1], sum());
	for (int i = 0; i < 600; i++) flip(i & 1 ? a.fb : b.fb);
	double hz = (flips - 1) / (last - first), mode = m.clock * 1e3 / m.htotal / m.vtotal;
	printf("%u flips at %.3f Hz, longest %.2f ms\n", flips, hz, longest * 1e3);
	if (hz < mode * 0.99 || hz > mode * 1.01) { printf("BAD rate\n"); bad++; }

	for (int i = 0; i < 4; i++) { draw(&b, i); flip(a.fb); flip(b.fb); strcpy(want[i], sum()); }
	expect("two pictures", want[0], want[1], 0);
	for (int i = 0; i < 100; i++) {
		struct buf n = make(w, h, DRM_FORMAT_XRGB8888);
		draw(&n, i & 3);
		flip(n.fb);
		expect("a fresh buffer", sum(), want[i & 3], 1);
		flip(a.fb);
		drop(&n);
	}
	printf("100 fresh buffers compared\n");

	/* The dirty-framebuffer call: drawn into while it is shown. */
	flip(b.fb); draw(&b, 0); drmModeDirtyFB(fd, b.fb, 0, 0);
	expect("drawn while shown", sum(), want[0], 1);

	static const int at[][2] = { {100, 100}, {-20, 50}, {300, -33}, {-63, -63}, {0, 0} };
	struct buf cur[2] = { make(64, 64, DRM_FORMAT_ARGB8888), make(64, 64, DRM_FORMAT_ARGB8888) };
	for (int i = 0; i < 64 * 64; i++) {
		cur[0].p[i] = cursor_pixel(i % 64, i / 64);
		cur[1].p[i] = 0xff000000 | i;
	}
	for (int i = 0; i < 6; i++) {
		int cx = i < 5 ? at[i][0] : w - 10, cy = i < 5 ? at[i][1] : h - 10;
		draw(&b, 3);
		for (int y = 0; y < 64; y++)
			for (int x = 0; x < 64; x++) {
				int px = cx + x, py = cy + y;
				if (cursor_pixel(x, y) && px >= 0 && py >= 0 && px < w && py < h)
					b.p[py * (b.pitch / 4) + px] = cursor_pixel(x, y) & 0xffffff;
			}
		flip(a.fb); flip(b.fb);
		char *drawn = sum();
		draw(&a, 3); flip(a.fb);
		if (drmModeSetCursor(fd, crtc, cur[0].handle, 64, 64) || drmModeMoveCursor(fd, crtc, cx, cy))
			err(1, "cursor");
		char *shown = sum();
		if (strcmp(drawn, shown)) printf("BAD cursor at %d,%d: %s against %s", cx, cy, shown, drawn), bad++;
		drmModeSetCursor(fd, crtc, 0, 0, 0);
	}
	expect("without the cursor", sum(), want[3], 1);
	printf("cursor compared at 6 places\n");
	int storm = argc > 2 ? atoi(argv[2]) : 5000;
	for (int i = 0; i < storm; i++) {
		drmModeSetCursor(fd, crtc, cur[i & 1].handle, 64, 64);
		drmModeMoveCursor(fd, crtc, i % w, i % h);
	}
	drmModeSetCursor(fd, crtc, 0, 0, 0);
	expect("after many cursors", sum(), want[3], 1);
	printf(bad ? "%d BAD\n" : "all good\n", bad);
	return bad != 0;
}
