// SPDX-License-Identifier: BSD-2-Clause
//! Firmware images for drivers (`drm::read_firmware`), found as FreeBSD
//! finds them ([`drm::firmware`]): for each name LinuxKPI's
//! `request_firmware` tries, the firmware module of that name on the module
//! path (`<name>.ko`, as `firmware_get` loads it, the image read out of it),
//! then the plain file `/boot/firmware/<name>`. The modules come from the
//! vendors' firmware packages (`gpu-firmware-amd-kmod-*`), which the
//! installer adds for the machine's devices as `bsdinstall` does with
//! `fwget(8)`. Last, `/lib/firmware/<name>`, where images were placed by
//! hand before the packages were installed. Read in thread context (a
//! driver's own kernel thread, after the root is mounted).

use alloc::string::String;
use alloc::vec::Vec;

use abi::errno::Errno;
use sched::Sleepable;

/// The most a firmware file may be: 128 MiB (the largest GPU image is
/// about 64 MiB).
const MAX_BYTES: u64 = 128 << 20;

/// Where images placed by hand were read from, before firmware packages.
const HAND_PLACED: &str = "/lib/firmware/";

/// The image `name` (`amdgpu/dcn_3_1_5_dmcub.bin`).
pub(crate) fn read(s: &Sleepable, name: &str) -> Result<Vec<u8>, Errno> {
    if name.is_empty() || name.starts_with('/') || name.split('/').any(|c| c == "..") {
        return Err(Errno::EINVAL);
    }
    let module_path = crate::mib::module_path();
    for candidate in drm::firmware::candidates(name) {
        for dir in module_path.split(|&b| b == b';').filter(|d| !d.is_empty()) {
            let Ok(dir) = core::str::from_utf8(dir) else {
                continue;
            };
            let path = alloc::format!("{}/{candidate}.ko", dir.trim_end_matches('/'));
            match file(s, &path) {
                Ok(module) => {
                    if let Some(image) = image(&module, &candidate) {
                        return Ok(image);
                    }
                }
                Err(Errno::ENOENT | Errno::ENOTDIR) => {}
                Err(e) => return Err(e),
            }
        }
        let mut path = String::from(drm::firmware::FILE_DIRECTORY);
        path.push_str(&candidate);
        match file(s, &path) {
            Ok(data) => return Ok(data),
            Err(Errno::ENOENT | Errno::ENOTDIR) => {}
            Err(e) => return Err(e),
        }
    }
    let mut path = String::from(HAND_PLACED);
    path.push_str(name);
    file(s, &path)
}

/// The image a firmware module named `name` carries: its
/// `_binary_<name>_start` to `_end`, or its only image.
fn image(module: &[u8], name: &str) -> Option<Vec<u8>> {
    let elf = elf::Elf::parse(module).ok()?;
    let stem = drm::firmware::symbol_stem(name);
    let found = match elf.binary_image(Some(stem.as_bytes())) {
        Ok(Some(image)) => Some(image),
        Ok(None) => elf.binary_image(None).ok().flatten(),
        Err(_) => None,
    }?;
    let mut out = Vec::new();
    out.try_reserve_exact(found.len()).ok()?;
    out.extend_from_slice(found);
    Some(out)
}

/// The whole file at `path`.
fn file(s: &Sleepable, path: &str) -> Result<Vec<u8>, Errno> {
    let root = crate::fs::root();
    let file = crate::fs::namespace().lookup(
        s,
        &vfs::namei::Lookup {
            start: &root,
            root: &root,
            follow: true,
            beneath: false,
            create: false,
            cred: crate::fs::cred(s),
        },
        path.as_bytes(),
    )?;
    let size = file.size(s)?;
    if size > MAX_BYTES {
        return Err(Errno::EFBIG);
    }
    let size = usize::try_from(size).map_err(|_| Errno::EFBIG)?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(size).map_err(|_| Errno::ENOMEM)?;
    buf.resize(size, 0u8);
    let mut done = 0;
    while done < size {
        let mut r = vfs::ReadBuf::new(&mut buf[done..]);
        let n = file.read_at(s, done as u64, &mut r)?;
        if n == 0 {
            break;
        }
        done += n;
    }
    buf.truncate(done);
    Ok(buf)
}
