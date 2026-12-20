# SPDX-License-Identifier: BSD-2-Clause

PORTNAME=	otorongo
CATEGORIES=	x11
PKGNAMESUFFIX?=

COMMENT=	Mac OS X 10.2 style desktop in Swift for FreeBSD and Wayland

.include "${.CURDIR}/Makefile.common"

# The Swift runtime (libswiftCore, Foundation, ...) is linked dynamically. It comes from the swift-runtime package (the 85 MB
# subset of the toolchain's libraries, in /usr/local/lib/swift-runtime and registered with ldconfig, so the loader finds it
# whatever RUNPATH the toolchain wrote; tools/swift-cross/make-runtime-pkg.sh makes it for amd64 and aarch64). The toolchain,
# lang/swift6, is a build-time dependency only (spike G, Q4).
# libdrm, libinput and libseat are wlroots' (they come with it); libepoll-shim comes with libwayland but its headers are
# needed to build.
LIB_DEPENDS=	libcairo.so:graphics/cairo \
		libfontconfig.so:x11-fonts/fontconfig \
		libfreetype.so:print/freetype2 \
		libharfbuzz.so:print/harfbuzz \
		libjpeg.so:graphics/jpeg-turbo \
		libpixman-1.so:x11/pixman \
		libwayland-client.so:graphics/wayland \
		libwlroots-0.20.so:x11-toolkits/wlroots020 \
		libxcb.so:x11/libxcb \
		libxkbcommon.so:x11/libxkbcommon
BUILD_DEPENDS+=	${LOCALBASE}/lib/libepoll-shim.so:devel/libepoll-shim
RUN_DEPENDS=	swift-runtime>=6.4:lang/swift-runtime \
		${LOCALBASE}/lib/dri/swrast_dri.so:graphics/mesa-dri \
		${LOCALBASE}/share/hwdata/pnp.ids:misc/hwdata \
		Xwayland:x11-servers/xwayland \
		seatd:sysutils/seatd \
		otorongo-foreign>=${PORTVERSION}:x11/otorongo-foreign
RUN_DEPENDS+=	${LOCALBASE}/share/fonts/dejavu/DejaVuSans.ttf:x11-fonts/dejavu \
		${LOCALBASE}/share/fonts/noto/NotoSans-Regular.ttf:x11-fonts/noto-basic

# swift build, once per package that makes programs: each package is its own SwiftPM root and compiles the kits below it.
# These make every program tools/stage-install.sh puts in place (its `put` lines name them): whole packages, so that a
# product added to one (`defaults` came to devtools after the first cut) needs no change here.
OTO_BUILD_STEPS=	otorongo-shell otorongo-services otorongo-windowserver otorongo-devtools otorongo-apps

# The kits' shared libraries (lib/otorongo) are found through the loader's hints.
USE_LDCONFIG=	${PREFIX}/lib/otorongo
USE_RC_SUBR=	otorongo_session otorongo_settings_helper otorongo_authd
SUB_FILES=	pkg-message

# What tools/stage-install.sh stages, except the SDK (devel/otorongo-devel): otorongo-bundle and what only it reads.
_OTO_STAGE=	${WRKDIR}/oto-stage

do-build:
	@${_OTO_BUILD_TARGET}

do-install:
	cd ${WRKSRC} && ${SETENV} ${OTO_ENV} ${SH} tools/stage-install.sh -c release -p ${PREFIX} ${_OTO_STAGE}
	${RM} ${_OTO_STAGE}/pkg-plist
	cd ${_OTO_STAGE}${PREFIX} && ${FIND} . -name otorongo-bundle | ${XARGS} ${RM}
	@${MKDIR} ${STAGEDIR}${PREFIX}
	cd ${_OTO_STAGE}${PREFIX} && ${TAR} -cf - . | ${TAR} -xf - -C ${STAGEDIR}${PREFIX}
	${FIND} ${STAGEDIR}${PREFIX}/bin ${STAGEDIR}${PREFIX}/lib/otorongo ${STAGEDIR}${PREFIX}/libexec/otorongo ${STAGEDIR}${PREFIX}/Applications \
		-type f -perm -u+x -exec sh -c '${STRIP_CMD} "$$1" 2>/dev/null || :' sh {} \;
	@${MKDIR} ${STAGEDIR}${PREFIX}/etc/pam.d
	${INSTALL_DATA} ${FILESDIR}/otorongo.pam ${STAGEDIR}${PREFIX}/etc/pam.d/otorongo.sample

# The plist is made from the staged tree: the theme and font bundles run to hundreds of files.
post-install:
	cd ${STAGEDIR}${PREFIX} && ${FIND} bin lib/otorongo libexec/otorongo share/otorongo Applications \( -type f -o -type l \) | \
		${SORT} >>${TMPPLIST}
	cd ${STAGEDIR}${PREFIX} && ${FIND} lib/otorongo libexec/otorongo share/otorongo Applications -type d | ${SORT} -r | \
		${SED} -e 's|^|@dir |' >>${TMPPLIST}
	@${ECHO_CMD} "@sample etc/pam.d/otorongo.sample" >>${TMPPLIST}

.include <bsd.port.mk>
