# SPDX-License-Identifier: BSD-2-Clause

PORTNAME=	otorongo
CATEGORIES=	devel x11
PKGNAMESUFFIX=	-devel

COMMENT=	SDK for building applications for the Otorongo desktop

.include "${.CURDIR}/../../x11/otorongo/Makefile.common"

# The kits' modules and objects (libAppKit.a), the C modules they import, the macro plugin and otorongo-bundle. The runtime
# package is needed too: otorongo-bundle reads its resource bundle from beside itself in bin/, where x11/otorongo puts
# the link, and an application built here is meant to run there.
# Headers and libraries of what the kits' C modules import: the build needs them, and so does building against the SDK
# (nothing installed here links them, hence file dependencies and not LIB_DEPENDS).
_OTO_KITLIBS=	${LOCALBASE}/lib/libcairo.so:graphics/cairo \
		${LOCALBASE}/lib/libepoll-shim.so:devel/libepoll-shim \
		${LOCALBASE}/lib/libfontconfig.so:x11-fonts/fontconfig \
		${LOCALBASE}/lib/libfreetype.so:print/freetype2 \
		${LOCALBASE}/lib/libharfbuzz.so:print/harfbuzz \
		${LOCALBASE}/lib/libjpeg.so:graphics/jpeg-turbo \
		${LOCALBASE}/lib/libpixman-1.so:x11/pixman \
		${LOCALBASE}/lib/libwayland-client.so:graphics/wayland \
		${LOCALBASE}/lib/libxkbcommon.so:x11/libxkbcommon
BUILD_DEPENDS+=	${_OTO_KITLIBS}
# The compiler is the client's choice (lang/swift6, or swift-aarch64 on arm64): this package ships interfaces and
# otorongo-bundle, whose run-time needs are the runtime package; the toolchain is a build-time dependency only (Q4).
RUN_DEPENDS=	swift-runtime>=6.4:lang/swift-runtime \
		${_OTO_KITLIBS} \
		otorongo>=${PORTVERSION}:x11/otorongo

# tools/build-sdk.sh builds the kits once with library evolution, so that every module has a .swiftinterface (a client
# compiles them with its own Swift), and otorongo-bundle once.
_OTO_STAGE=	${WRKDIR}/oto-sdk

do-build:
	${MKDIR} ${WRKDIR}/home ${WRKDIR}/tmp
	cd ${WRKSRC} && ${SETENV} ${OTO_ENV} OTO_SWIFT_BUILD="${OTO_SWIFTBUILD}" ${SH} tools/build-sdk.sh -c release

do-install:
	cd ${WRKSRC} && ${SETENV} ${OTO_ENV} ${SH} tools/stage-sdk.sh -c release -p ${PREFIX} ${_OTO_STAGE}
	@${MKDIR} ${STAGEDIR}${PREFIX}
	cd ${_OTO_STAGE}${PREFIX} && ${TAR} -cf - . | ${TAR} -xf - -C ${STAGEDIR}${PREFIX}
	${STRIP_CMD} ${STAGEDIR}${PREFIX}/bin/otorongo-bundle ${STAGEDIR}${PREFIX}/lib/otorongo/sdk/plugins/AppKitMacros

post-install:
	cd ${STAGEDIR}${PREFIX} && ${FIND} bin lib/otorongo share/doc/otorongo-devel \( -type f -o -type l \) | \
		${SORT} >>${TMPPLIST}
	cd ${STAGEDIR}${PREFIX} && ${FIND} lib/otorongo share/doc/otorongo-devel -type d | ${SORT} -r | \
		${SED} -e 's|^|@dir |' >>${TMPPLIST}

.include <bsd.port.mk>
