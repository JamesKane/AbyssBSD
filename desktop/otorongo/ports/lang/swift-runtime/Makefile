# SPDX-License-Identifier: BSD-2-Clause

PORTNAME=	swift-runtime
DISTVERSION=	6.4.0
CATEGORIES=	lang
MASTER_SITES=	# none: the libraries come from the toolchain, which this port builds against
DISTFILES=	# none

MAINTAINER?=	otorongo@invalid.example
COMMENT=	Swift runtime libraries and Foundation (shared, without the compiler)
WWW=		https://www.swift.org/

LICENSE=	APACHE20
# Apache-2.0 with the Runtime Library Exception; Foundation's ICU data is under the Unicode licence.
LICENSE_FILE=	${.CURDIR}/files/LICENSE

ONLY_FOR_ARCHS=	amd64 aarch64
NO_BUILD=	yes
USE_LDCONFIG=	${PREFIX}/lib/swift-runtime
_LIBS=		swiftCore swift_Concurrency swift_StringProcessing swift_RegexParser swiftSynchronization swiftObservation \
		swiftGlibc swiftSwiftOnoneSupport swiftRegexBuilder swiftDistributed swift_Builtin_float swift_Volatile \
		swiftDispatch BlocksRuntime dispatch Foundation FoundationEssentials FoundationInternationalization _FoundationICU

do-install:
	${MKDIR} ${STAGEDIR}${PREFIX}/lib/swift-runtime
.for l in ${_LIBS}
	${INSTALL_LIB} ${SWIFT_LIBS}/lib${l}.so ${STAGEDIR}${PREFIX}/lib/swift-runtime/
	@${ECHO_CMD} lib/swift-runtime/lib${l}.so >>${TMPPLIST}
.endfor

.include <bsd.port.pre.mk>

# The toolchain is a build-time dependency only: its libraries are copied, the compiler is not. amd64: lang/swift6.
# aarch64: the swift-aarch64 package (tools/swift-cross), which keeps its libraries in sdk/usr/lib/swift/freebsd.
.if ${ARCH} == amd64
SWIFT_LIBS=	${LOCALBASE}/swift6/usr/local/lib/swift/freebsd
BUILD_DEPENDS=	${SWIFT_LIBS}/libswiftCore.so:lang/swift6
.else
SWIFT_LIBS=	${LOCALBASE}/swift6-aarch64/sdk/usr/lib/swift/freebsd
BUILD_DEPENDS=	${SWIFT_LIBS}/libswiftCore.so:lang/swift-aarch64
.endif

.include <bsd.port.post.mk>
