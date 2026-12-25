/* SPDX-License-Identifier: BSD-2-Clause */
/* Hangs a GPU on purpose with a shader that never ends (docs/graphics/overview.md 18.40), through OpenGL,
 * as a program's own mistake would. Says after how long the GPU was given up or reset.
 *
 * cc -O2 -I/usr/local/include -L/usr/local/lib -o gl_hang gl_hang.c -lEGL -lOpenGL -lgbm
 * usage: gl_hang node   (no default: see that it is the right GPU's) */
#include <err.h>
#include <fcntl.h>
#include <stdio.h>
#include <time.h>

#define GL_GLEXT_PROTOTYPES
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GL/glcorearb.h>
#include <gbm.h>

/* Every invocation goes on until a word changes that nothing writes. */
static const char *endless =
    "#version 430 core\n"
    "layout(local_size_x = 64) in;\n"
    "layout(std430, binding = 0) coherent volatile buffer B { uint stop; uint turns; };\n"
    "void main() { while (stop == 0u) atomicAdd(turns, 1u); }\n";

static double
now(void)
{
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return (t.tv_sec + t.tv_nsec / 1e9);
}

int
main(int argc, char **argv)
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
	static const GLuint zero[2];
	struct gbm_device *gbm;
	EGLConfig config;
	EGLint count;
	GLint ok;
	int fd;

	setvbuf(stdout, NULL, _IOLBF, 0);
	if (argc != 2)
		errx(1, "usage: gl_hang node");
	if ((fd = open(argv[1], O_RDWR | O_CLOEXEC)) < 0 || (gbm = gbm_create_device(fd)) == NULL)
		err(1, "%s", argv[1]);
	EGLDisplay display = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, gbm, NULL);
	if (!eglInitialize(display, NULL, NULL) || !eglBindAPI(EGL_OPENGL_API) ||
	    !eglChooseConfig(display, config_want, &config, 1, &count) || count < 1)
		errx(1, "no EGL");
	EGLContext context = eglCreateContext(display, config, EGL_NO_CONTEXT, want);
	if (context == EGL_NO_CONTEXT ||
	    !eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context))
		errx(1, "no context: %#x", eglGetError());
	printf("%s\n", (const char *)glGetString(GL_RENDERER));

	GLuint shader = glCreateShader(GL_COMPUTE_SHADER), program = glCreateProgram(), buffer;
	glShaderSource(shader, 1, &endless, NULL);
	glCompileShader(shader);
	glAttachShader(program, shader);
	glLinkProgram(program);
	glGetProgramiv(program, GL_LINK_STATUS, &ok);
	if (!ok)
		errx(1, "the shader does not build");
	glGenBuffers(1, &buffer);
	glBindBufferBase(GL_SHADER_STORAGE_BUFFER, 0, buffer);
	glBufferData(GL_SHADER_STORAGE_BUFFER, sizeof zero, zero, GL_DYNAMIC_COPY);
	glUseProgram(program);
	glDispatchCompute(64, 64, 1);
	GLsync fence = glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
	glFlush();
	printf("the shader that never ends is given; waiting\n");
	double began = now();
	GLenum end = glClientWaitSync(fence, 0, 30000000000ull);
	printf("the wait came back after %.1f s: %#x (0x911b: time ran out)\n", now() - began, end);
	return (0);
}
