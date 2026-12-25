// SPDX-License-Identifier: BSD-2-Clause
//! GELI-encrypted `freebsd-zfs` partitions (docs/system/installer.md §2.4): a partition whose last
//! sector is GELI metadata marked for boot (`geli init -b -g`) is unlocked with a passphrase
//! asked for on the console, three tries at most, and read through its AES-XTS. The passphrase
//! is tried first on the next such partition, as FreeBSD's loader does; the keys it gave are
//! handed to the kernel (`BootInfo::geli_keys`), which attaches the same providers with them
//! and asks for nothing.
//!
//! Behavior reference: FreeBSD's `stand/libsa/geli/geliboot.c` (`geli_passphrase`,
//! `geli_probe`) and `pwgets.c`.

use alloc::vec::Vec;
use core::fmt::Write;

use efi::{Console, SystemTable};
use zfs_boot::{Device, Error as ZfsError};

/// The longest passphrase (`GELI_PW_MAXLEN`).
const PASSPHRASE_MAX: usize = 256;
/// Prompts per provider (`geli_passphrase`).
const TRIES: usize = 3;
/// The most bytes read from the provider at once.
const MAX_TRANSFER: u64 = 1 << 20;

/// The passphrase that last opened a provider, and the keys for the kernel.
pub(crate) struct Keys {
    passphrase: Vec<u8>,
    /// One per provider opened, without repeats, at most `bootproto::MAX_GELI_KEYS`.
    pub(crate) handoff: Vec<[u8; bootproto::GELI_KEY_LEN]>,
}

impl Keys {
    pub(crate) fn new() -> Self {
        Self {
            passphrase: Vec::new(),
            handoff: Vec::new(),
        }
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        crypto_wipe(&mut self.passphrase);
        for k in &mut self.handoff {
            crypto_wipe(k);
        }
    }
}

fn crypto_wipe(v: &mut [u8]) {
    v.fill(0);
    core::hint::black_box(&*v);
}

/// A provider read through GELI: its sectors decrypted.
pub(crate) struct Eli<D> {
    under: D,
    provider: geli::Provider,
}

impl<D: Device> Device for Eli<D> {
    fn size(&self) -> u64 {
        self.provider.data_bytes()
    }

    fn read(&self, offset: u64, buf: &mut [u8]) -> Result<(), ZfsError> {
        let ss = self.provider.sector_size();
        let end = offset.checked_add(buf.len() as u64).ok_or(ZfsError::Io)?;
        if end > self.size() {
            return Err(ZfsError::Io);
        }
        let first = offset / ss * ss;
        let last = end.next_multiple_of(ss);
        let mut at = first;
        while at < last {
            let n = (last - at).min(MAX_TRANSFER / ss * ss);
            let mut tmp = alloc::vec![0u8; usize::try_from(n).map_err(|_| ZfsError::Io)?];
            self.under.read(at, &mut tmp)?;
            self.provider
                .decrypt(at, &mut tmp)
                .map_err(|_| ZfsError::Io)?;
            let lo = offset.max(at);
            let hi = end.min(at + n);
            if lo < hi {
                let from = usize::try_from(lo - at).map_err(|_| ZfsError::Io)?;
                let to = usize::try_from(lo - offset).map_err(|_| ZfsError::Io)?;
                let len = usize::try_from(hi - lo).map_err(|_| ZfsError::Io)?;
                buf[to..to + len].copy_from_slice(&tmp[from..from + len]);
            }
            crypto_wipe(&mut tmp);
            at += n;
        }
        Ok(())
    }
}

/// What a partition is to the loader.
pub(crate) enum Opened<D> {
    /// Not GELI: read it as it is.
    Plain(D),
    /// GELI, unlocked.
    Eli(alloc::boxed::Box<Eli<D>>),
    /// GELI that cannot be opened here (not for boot, unsupported, no passphrase opened it).
    Locked,
}

/// `under` (`name` in messages, `sector` bytes a sector), unlocked if it is GELI for boot.
pub(crate) fn open<D: Device>(
    st: &SystemTable,
    con: &mut Console<'_>,
    name: &str,
    under: D,
    sector: u32,
    keys: &mut Keys,
) -> Opened<D> {
    let size = under.size();
    let mut last = alloc::vec![0u8; sector as usize];
    if size < u64::from(sector) || under.read(size - u64::from(sector), &mut last).is_err() {
        return Opened::Plain(under);
    }
    let md = match geli::Metadata::parse(&last) {
        Err(geli::Error::NotGeli) => return Opened::Plain(under),
        // GELI on another provider (a whole disk's metadata seen through a partition).
        Ok(md) if md.provsize != size => return Opened::Plain(under),
        Ok(md) => md,
        Err(e) => {
            let _ = writeln!(con, "loader: {name}: {e}");
            return Opened::Locked;
        }
    };
    if !md.boots() {
        let _ = writeln!(
            con,
            "loader: {name}: GELI, not marked for boot (geli init -b -g)"
        );
        return Opened::Locked;
    }
    let mut tries = 0;
    loop {
        if !keys.passphrase.is_empty() {
            if md.iterations > 0 {
                let _ = writeln!(
                    con,
                    "Calculating GELI Decryption Key for {name} {} iterations...",
                    md.iterations
                );
            }
            let key = md.user_key(&keys.passphrase);
            if let Ok(mkey) = md.unlock(&key) {
                if !keys.handoff.contains(&key.0) && keys.handoff.len() < bootproto::MAX_GELI_KEYS {
                    keys.handoff.push(key.0);
                }
                return match geli::Provider::new(&md, &mkey, sector) {
                    Ok(provider) => Opened::Eli(alloc::boxed::Box::new(Eli { under, provider })),
                    Err(e) => {
                        let _ = writeln!(con, "loader: {name}: {e}");
                        Opened::Locked
                    }
                };
            }
            if tries > 0 {
                let _ = writeln!(con, "Bad GELI key: bad password?");
            }
        }
        if tries == TRIES {
            crypto_wipe(&mut keys.passphrase);
            keys.passphrase.clear();
            return Opened::Locked;
        }
        tries += 1;
        let _ = write!(con, "GELI Passphrase for {name} ");
        let visible = md.flags & geli::flag::GELIDISPLAYPASS != 0;
        crypto_wipe(&mut keys.passphrase);
        keys.passphrase = read_line(st, con, visible);
        let _ = writeln!(con);
    }
}

/// A line from the console, without its end (`pwgets`): backspace and delete take a character
/// back, control-U and control-W the whole line; the characters are shown only if `visible`.
fn read_line(st: &SystemTable, con: &mut Console<'_>, visible: bool) -> Vec<u8> {
    let mut line = Vec::new();
    loop {
        let Some(key) = st.read_key() else {
            st.stall(10_000);
            continue;
        };
        let Ok(c) = u8::try_from(key.unicode_char) else {
            continue;
        };
        match c {
            0 => {}
            b'\r' | b'\n' => return line,
            0x08 | 0x7f => {
                if line.pop().is_some() && visible {
                    let _ = write!(con, "\u{8} \u{8}");
                }
            }
            0x15 | 0x17 => {
                if visible {
                    for _ in 0..line.len() {
                        let _ = write!(con, "\u{8} \u{8}");
                    }
                }
                crypto_wipe(&mut line);
                line.clear();
            }
            c if line.len() < PASSPHRASE_MAX - 1 && (c == b'\t' || c >= 0x20) => {
                line.push(c);
                if visible {
                    let _ = write!(con, "{}", char::from(c));
                }
            }
            _ => {}
        }
    }
}
