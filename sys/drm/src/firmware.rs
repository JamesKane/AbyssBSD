// SPDX-License-Identifier: BSD-2-Clause
//! Where a graphics driver's firmware image is found, as FreeBSD finds it:
//! `request_firmware` (LinuxKPI's `_linuxkpi_request_firmware`) tries the
//! name it is given, then that name without its directories, then the name
//! with `/`, then also `.`, then also `-` made `_`; each try is
//! `firmware_get` (`subr_firmware.c`), which loads the module of that name
//! (`<name>.ko` on the module path) or reads the file `/boot/firmware/<name>`.
//! A firmware package (`gpu-firmware-amd-kmod-*`) installs such modules,
//! made by `sys/tools/fw_stub.awk`.

use alloc::string::String;
use alloc::vec::Vec;

/// The names tried for the image `name` (`amdgpu/dcn_3_1_5_dmcub.bin`), in
/// LinuxKPI's order, each once.
#[must_use]
pub fn candidates(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |n: String| {
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    };
    add(String::from(name));
    if let Some((_, base)) = name.rsplit_once('/') {
        add(String::from(base));
    }
    if name.contains(['/', '.', '-']) {
        let slashes = name.replace('/', "_");
        let dots = slashes.replace('.', "_");
        let dashes = dots.replace('-', "_");
        add(slashes);
        add(dots);
        add(dashes);
    }
    out
}

/// The name `fw_stub.awk` gives an image's `_binary_<name>_start` and `_end`
/// symbols: the image's file name with `-`, `.`, `/` and `@` made `_`.
#[must_use]
pub fn symbol_stem(name: &str) -> String {
    name.chars()
        .map(|c| {
            if matches!(c, '-' | '.' | '/' | '@') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// The directory `firmware_get` reads plain image files from.
pub const FILE_DIRECTORY: &str = "/boot/firmware/";
