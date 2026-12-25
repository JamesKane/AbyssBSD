# ports

A poudriere overlay: each directory replaces the port of the same origin in the ports tree it is
built against.

- `graphics/libdrm`: FreeBSD's `libdrm` with the platform-device work (`patch-xf86drm.c`, branch
  `freebsd-missing-node` of https://github.com/JamesKane/libdrm) until it is upstream. Mesa needs it
  to find the render node of a GPU that is not on PCI, beside a separate display driver. Release 2's
  Orange Pi 6 Plus GPU (`panthor`) depends on it (docs/overview/roadmap.md, M-G.5).

Left in the archived AbyssBSD repository (https://github.com/JamesKane/AbyssBSD at 7fd8e016698e), not
carried because they serve the LinuxKPI and Qualcomm paths this kernel does not load, or the old desktop:
`graphics/drm-*-kmod`, `graphics/gpu-firmware-*-kmod`, `graphics/mesa-dri` and `mesa-libs` (freedreno
changes), `misc/linux-fastrpc`, `misc/qairt`, `multimedia/ffmpeg`, `multimedia/qcom-iris-firmware`,
`x11/abyss-desktop` (packages the old desktop's `desktop/`).

    poudriere ports -c -p abyss -m null -M $PWD/ports
    poudriere bulk -j <jail> -p default -O abyss graphics/libdrm
