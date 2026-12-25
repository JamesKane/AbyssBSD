/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * glrate: what a GPU does in a second, by OpenGL 4.1 core, drawn off screen
 * at 2560 by 1440, so that one system's driver can be compared with
 * another's on the same machine (docs/graphics/southern-islands.md §15).
 *
 *   glrate [-n NODE] [-t SECONDS] [-s SECONDS] [-w SECONDS] [TEST ...]
 *
 * NODE is the render node (not on macOS, where it is the main display's GPU);
 * -t is how long each of a test's three runs lasts; -s adds a heavy load of
 * that length at the end, its rate told every five seconds. -w is for running
 * beside a program that hangs the GPU: a frame may take that long instead of
 * ten seconds, and if a reset of the GPU ends this program's work it says so
 * and exits with 3 (not on macOS).
 *
 * FreeBSD, AbyssBSD: cc -O2 -I/usr/local/include -L/usr/local/lib glrate.c -o glrate -lEGL -lGL -lgbm -lm
 * macOS: cc -O2 glrate.c -o glrate -framework OpenGL -framework CoreGraphics
 */
#include <fcntl.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#ifdef __APPLE__
#define GL_SILENCE_DEPRECATION
#include <CoreGraphics/CoreGraphics.h>
#include <OpenGL/OpenGL.h>
#include <OpenGL/gl3.h>
#else
#define GL_GLEXT_PROTOTYPES
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GL/glcorearb.h>
#include <gbm.h>
#endif

enum { WIDTH = 2560, HEIGHT = 1440 };
#define PIXELS ((double)WIDTH * HEIGHT)

/* How long a frame may take, and whether to ask after resets. */
static double patience = 10;
static int watchful;

static void
die(const char *why)
{
	fprintf(stderr, "glrate: %s\n", why);
	exit(1);
}

static double
now(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return (t.tv_sec + t.tv_nsec / 1e9);
}

#ifdef __APPLE__
static void
context(const char *node)
{
	CGLPixelFormatAttribute want[] = {
		kCGLPFAAccelerated, kCGLPFANoRecovery,
		kCGLPFAOpenGLProfile, (CGLPixelFormatAttribute)kCGLOGLPVersion_GL4_Core,
		kCGLPFADisplayMask,
		(CGLPixelFormatAttribute)CGDisplayIDToOpenGLDisplayMask(CGMainDisplayID()),
		(CGLPixelFormatAttribute)0
	};
	CGLPixelFormatObj format;
	CGLContextObj made;
	GLint count;

	(void)node;
	if (CGLChoosePixelFormat(want, &format, &count) != kCGLNoError || format == NULL)
		die("no pixel format");
	if (CGLCreateContext(format, NULL, &made) != kCGLNoError)
		die("no context");
	CGLSetCurrentContext(made);
}
#else
static void
context(const char *node)
{
	static const EGLint config_want[] = {
		EGL_RENDERABLE_TYPE, EGL_OPENGL_BIT, EGL_SURFACE_TYPE, 0, EGL_NONE
	};
	static const EGLint want[] = {
		EGL_CONTEXT_MAJOR_VERSION, 4, EGL_CONTEXT_MINOR_VERSION, 1,
		EGL_CONTEXT_OPENGL_PROFILE_MASK, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
		EGL_NONE
	};
	static const EGLint want_told[] = {
		EGL_CONTEXT_MAJOR_VERSION, 4, EGL_CONTEXT_MINOR_VERSION, 1,
		EGL_CONTEXT_OPENGL_PROFILE_MASK, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
		EGL_CONTEXT_OPENGL_RESET_NOTIFICATION_STRATEGY, EGL_LOSE_CONTEXT_ON_RESET,
		EGL_NONE
	};
	EGLConfig config;
	EGLContext made;
	EGLDisplay display;
	EGLint count;
	struct gbm_device *gbm = NULL;
	int fd;

	if ((fd = open(node, O_RDWR | O_CLOEXEC)) < 0 || (gbm = gbm_create_device(fd)) == NULL)
		die("the render node does not open");
	display = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, gbm, NULL);
	if (!eglInitialize(display, NULL, NULL) || !eglBindAPI(EGL_OPENGL_API))
		die("no EGL");
	if (!eglChooseConfig(display, config_want, &config, 1, &count) || count < 1)
		die("no EGL configuration");
	made = eglCreateContext(display, config, EGL_NO_CONTEXT, watchful ? want_told : want);
	if (made == EGL_NO_CONTEXT || !eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, made))
		die("no context");
}
#endif

/* Whether the GPU was reset under this program, which has then lost its work. */
static void
look_for_reset(double began)
{
#ifndef __APPLE__
	static PFNGLGETGRAPHICSRESETSTATUSPROC status;

	if (!watchful)
		return;
	if (status == NULL && (status = (PFNGLGETGRAPHICSRESETSTATUSPROC)
	    eglGetProcAddress("glGetGraphicsResetStatusARB")) == NULL)
		die("no way to ask after resets");
	GLenum is = status();
	if (is != GL_NO_ERROR) {
		printf("the GPU was reset, %.1f s into the run: %#x (0x8253: by this program, "
		    "0x8254: by another)\n", now() - began, is);
		exit(3);
	}
#else
	(void)began;
#endif
}

static GLuint
shader(GLenum kind, const char *body)
{
	const char *text[] = { "#version 410 core\n", body };
	GLuint s = glCreateShader(kind);
	GLint ok;
	char log[2000];

	glShaderSource(s, 2, text, NULL);
	glCompileShader(s);
	glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
	if (!ok) {
		glGetShaderInfoLog(s, sizeof(log), NULL, log);
		die(log);
	}
	return (s);
}

static GLuint
program(const char *vertex, const char *fragment)
{
	GLuint p = glCreateProgram();
	GLint ok;

	glAttachShader(p, shader(GL_VERTEX_SHADER, vertex));
	glAttachShader(p, shader(GL_FRAGMENT_SHADER, fragment));
	glLinkProgram(p);
	glGetProgramiv(p, GL_LINK_STATUS, &ok);
	if (!ok)
		die("a program does not link");
	return (p);
}

/* One triangle over the whole picture. */
static const char FULL[] =
    "void main() {\n"
    "	vec2 p = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);\n"
    "	gl_Position = vec4(p, 0.0, 1.0);\n"
    "}\n";
static const char FLAT[] =
    "uniform vec4 colour; out vec4 o;\n"
    "void main() { o = colour; }\n";
/* 256 rounds of four multiplications and four additions, which stay within one of nought.
 * Sixteen are written out, so that what a compiler makes of a loop matters little; no two
 * of the four are alike, so that it cannot do one for both. */
#define ROUND "x = x * x + c; "
#define FOUR ROUND ROUND ROUND ROUND
static const char ARITHMETIC[] =
    "uniform vec4 colour; out vec4 o;\n"
    "void main() {\n"
    "	vec4 x = fract(gl_FragCoord.xyxy * vec4(0.01, 0.011, 0.017, 0.019) + colour.x);\n"
    "	vec4 c = -0.5 * fract(gl_FragCoord.yxyx * vec4(0.013, 0.007, 0.023, 0.029));\n"
    "	for (int i = 0; i < 16; i++) { " FOUR FOUR FOUR FOUR "}\n"
    "	o = 0.5 + 0.25 * x;\n"
    "}\n";
/* Sixteen filtered samples that lie close to each other. */
static const char SAMPLES[] =
    "uniform sampler2D image; uniform vec4 colour; out vec4 o;\n"
    "void main() {\n"
    "	vec2 at = gl_FragCoord.xy / 2048.0 + colour.xy;\n"
    "	vec4 sum = vec4(0.0);\n"
    "	for (int i = 0; i < 16; i++) sum += textureLod(image, at + vec2(i & 3, i >> 2) / 2048.0, 0.0);\n"
    "	o = sum / 16.0;\n"
    "}\n";
/* Eight that lie anywhere in an image of 16 bytes a pixel. */
static const char SCATTERED[] =
    "uniform sampler2D image; uniform vec4 colour; out vec4 o;\n"
    "void main() {\n"
    "	uvec2 at = uvec2(gl_FragCoord.xy) + uvec2(colour.xy * 2048.0);\n"
    "	uint h = at.x * 1973u + at.y * 9277u;\n"
    "	uint side = uint(textureSize(image, 0).x);\n"
    "	vec4 sum = vec4(0.0);\n"
    "	for (int i = 0; i < 8; i++) {\n"
    "		h = h * 1664525u + 1013904223u;\n"
    "		sum += texelFetch(image, ivec2(uvec2(h >> 20, h >> 8) & (side - 1u)), 0);\n"
    "	}\n"
    "	o = sum / 8.0;\n"
    "}\n";
static const char MESH[] =
    "layout(location = 0) in vec2 p; uniform vec4 colour;\n"
    "void main() {\n"
    "	float z = 0.1 * sin(p.x * 20.0 + colour.x) * cos(p.y * 20.0);\n"
    "	gl_Position = vec4(p + z * 0.1, z, 1.0);\n"
    "}\n";
/* A small triangle at its own place. */
static const char SMALL[] =
    "uniform vec4 colour;\n"
    "void main() {\n"
    "	vec2 p = vec2(gl_VertexID == 1 ? 0.01 : 0.0, gl_VertexID == 2 ? 0.01 : 0.0);\n"
    "	gl_Position = vec4(p + colour.xy * 1.9 - 0.95, 0.0, 1.0);\n"
    "}\n";

struct surface {
	GLuint frame, colour;
};

static struct surface
surface(GLenum format)
{
	struct surface s;

	glGenTextures(1, &s.colour);
	glBindTexture(GL_TEXTURE_2D, s.colour);
	glTexImage2D(GL_TEXTURE_2D, 0, format, WIDTH, HEIGHT, 0, GL_RGBA, GL_FLOAT, NULL);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAX_LEVEL, 0);
	glGenFramebuffers(1, &s.frame);
	glBindFramebuffer(GL_FRAMEBUFFER, s.frame);
	glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, s.colour, 0);
	if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE)
		die("no surface to draw on");
	return (s);
}

static GLuint
image(int side, GLenum format, GLenum type, int bytes, GLint filter)
{
	size_t size = (size_t)side * side * bytes;
	unsigned char *data = malloc(size);
	unsigned h = 1;
	GLuint t;

	if (data == NULL)
		die("no memory");
	for (size_t i = 0; i < size; i++) {
		h = h * 1664525u + 1013904223u;
		/* As halves of floating point numbers, all are finite. */
		data[i] = (h >> 24) & 0x3f;
	}
	glGenTextures(1, &t);
	glBindTexture(GL_TEXTURE_2D, t);
	glTexImage2D(GL_TEXTURE_2D, 0, format, side, side, 0, GL_RGBA, type, data);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAX_LEVEL, 0);
	free(data);
	return (t);
}

static struct surface plain, deep, other;
static GLuint flat, arithmetic, samples, scattered, mesh, small;
static GLuint near_image, wide_image, far_image, empty_array, mesh_array;
enum { SIDE = 1000 };

static void
use(GLuint p, double x, double y)
{
	glUseProgram(p);
	glUniform4f(glGetUniformLocation(p, "colour"), (float)x, (float)y, 0.25f, 1.0f);
}

/* Each draws a frame and answers how many of its units that was. */
static double
fill(int n)
{
	glBindFramebuffer(GL_FRAMEBUFFER, plain.frame);
	use(flat, n % 7 / 7.0, 0.5);
	for (int i = 0; i < 50; i++)
		glDrawArrays(GL_TRIANGLES, 0, 3);
	return (50 * PIXELS / 1e9);
}

static double
blend(int n)
{
	glBindFramebuffer(GL_FRAMEBUFFER, deep.frame);
	glEnable(GL_BLEND);
	glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
	use(flat, n % 7 / 7.0, 0.5);
	for (int i = 0; i < 20; i++)
		glDrawArrays(GL_TRIANGLES, 0, 3);
	glDisable(GL_BLEND);
	return (20 * PIXELS / 1e9);
}

static double
compute(int n)
{
	glBindFramebuffer(GL_FRAMEBUFFER, plain.frame);
	use(arithmetic, n % 7 / 1e3, 0.0);
	for (int i = 0; i < 6; i++)
		glDrawArrays(GL_TRIANGLES, 0, 3);
	return (6 * PIXELS * 256 * 8 / 1e9);
}

static double
sample(int n)
{
	glBindFramebuffer(GL_FRAMEBUFFER, plain.frame);
	glBindTexture(GL_TEXTURE_2D, near_image);
	use(samples, n % 7 / 7.0, 0.0);
	for (int i = 0; i < 10; i++)
		glDrawArrays(GL_TRIANGLES, 0, 3);
	return (10 * PIXELS * 16 / 1e9);
}

static double
scatter_in(GLuint wide, int n)
{
	glBindFramebuffer(GL_FRAMEBUFFER, plain.frame);
	glBindTexture(GL_TEXTURE_2D, wide);
	use(scattered, n % 7 / 7.0, 0.0);
	for (int i = 0; i < 2; i++)
		glDrawArrays(GL_TRIANGLES, 0, 3);
	return (2 * PIXELS * 8 / 1e9);
}

static double
scatter_64(int n)
{
	return (scatter_in(wide_image, n));
}

static double
scatter_256(int n)
{
	return (scatter_in(far_image, n));
}

static double
copy(int n)
{
	(void)n;
	for (int i = 0; i < 20; i++) {
		glBindFramebuffer(GL_READ_FRAMEBUFFER, i & 1 ? other.frame : deep.frame);
		glBindFramebuffer(GL_DRAW_FRAMEBUFFER, i & 1 ? deep.frame : other.frame);
		glBlitFramebuffer(0, 0, WIDTH, HEIGHT, 0, 0, WIDTH, HEIGHT, GL_COLOR_BUFFER_BIT, GL_NEAREST);
	}
	return (20 * PIXELS * 8 / 1e9);
}

static double
geometry(int n)
{
	glBindFramebuffer(GL_FRAMEBUFFER, plain.frame);
	glBindVertexArray(mesh_array);
	use(mesh, n % 7 / 7.0, 0.0);
	for (int i = 0; i < 5; i++)
		glDrawElements(GL_TRIANGLES, SIDE * SIDE * 6, GL_UNSIGNED_INT, NULL);
	glBindVertexArray(empty_array);
	return (5 * SIDE * SIDE * 2.0 / 1e6);
}

static double
draws(int n)
{
	enum { DRAWS = 20000 };
	GLint at = glGetUniformLocation(small, "colour");

	glBindFramebuffer(GL_FRAMEBUFFER, plain.frame);
	glUseProgram(small);
	for (int i = 0; i < DRAWS; i++) {
		glUniform4f(at, i % 200 / 200.0f, i / 200 / 100.0f, n % 7 / 7.0f, 1.0f);
		glDrawArrays(GL_TRIANGLES, 0, 3);
	}
	return (DRAWS / 1e6);
}

static double
heavy(int n)
{
	(void)compute(n);
	(void)scatter_256(n);
	(void)blend(n);
	return (1);
}

static const struct test {
	const char *name, *unit;
	double (*frame)(int);
} TESTS[] = {
	{ "fill", "Gpixel/s", fill },
	{ "blend", "Gpixel/s of 8 bytes", blend },
	{ "arithmetic", "GFLOP/s", compute },
	{ "samples", "Gsample/s", sample },
	{ "scatter64", "Gfetch/s of 16 bytes in 64 MiB", scatter_64 },
	{ "scatter256", "Gfetch/s of 16 bytes in 256 MiB", scatter_256 },
	{ "copy", "GB/s read, and as much written", copy },
	{ "geometry", "Mtriangle/s", geometry },
	{ "draws", "Mdraw/s", draws },
	{ "heavy", "frame/s", heavy },
};
enum { COUNT = sizeof(TESTS) / sizeof(TESTS[0]), QUEUED = 3 };

/* Draws frames for so long, never more than a few ahead: the units a second. */
static double
run(const struct test *t, double seconds)
{
	GLsync queued[QUEUED] = { NULL };
	double began, units = 0, took;
	int n = 0;

	glFinish();
	began = now();
	do {
		GLsync *slot = &queued[n % QUEUED];
		if (*slot != NULL) {
			GLenum end = glClientWaitSync(*slot, GL_SYNC_FLUSH_COMMANDS_BIT,
			    (GLuint64)(patience * 1e9));
			look_for_reset(began);
			if (end == GL_TIMEOUT_EXPIRED)
				die("a frame took too long");
			glDeleteSync(*slot);
		}
		units += t->frame(n++);
		*slot = glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
		glFlush();
	} while (now() - began < seconds);
	glFinish();
	look_for_reset(began);
	took = now() - began;
	for (int i = 0; i < QUEUED; i++)
		if (queued[i] != NULL)
			glDeleteSync(queued[i]);
	return (units / took);
}

static int
by_value(const void *a, const void *b)
{
	double x = *(const double *)a, y = *(const double *)b;

	return ((x > y) - (x < y));
}

static void
prepare(void)
{
	float (*points)[2] = malloc((SIDE + 1) * (SIDE + 1) * sizeof(*points));
	unsigned *corners = malloc(SIDE * SIDE * 6 * sizeof(*corners)), *c = corners;
	GLuint buffers[2];

	if (points == NULL || corners == NULL)
		die("no memory");
	plain = surface(GL_RGBA8);
	deep = surface(GL_RGBA16F);
	other = surface(GL_RGBA16F);
	near_image = image(2048, GL_RGBA8, GL_UNSIGNED_BYTE, 4, GL_LINEAR);
	wide_image = image(2048, GL_RGBA32F, GL_FLOAT, 16, GL_NEAREST);
	far_image = image(4096, GL_RGBA32F, GL_FLOAT, 16, GL_NEAREST);
	flat = program(FULL, FLAT);
	arithmetic = program(FULL, ARITHMETIC);
	samples = program(FULL, SAMPLES);
	scattered = program(FULL, SCATTERED);
	mesh = program(MESH, FLAT);
	small = program(SMALL, FLAT);

	for (int y = 0; y <= SIDE; y++)
		for (int x = 0; x <= SIDE; x++) {
			points[y * (SIDE + 1) + x][0] = x * 1.8f / SIDE - 0.9f;
			points[y * (SIDE + 1) + x][1] = y * 1.8f / SIDE - 0.9f;
		}
	for (unsigned y = 0; y < SIDE; y++)
		for (unsigned x = 0; x < SIDE; x++) {
			unsigned a = y * (SIDE + 1) + x, b = a + SIDE + 1;
			*c++ = a; *c++ = a + 1; *c++ = b;
			*c++ = b; *c++ = a + 1; *c++ = b + 1;
		}
	glGenVertexArrays(1, &empty_array);
	glGenVertexArrays(1, &mesh_array);
	glBindVertexArray(mesh_array);
	glGenBuffers(2, buffers);
	glBindBuffer(GL_ARRAY_BUFFER, buffers[0]);
	glBufferData(GL_ARRAY_BUFFER, (SIDE + 1) * (SIDE + 1) * sizeof(*points), points, GL_STATIC_DRAW);
	glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, buffers[1]);
	glBufferData(GL_ELEMENT_ARRAY_BUFFER, SIDE * SIDE * 6 * sizeof(*corners), corners, GL_STATIC_DRAW);
	glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 0, NULL);
	glEnableVertexAttribArray(0);
	glBindVertexArray(empty_array);
	free(points);
	free(corners);
	glViewport(0, 0, WIDTH, HEIGHT);
	/* Nothing left undefined that a test reads. */
	const struct surface all[] = { plain, deep, other };
	for (int i = 0; i < 3; i++) {
		glBindFramebuffer(GL_FRAMEBUFFER, all[i].frame);
		glClear(GL_COLOR_BUFFER_BIT);
	}
	/* Something for the copies, when nothing has drawn before them. */
	glBindFramebuffer(GL_FRAMEBUFFER, deep.frame);
	glClearColor(0.3f, 0.5f, 0.7f, 1);
	glClear(GL_COLOR_BUFFER_BIT);
	glClearColor(0, 0, 0, 0);
}

/* A test counts only if it drew something. */
static int
drew(const struct test *t)
{
	float p[4] = { 0, 0, 0, 0 }, sum = 0;
	int is_deep = t->frame == blend || t->frame == copy || t->frame == heavy;

	glBindFramebuffer(GL_FRAMEBUFFER, is_deep ? deep.frame : plain.frame);
	for (int i = 0; i < 64; i++) {
		glReadPixels(WIDTH / 2 + i, HEIGHT / 2 + i, 1, 1, GL_RGBA, GL_FLOAT, p);
		sum += p[0] + p[1] + p[2];
	}
	return (sum != 0);
}

int
main(int argc, char **argv)
{
	const char *node = "/dev/dri/renderD128";
	double seconds = 3, sustained = 0;
	int ch, bad = 0;

	while ((ch = getopt(argc, argv, "n:t:s:w:")) != -1)
		switch (ch) {
		case 'n': node = optarg; break;
		case 't': seconds = atof(optarg); break;
		case 's': sustained = atof(optarg); break;
		case 'w': patience = atof(optarg); watchful = 1; break;
		default: die("usage: glrate [-n NODE] [-t SECONDS] [-s SECONDS] [-w SECONDS] [TEST ...]");
		}
	context(node);
	printf("%s, OpenGL %s\n", (const char *)glGetString(GL_RENDERER), (const char *)glGetString(GL_VERSION));
	prepare();
	for (int i = 0; i < COUNT; i++) {
		const struct test *t = &TESTS[i];
		double rate[3];
		int wanted = optind == argc;

		for (int a = optind; a < argc; a++)
			wanted |= strcmp(argv[a], t->name) == 0;
		if (!wanted)
			continue;
		glBindFramebuffer(GL_FRAMEBUFFER, plain.frame);
		glClear(GL_COLOR_BUFFER_BIT);
		/* Not counted: the driver makes its programs, the clocks rise. */
		(void)run(t, 0.5);
		for (int r = 0; r < 3; r++)
			rate[r] = run(t, seconds);
		qsort(rate, 3, sizeof(rate[0]), by_value);
		printf("%-10s %10.3f  (%.3f to %.3f) %s%s\n", t->name, rate[1], rate[0], rate[2], t->unit,
		    drew(t) ? "" : "  DREW NOTHING");
		fflush(stdout);
	}
	for (double left = sustained; left > 0; left -= 5) {
		printf("sustained %10.3f frame/s\n", run(&TESTS[COUNT - 1], left < 5 ? left : 5));
		fflush(stdout);
	}
	for (GLenum e; (e = glGetError()) != GL_NO_ERROR; bad = 1)
		printf("OpenGL error %#x\n", e);
	return (bad);
}
