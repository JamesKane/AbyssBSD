// SPDX-License-Identifier: BSD-2-Clause
//! LISTXATTR's answer: every attribute's name, each ended by a NUL.
//!
//! Behavior reference: `fuse_xattrlist_convert` of sys/fs/fuse/fuse_vnops.c, release/15.2.0.

use alloc::vec::Vec;

use abi::errno::Errno;

/// The names in `list` that begin with `prefix`, without it. An empty name ends the list.
///
/// # Errors
/// `EIO` if the last name has no end; `ENAMETOOLONG` for one of 255 bytes or more.
pub fn names(list: &[u8], prefix: &[u8]) -> Result<Vec<Vec<u8>>, Errno> {
    let mut out = Vec::new();
    let mut rest = list;
    while !rest.is_empty() && rest[0] != 0 {
        let len = rest.iter().position(|&b| b == 0).ok_or(Errno::EIO)?;
        if let Some(name) = rest[..len].strip_prefix(prefix) {
            if name.len() >= 255 {
                return Err(Errno::ENAMETOOLONG);
            }
            out.push(name.to_vec());
        }
        rest = &rest[len + 1..];
    }
    Ok(out)
}
