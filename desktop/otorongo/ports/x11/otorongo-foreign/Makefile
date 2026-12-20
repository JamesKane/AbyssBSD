# SPDX-License-Identifier: BSD-2-Clause

PORTNAME=	otorongo
CATEGORIES=	x11
PKGNAMESUFFIX=	-foreign

COMMENT=	Firefox policy and GTK, icon and cursor themes that give foreign apps Otorongo's look

.include "${.CURDIR}/../otorongo/Makefile.common"

# otorongo-foreign (a tool in Packages/otorongo-devtools) draws the theme's images from the Aqua theme's parts, so building
# this port compiles CoreGraphics, text and Appearance, but not AppKit.
# (the tool is not installed, so these are build-time only)
BUILD_DEPENDS+=	${LOCALBASE}/lib/libcairo.so:graphics/cairo \
		${LOCALBASE}/lib/libfontconfig.so:x11-fonts/fontconfig \
		${LOCALBASE}/lib/libfreetype.so:print/freetype2 \
		${LOCALBASE}/lib/libharfbuzz.so:print/harfbuzz \
		${LOCALBASE}/lib/libjpeg.so:graphics/jpeg-turbo \
		${LOCALBASE}/lib/libpixman-1.so:x11/pixman

OPTIONS_DEFINE=		FIREFOX GIMP
OPTIONS_DEFAULT=	FIREFOX
FIREFOX_DESC=		Depend on Firefox, which the policy configures
GIMP_DESC=		Depend on GIMP (graphics/gimp-app)
FIREFOX_RUN_DEPENDS=	firefox:www/firefox
GIMP_RUN_DEPENDS=	gimp:graphics/gimp-app

# The icon theme (share/icons/Otorongo) needs its icon-theme.cache: graphics/gtk-update-icon-cache ships a pkg trigger that
# makes it for every package installing under share/icons, but only for packages installed after it, so the dependency
# fixes the order (D4: with GTK installed first the cache was there; without it, none).
RUN_DEPENDS+=	gtk-update-icon-cache:graphics/gtk-update-icon-cache

OTO_BUILD_STEPS=	otorongo-devtools:otorongo-foreign

# Firefox reads <install dir>/distribution/policies.json; www/firefox installs under ${PREFIX}/lib/firefox (MOZILLA is the
# port's name; ESR ports use their own directory, see docs/PORTS.md).
FIREFOX_DIR=	lib/firefox
DOCSDIR=	${PREFIX}/share/doc/${PORTNAME}${PKGNAMESUFFIX}

do-build:
	@${_OTO_BUILD_TARGET}
	cd ${WRKSRC} && ${SETENV} ${OTO_ENV} \
		OTO_FOREIGN=${WRKSRC}/Packages/otorongo-devtools/.build/release/otorongo-foreign \
		SCRATCH=${WRKDIR}/foreign ${SH} tools/foreign/build-gtk-theme.sh ${WRKDIR}/theme

do-install:
	@${MKDIR} ${STAGEDIR}${PREFIX}/share/themes ${STAGEDIR}${PREFIX}/share/icons ${STAGEDIR}${PREFIX}/share/otorongo/foreign \
		${STAGEDIR}${PREFIX}/${FIREFOX_DIR}/distribution ${STAGEDIR}${DOCSDIR}
	cd ${WRKDIR}/theme && ${COPYTREE_SHARE} "themes/Otorongo-Aqua icons/Otorongo" ${STAGEDIR}${PREFIX}/share
	${INSTALL_DATA} ${WRKSRC}/tools/foreign/settings.ini ${STAGEDIR}${PREFIX}/share/otorongo/foreign/settings.ini
	${INSTALL_DATA} ${FILESDIR}/policies.json ${STAGEDIR}${PREFIX}/${FIREFOX_DIR}/distribution/policies.json
	${INSTALL_DATA} ${FILESDIR}/QT.md ${STAGEDIR}${DOCSDIR}/QT.md
	${INSTALL_DATA} ${WRKSRC}/docs/FOREIGN-THEME.md ${STAGEDIR}${DOCSDIR}/FOREIGN-THEME.md

post-install:
	cd ${STAGEDIR}${PREFIX} && ${FIND} share/themes/Otorongo-Aqua share/icons/Otorongo share/otorongo/foreign \
		\( -type f -o -type l \) | ${SORT} >>${TMPPLIST}
	cd ${STAGEDIR}${PREFIX} && ${FIND} share/themes/Otorongo-Aqua share/icons/Otorongo share/otorongo/foreign -type d | \
		${SORT} -r | ${SED} -e 's|^|@dir |' >>${TMPPLIST}
	@${ECHO_CMD} "share/doc/${PORTNAME}${PKGNAMESUFFIX}/QT.md" >>${TMPPLIST}
	@${ECHO_CMD} "share/doc/${PORTNAME}${PKGNAMESUFFIX}/FOREIGN-THEME.md" >>${TMPPLIST}
	@${ECHO_CMD} "@dir share/doc/${PORTNAME}${PKGNAMESUFFIX}" >>${TMPPLIST}
	@${ECHO_CMD} "${FIREFOX_DIR}/distribution/policies.json" >>${TMPPLIST}
	@${ECHO_CMD} "@dir ${FIREFOX_DIR}/distribution" >>${TMPPLIST}
	@${ECHO_CMD} "@dir ${FIREFOX_DIR}" >>${TMPPLIST}
	@${ECHO_CMD} "@dir share/otorongo" >>${TMPPLIST}
	@${ECHO_CMD} "@dir share/themes" >>${TMPPLIST}
	@${ECHO_CMD} "@dir share/icons" >>${TMPPLIST}

.include <bsd.port.mk>
