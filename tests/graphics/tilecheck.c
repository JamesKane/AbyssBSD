// SPDX-License-Identifier: BSD-2-Clause
/*
 * Checks that the display shows every layout of a buffer alike: the GPU draws
 * one picture into each, and the checksums of the frames are compared.
 *
 *	cc -o tilecheck tilecheck.c -I/usr/local/include \
 *	    -I/usr/local/include/libdrm -L/usr/local/lib -lEGL -lGLESv2 \
 *	    -lgbm -ldrm
 *	./tilecheck /dev/dri/card1 [dev.drmn.0.checksum]
 */
#include <sys/types.h>
#include <sys/sysctl.h>
#include <err.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>
#include <GLES2/gl2ext.h>
#include <gbm.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#include <drm_fourcc.h>

static const struct { uint64_t modifier; const char *name; } layouts[] = {
	{ DRM_FORMAT_MOD_LINEAR, "linear" },
	{ I915_FORMAT_MOD_X_TILED, "X tiles" },
	{ I915_FORMAT_MOD_Y_TILED, "Y tiles" },
	{ I915_FORMAT_MOD_Y_TILED_CCS, "Y tiles, compressed" },
};

static GLuint
shader(GLenum type, const char *text)
{
	GLuint s = glCreateShader(type);
	GLint ok;

	glShaderSource(s, 1, &text, NULL);
	glCompileShader(s);
	glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
	if (!ok)
		errx(1, "shader");
	return (s);
}

int
main(int argc, char **argv)
{
	const char *name = argc > 2 ? argv[2] : "dev.drmn.0.checksum";
	int fd = open(argc > 1 ? argv[1] : "/dev/dri/card0", O_RDWR), bad = 0;
	drmModeRes *res;
	drmModeConnector *c = NULL;
	drmModeEncoder *e;
	uint32_t crtc = 0;
	char first[256] = "";

	if (fd < 0 || (res = drmModeGetResources(fd)) == NULL)
		err(1, "card");
	for (int i = 0; i < res->count_connectors; i++) {
		c = drmModeGetConnector(fd, res->connectors[i]);
		if (c->connection == DRM_MODE_CONNECTED && c->count_modes > 0)
			break;
		c = NULL;
	}
	if (c == NULL)
		errx(1, "no monitor");
	e = drmModeGetEncoder(fd, c->encoder_id ? c->encoder_id :
	    c->encoders[0]);
	crtc = e->crtc_id;
	for (int i = 0; crtc == 0 && i < res->count_crtcs; i++)
		if (e->possible_crtcs & 1u << i)
			crtc = res->crtcs[i];

	struct gbm_device *gbm = gbm_create_device(fd);
	EGLDisplay d = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, gbm, NULL);
	const EGLint two[] = { EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE };
	EGLContext x;

	if (!eglInitialize(d, NULL, NULL) ||
	    !eglBindAPI(EGL_OPENGL_ES_API) ||
	    (x = eglCreateContext(d, EGL_NO_CONFIG_KHR, NULL, two)) == NULL ||
	    !eglMakeCurrent(d, NULL, NULL, x))
		errx(1, "EGL");
	PFNEGLCREATEIMAGEKHRPROC create =
	    (void *)eglGetProcAddress("eglCreateImageKHR");
	PFNGLEGLIMAGETARGETTEXTURE2DOESPROC target =
	    (void *)eglGetProcAddress("glEGLImageTargetTexture2DOES");
	GLuint p = glCreateProgram();
	glAttachShader(p, shader(GL_VERTEX_SHADER,
	    "attribute vec2 a; void main() { gl_Position = vec4(a, 0, 1); }"));
	/* A part that compresses well, and one that does not. */
	glAttachShader(p, shader(GL_FRAGMENT_SHADER,
	    "precision highp float; void main() {"
	    "vec2 q = floor(gl_FragCoord.xy);"
	    "if (mod(floor(q.x / 200.0) + floor(q.y / 150.0), 2.0) < 1.0)"
	    " gl_FragColor = vec4(0.2, 0.6, 0.4, 1);"
	    "else gl_FragColor = vec4(mod(q.x, 256.0) / 255.0,"
	    " mod(q.y, 256.0) / 255.0, mod(q.x + q.y * 3.0, 256.0) / 255.0, 1);"
	    "}"));
	glBindAttribLocation(p, 0, "a");
	glLinkProgram(p);
	glUseProgram(p);
	static const float corners[] = { -1, -1, 3, -1, -1, 3 };
	glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 0, corners);
	glEnableVertexAttribArray(0);

	for (size_t n = 0; n < sizeof(layouts) / sizeof(layouts[0]); n++) {
		uint32_t w = c->modes[0].hdisplay, h = c->modes[0].vdisplay;
		uint32_t handles[4] = { 0 }, pitches[4] = { 0 };
		uint32_t offsets[4] = { 0 }, fb;
		uint64_t mods[4] = { 0 };
		struct gbm_bo *bo = gbm_bo_create_with_modifiers(gbm, w, h,
		    GBM_FORMAT_XRGB8888, &layouts[n].modifier, 1);

		if (bo == NULL) {
			warn("%s: no buffer", layouts[n].name);
			bad++;
			continue;
		}
		int planes = gbm_bo_get_plane_count(bo);
		EGLint a[40], *q = a;
		*q++ = EGL_WIDTH; *q++ = (EGLint)w;
		*q++ = EGL_HEIGHT; *q++ = (EGLint)h;
		*q++ = EGL_LINUX_DRM_FOURCC_EXT; *q++ = GBM_FORMAT_XRGB8888;
		for (int i = 0; i < planes; i++) {
			handles[i] = gbm_bo_get_handle_for_plane(bo, i).u32;
			pitches[i] = gbm_bo_get_stride_for_plane(bo, i);
			offsets[i] = gbm_bo_get_offset(bo, i);
			mods[i] = gbm_bo_get_modifier(bo);
			*q++ = EGL_DMA_BUF_PLANE0_FD_EXT + 3 * i;
			*q++ = gbm_bo_get_fd(bo);
			*q++ = EGL_DMA_BUF_PLANE0_OFFSET_EXT + 3 * i;
			*q++ = (EGLint)offsets[i];
			*q++ = EGL_DMA_BUF_PLANE0_PITCH_EXT + 3 * i;
			*q++ = (EGLint)pitches[i];
			*q++ = EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT + 2 * i;
			*q++ = (EGLint)mods[i];
			*q++ = EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT + 2 * i;
			*q++ = (EGLint)(mods[i] >> 32);
		}
		*q = EGL_NONE;
		EGLImageKHR image = create(d, NULL, EGL_LINUX_DMA_BUF_EXT,
		    NULL, a);
		GLuint t, f;
		glGenTextures(1, &t);
		glBindTexture(GL_TEXTURE_2D, t);
		target(GL_TEXTURE_2D, image);
		glGenFramebuffers(1, &f);
		glBindFramebuffer(GL_FRAMEBUFFER, f);
		glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0,
		    GL_TEXTURE_2D, t, 0);
		glViewport(0, 0, (GLsizei)w, (GLsizei)h);
		glClearColor(1, 0, 0, 1);
		glClear(GL_COLOR_BUFFER_BIT);
		glDrawArrays(GL_TRIANGLES, 0, 3);
		glFinish();
		if (drmModeAddFB2WithModifiers(fd, w, h, GBM_FORMAT_XRGB8888,
		    handles, pitches, offsets, mods, &fb,
		    DRM_MODE_FB_MODIFIERS) != 0 ||
		    drmModeSetCrtc(fd, crtc, fb, 0, 0, &c->connector_id, 1,
		    &c->modes[0]) != 0) {
			warn("%s: not shown", layouts[n].name);
			bad++;
			continue;
		}
		usleep(200000);
		char sum[256] = "";
		size_t len = sizeof(sum) - 1;
		if (sysctlbyname(name, sum, &len, NULL, 0) != 0)
			err(1, "%s", name);
		/* The pipe and its count of frames come first. */
		char *s = strchr(sum + 2, ' ');
		s = s != NULL ? s : sum;
		s[strcspn(s, "\n")] = 0;
		if (n == 0)
			strlcpy(first, s, sizeof(first));
		int same = strcmp(first, s) == 0;
		bad += !same;
		printf("%-20s %d planes, pitch %u %s %s\n", layouts[n].name,
		    planes, pitches[0], s, same ? "" : "DIFFERS");
	}
	printf(bad ? "%d bad\n" : "all alike\n", bad);
	return (bad != 0);
}
