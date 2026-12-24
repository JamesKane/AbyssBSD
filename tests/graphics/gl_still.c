/* SPDX-License-Identifier: BSD-2-Clause */
/*
 * gl_still: one frame drawn on the GPU with no display, read back, checked and saved. Surfaceless
 * GLES 2 on a node, a 512x512 renderbuffer cleared to dark blue, and a triangle with a red, a
 * green and a blue corner. PASS says which renderer drew it: software drawing is a FAIL unless
 * "any" is given.
 *
 * cc -O2 -o gl_still gl_still.c -I/usr/local/include -L/usr/local/lib -lgbm -lEGL -lGLESv2
 * usage: gl_still [node [picture.ppm [any]]]   (default /dev/dri/renderD128, no picture)
 */
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>
#include <GLES2/gl2ext.h>
#include <fcntl.h>
#include <gbm.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SIDE 512

static unsigned char pixels[SIDE * SIDE * 4];

static void
fail(const char *what, unsigned code)
{
	printf("gl_still: FAIL: %s (%#x)\n", what, code);
	exit(1);
}

static GLuint
shader(GLuint program, GLenum type, const char *source)
{
	GLuint s = glCreateShader(type);
	GLint ok = 0;

	glShaderSource(s, 1, &source, NULL);
	glCompileShader(s);
	glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
	if (!ok)
		fail("a shader", glGetError());
	glAttachShader(program, s);
	return (s);
}

/* Whether the pixel at x, y (from the bottom left) is within 4 of a colour. */
static int
is(int x, int y, int r, int g, int b)
{
	const unsigned char *p = pixels + (y * SIDE + x) * 4;
	int ok = abs(p[0] - r) <= 4 && abs(p[1] - g) <= 4 && abs(p[2] - b) <= 4;

	printf("%s: %d,%d is %d %d %d, want %d %d %d\n", ok ? "ok" : "WRONG", x, y, p[0], p[1], p[2],
	    r, g, b);
	return (ok);
}

int
main(int argc, char **argv)
{
	const char *node = argc > 1 ? argv[1] : "/dev/dri/renderD128";
	int any = argc > 3 && strcmp(argv[3], "any") == 0;
	int fd = open(node, O_RDWR | O_CLOEXEC);

	setvbuf(stdout, NULL, _IOLBF, 0);
	if (fd < 0)
		return (perror(node), 1);
	struct gbm_device *gbm = gbm_create_device(fd);
	PFNEGLGETPLATFORMDISPLAYEXTPROC get =
	    (void *)eglGetProcAddress("eglGetPlatformDisplayEXT");
	if (gbm == NULL || get == NULL)
		fail("no device", 0);
	EGLDisplay display = get(EGL_PLATFORM_GBM_MESA, gbm, NULL);
	if (!eglInitialize(display, NULL, NULL))
		fail("eglInitialize", eglGetError());
	eglBindAPI(EGL_OPENGL_ES_API);
	const EGLint wanted[] = { EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE };
	EGLContext context = eglCreateContext(display, EGL_NO_CONFIG_KHR, EGL_NO_CONTEXT, wanted);
	if (!eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context))
		fail("no context", eglGetError());
	const char *renderer = (const char *)glGetString(GL_RENDERER);
	printf("renderer: %s\nversion: %s\n", renderer, (const char *)glGetString(GL_VERSION));
	if (!any && (strstr(renderer, "llvmpipe") != NULL || strstr(renderer, "softpipe") != NULL))
		fail("drawn by the processor", 0);

	GLuint frame, colour, program = glCreateProgram();
	glGenRenderbuffers(1, &colour);
	glBindRenderbuffer(GL_RENDERBUFFER, colour);
	glRenderbufferStorage(GL_RENDERBUFFER, GL_RGBA8_OES, SIDE, SIDE);
	glGenFramebuffers(1, &frame);
	glBindFramebuffer(GL_FRAMEBUFFER, frame);
	glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, colour);
	if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE)
		fail("the framebuffer", glGetError());
	shader(program, GL_VERTEX_SHADER,
	    "attribute vec2 at; attribute vec3 tint; varying vec3 c;"
	    "void main() { gl_Position = vec4(at, 0.0, 1.0); c = tint; }");
	shader(program, GL_FRAGMENT_SHADER,
	    "precision mediump float; varying vec3 c; void main() { gl_FragColor = vec4(c, 1.0); }");
	glBindAttribLocation(program, 0, "at");
	glBindAttribLocation(program, 1, "tint");
	glLinkProgram(program);
	glUseProgram(program);
	static const GLfloat corners[] = {
		-0.75f, -0.75f, 1, 0, 0,
		0.75f, -0.75f, 0, 1, 0,
		0.0f, 0.75f, 0, 0, 1,
	};
	glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 20, corners);
	glVertexAttribPointer(1, 3, GL_FLOAT, GL_FALSE, 20, corners + 2);
	glEnableVertexAttribArray(0);
	glEnableVertexAttribArray(1);
	glViewport(0, 0, SIDE, SIDE);
	glClearColor(0, 0, 0.25f, 1);
	glClear(GL_COLOR_BUFFER_BIT);
	glDrawArrays(GL_TRIANGLES, 0, 3);
	glReadPixels(0, 0, SIDE, SIDE, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
	if (glGetError() != GL_NO_ERROR)
		fail("drawing", 0);

	/* The clear at two corners; the triangle's middle, and near each of its corners. */
	int ok = is(4, 4, 0, 0, 64);
	ok &= is(507, 507, 0, 0, 64);
	ok &= is(256, 192, 85, 85, 85);
	ok &= is(83, 74, 239, 9, 7);
	ok &= is(429, 74, 9, 239, 7);
	ok &= is(256, 429, 6, 6, 243);
	if (argc > 2) {
		FILE *f = fopen(argv[2], "wb");
		if (f == NULL)
			return (perror(argv[2]), 1);
		fprintf(f, "P6\n%d %d\n255\n", SIDE, SIDE);
		for (int y = SIDE - 1; y >= 0; y--)
			for (int x = 0; x < SIDE; x++)
				fwrite(pixels + (y * SIDE + x) * 4, 1, 3, f);
		fclose(f);
	}
	printf("gl_still: %s\n", ok ? "PASS" : "FAIL");
	return (!ok);
}
