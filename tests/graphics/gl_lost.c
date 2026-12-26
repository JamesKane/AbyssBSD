/* SPDX-License-Identifier: BSD-2-Clause */
/* What a program finds after a reset of the chip that ends every context: how much of a buffer in video memory
 * there is left, and whether new contexts draw. Mesa copies the code of new shaders to video memory with a context
 * of its own, and does not see that it ended: the first new shaders are then not there, and the engine hangs. Those
 * an old context still has are not copied again. AMD_DEBUG=nodmashaders does without the copy.
 *
 * cc -O2 $(pkg-config --cflags libdrm_amdgpu) -I/usr/local/include -L/usr/local/lib -o gl_lost gl_lost.c \
 *     -lEGL -lOpenGL -lgbm -ldrm_amdgpu
 * usage: gl_lost node command   (the command resets the chip; with `true` all must be right) */
#include <err.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

#define GL_GLEXT_PROTOTYPES
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GL/glcorearb.h>
#include <amdgpu.h>
#include <amdgpu_drm.h>
#include <gbm.h>

#define WORDS (16u << 20)
#define SIDE 256

static EGLDisplay display;
static struct gbm_device *gbm;

static double
now(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return (t.tv_sec + t.tv_nsec / 1e9);
}

static EGLContext
context(void)
{
	static const EGLint config_want[] = {
		EGL_RENDERABLE_TYPE, EGL_OPENGL_BIT, EGL_SURFACE_TYPE, 0, EGL_NONE
	};
	static const EGLint want[] = {
		EGL_CONTEXT_MAJOR_VERSION, 4, EGL_CONTEXT_MINOR_VERSION, 3,
		EGL_CONTEXT_OPENGL_PROFILE_MASK, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
		EGL_CONTEXT_OPENGL_RESET_NOTIFICATION_STRATEGY, EGL_LOSE_CONTEXT_ON_RESET,
		EGL_NONE
	};
	EGLConfig config;
	EGLint count;

	if (!eglInitialize(display, NULL, NULL) || !eglBindAPI(EGL_OPENGL_API) ||
	    !eglChooseConfig(display, config_want, &config, 1, &count) || count < 1)
		errx(1, "no EGL");
	EGLContext c = eglCreateContext(display, config, EGL_NO_CONTEXT, want);
	if (c == EGL_NO_CONTEXT || !eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, c))
		errx(1, "no context: %#x", eglGetError());
	return (c);
}

static GLuint
shader(GLenum kind, const char *text)
{
	GLuint s = glCreateShader(kind);
	GLint ok;

	glShaderSource(s, 1, &text, NULL);
	glCompileShader(s);
	glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
	if (!ok)
		errx(1, "a shader does not build");
	return (s);
}

/* Covers a red picture with green, by shaders that differ with `kind`. Whether all of it is green. */
static int
draws(const char *what, int kind)
{
	static uint32_t pixels[SIDE * SIDE];
	char vertex[256], fragment[256];
	GLuint program = glCreateProgram(), array, texture, frame;
	unsigned right = 0;
	double began = now();

	/* Constants that change the code and not the picture. */
	snprintf(vertex, sizeof vertex, "#version 430 core\nvoid main() { gl_Position = vec4("
	    "gl_VertexID == 1 ? %d.0 : -1.0, gl_VertexID == 2 ? %d.0 : -1.0, 0.0, 1.0); }\n",
	    3 + kind, 3 + kind);
	snprintf(fragment, sizeof fragment, "#version 430 core\nout vec4 c;\n"
	    "void main() { c = vec4(0.0, gl_FragCoord.x > -%d.0 ? 1.0 : 0.5, 0.0, 1.0); }\n", 1 + kind);
	glAttachShader(program, shader(GL_VERTEX_SHADER, vertex));
	glAttachShader(program, shader(GL_FRAGMENT_SHADER, fragment));
	glLinkProgram(program);
	glGenVertexArrays(1, &array);
	glBindVertexArray(array);
	glGenTextures(1, &texture);
	glBindTexture(GL_TEXTURE_2D, texture);
	glTexStorage2D(GL_TEXTURE_2D, 1, GL_RGBA8, SIDE, SIDE);
	glGenFramebuffers(1, &frame);
	glBindFramebuffer(GL_FRAMEBUFFER, frame);
	glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture, 0);
	glViewport(0, 0, SIDE, SIDE);
	glClearColor(1, 0, 0, 1);
	glClear(GL_COLOR_BUFFER_BIT);
	glUseProgram(program);
	glDrawArrays(GL_TRIANGLES, 0, 3);
	glReadPixels(0, 0, SIDE, SIDE, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
	for (unsigned i = 0; i < SIDE * SIDE; i++)
		right += pixels[i] == 0xff00ff00;
	GLenum reset = glGetGraphicsResetStatus();
	int ok = right == SIDE * SIDE && reset == GL_NO_ERROR;
	printf("%s: %u of %u pixels, the first %#010x, reset status %#x, %.2f s: %s\n", what, right,
	    SIDE * SIDE, pixels[0], reset, now() - began, ok ? "right" : "WRONG");
	return (ok);
}

int
main(int argc, char **argv)
{
	amdgpu_device_handle device;
	amdgpu_bo_handle buffer;
	uint32_t major, minor, *words;
	int fd, bad = 0;

	setvbuf(stdout, NULL, _IOLBF, 0);
	if (argc != 3)
		errx(1, "usage: gl_lost node command");
	if ((fd = open(argv[1], O_RDWR | O_CLOEXEC)) < 0 || (gbm = gbm_create_device(fd)) == NULL)
		err(1, "%s", argv[1]);
	if (amdgpu_device_initialize(fd, &major, &minor, &device) != 0)
		errx(1, "not an AMD GPU");
	struct amdgpu_bo_alloc_request r = { .alloc_size = WORDS * 4ull, .phys_alignment = 4096,
	    .preferred_heap = AMDGPU_GEM_DOMAIN_VRAM,
	    .flags = AMDGPU_GEM_CREATE_CPU_ACCESS_REQUIRED };
	if (amdgpu_bo_alloc(device, &r, &buffer) != 0 ||
	    amdgpu_bo_cpu_map(buffer, (void **)&words) != 0)
		errx(1, "no video memory");
	for (uint32_t i = 0; i < WORDS; i++)
		((volatile uint32_t *)words)[i] = i * 2654435761u;

	display = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, gbm, NULL);
	EGLContext old = context();
	printf("%s\n", (const char *)glGetString(GL_RENDERER));
	bad |= !draws("before", 0);

	printf("%s: %d\n", argv[2], system(argv[2]));
	unsigned kept = 0, seen = 0;
	/* Every 61st word: reads across the bus are slow. */
	for (uint32_t i = 0; i < WORDS; i += 61, seen++)
		kept += ((volatile uint32_t *)words)[i] == i * 2654435761u;
	printf("video memory: %u of %u words looked at are as they were\n", kept, seen);
	printf("the old context is told %#x\n", glGetGraphicsResetStatus());

	/* The first new shaders after the reset. */
	EGLContext other = context();
	bad |= !draws("a new context, shaders of its own", 1);
	EGLContext same = context();
	bad |= !draws("a new context, the old one's shaders", 0);
	eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
	eglDestroyContext(display, same);
	eglDestroyContext(display, other);
	eglDestroyContext(display, old);
	EGLContext last = context();
	bad |= !draws("the same shaders, the old contexts ended before", 0);
	/* With AMD_DEBUG=cache_stats Mesa says here how often it had a shader already. */
	eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
	eglDestroyContext(display, last);
	eglTerminate(display);
	gbm_device_destroy(gbm);
	printf("%s\n", bad ? "FAILED" : "OK");
	return (bad);
}
