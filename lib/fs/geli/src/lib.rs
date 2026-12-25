// SPDX-License-Identifier: BSD-2-Clause
//! GELI, FreeBSD's disk encryption (geli(8)), as the boot loader and the
//! kernel's `geom_eli` read and write it (docs/system/installer.md §2.4, backlog N4):
//! the metadata in a provider's last sector, the passphrase's key, the master
//! key it unlocks, and each sector's AES-XTS.
//!
//! It reads what FreeBSD 15's `geli init` writes: version 7 metadata,
//! AES-XTS with 128- or 256-bit keys, no data authentication. Anything else
//! is refused with [`Error::Unsupported`] and its name. Nothing panics on bad
//! input: the metadata's MD5 is checked before its fields are trusted.
//!
//! Behavior reference: FreeBSD's `sys/geom/eli` (`g_eli.h`, `g_eli_key.c`,
//! `g_eli_key_cache.c`, `g_eli_hmac.c`) and `lib/geom/eli/geom_eli.c`.

#![no_std]
#![forbid(unsafe_code)]

use crypto::cbc::Engine as _;
use crypto::xts::{self, Xts};
use crypto::{aes::Aes, hmac, md5, pbkdf2, sha512::Sha512};

#[cfg(test)]
mod tests;

/// `GEOM::ELI`, NUL-padded to 16 bytes.
const MAGIC: &[u8; 16] = b"GEOM::ELI\0\0\0\0\0\0\0";
/// The metadata version this reads (`G_ELI_VERSION_07`).
pub const VERSION: u32 = 7;
/// opencrypto's algorithm numbers.
const CRYPTO_AES_XTS: u16 = 22;
/// The master key slots, and each slot's size: the data and IV keys, then their HMAC.
pub const MAX_KEYS: usize = 2;
pub const KEY_LEN: usize = 64;
pub const MKEY_LEN: usize = 2 * KEY_LEN + 64;
pub const SALT_LEN: usize = 64;
/// Where the salt starts: `struct g_eli_metadata` is packed, so right after the iterations.
const SALT_AT: usize = 47;
/// The metadata's bytes before its MD5, and with it.
const BODY_LEN: usize = 16 + 4 + 4 + 2 + 2 + 2 + 8 + 4 + 1 + 4 + SALT_LEN + MAX_KEYS * MKEY_LEN;
pub const METADATA_LEN: usize = BODY_LEN + 16;
/// Each run of 2^20 bytes' worth of sectors has its own key (`G_ELI_KEY_SHIFT`).
const KEY_SHIFT: u32 = 20;

/// The flags this reads (`G_ELI_FLAG_*`).
pub mod flag {
    /// A one-time key (swap): no metadata on disk.
    pub const ONETIME: u32 = 0x1;
    /// Attached by the kernel at boot, from the loader's keys or a prompt.
    pub const BOOT: u32 = 0x2;
    /// Data authentication (HMAC per sector), which this does not read.
    pub const AUTH: u32 = 0x10;
    /// Read-only.
    pub const RO: u32 = 0x20;
    /// The loader may decrypt it (`geli init -g`).
    pub const GELIBOOT: u32 = 0x80;
    /// The loader shows the passphrase as it is typed.
    pub const GELIDISPLAYPASS: u32 = 0x100;
}

/// Why a provider cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The sector is not GELI metadata.
    NotGeli,
    /// The metadata's MD5 does not match: damaged.
    Damaged,
    /// Valid metadata that this does not read.
    Unsupported(&'static str),
    /// No master key opens with this key.
    WrongKey,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::NotGeli => f.write_str("no GELI metadata"),
            Error::Damaged => f.write_str("the GELI metadata is damaged (its MD5 does not match)"),
            Error::Unsupported(what) => write!(f, "GELI {what} is not supported"),
            Error::WrongKey => f.write_str("the passphrase does not open this disk"),
        }
    }
}

/// A provider's metadata (`struct g_eli_metadata`).
#[derive(Clone, PartialEq, Eq)]
pub struct Metadata {
    pub version: u32,
    pub flags: u32,
    /// The encryption algorithm (opencrypto's number).
    pub ealgo: u16,
    /// The key length in bits: 128 or 256 (each XTS half).
    pub keylen: u16,
    pub aalgo: u16,
    /// The underlying provider's size in bytes; the last sector is the metadata.
    pub provsize: u64,
    pub sectorsize: u32,
    /// Which master key slots are in use (bit `n` for slot `n`).
    pub keys: u8,
    /// PKCS #5 v2 iterations; 0 means the passphrase is hashed with the salt instead.
    pub iterations: i32,
    pub salt: [u8; SALT_LEN],
    pub mkeys: [u8; MAX_KEYS * MKEY_LEN],
}

impl core::fmt::Debug for Metadata {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never the salt or the encrypted keys.
        f.debug_struct("Metadata")
            .field("version", &self.version)
            .field("flags", &self.flags)
            .field("ealgo", &self.ealgo)
            .field("keylen", &self.keylen)
            .field("provsize", &self.provsize)
            .field("sectorsize", &self.sectorsize)
            .field("keys", &self.keys)
            .field("iterations", &self.iterations)
            .finish_non_exhaustive()
    }
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn le64(b: &[u8], at: usize) -> u64 {
    let mut a = [0; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

impl Metadata {
    /// The metadata in `sector` (a provider's last), checked.
    pub fn parse(sector: &[u8]) -> Result<Self, Error> {
        if sector.len() < METADATA_LEN || &sector[..16] != MAGIC {
            return Err(Error::NotGeli);
        }
        let version = le32(sector, 16);
        if md5::md5(&sector[..BODY_LEN]) != sector[BODY_LEN..METADATA_LEN] {
            return Err(Error::Damaged);
        }
        let mut salt = [0; SALT_LEN];
        let mut mkeys = [0; MAX_KEYS * MKEY_LEN];
        salt.copy_from_slice(&sector[SALT_AT..SALT_AT + SALT_LEN]);
        mkeys.copy_from_slice(&sector[SALT_AT + SALT_LEN..BODY_LEN]);
        let md = Self {
            version,
            flags: le32(sector, 20),
            ealgo: le16(sector, 24),
            keylen: le16(sector, 26),
            aalgo: le16(sector, 28),
            provsize: le64(sector, 30),
            sectorsize: le32(sector, 38),
            keys: sector[42],
            iterations: le32(sector, 43).cast_signed(),
            salt,
            mkeys,
        };
        if md.version != VERSION {
            return Err(Error::Unsupported("metadata before version 7"));
        }
        if md.flags & flag::AUTH != 0 {
            return Err(Error::Unsupported("data authentication"));
        }
        if md.ealgo != CRYPTO_AES_XTS {
            return Err(Error::Unsupported("encryption other than AES-XTS"));
        }
        if md.keylen != 128 && md.keylen != 256 {
            return Err(Error::Unsupported(
                "a key length other than 128 or 256 bits",
            ));
        }
        if md.iterations < 0 {
            return Err(Error::Damaged);
        }
        if !md.sectorsize.is_power_of_two()
            || md.sectorsize < 512
            || u64::from(md.sectorsize) > md.provsize
        {
            return Err(Error::Unsupported("this sector size"));
        }
        Ok(md)
    }

    /// The metadata as it is written, with its MD5, at the start of a sector.
    #[must_use]
    pub fn encode(&self) -> [u8; METADATA_LEN] {
        let mut b = [0u8; METADATA_LEN];
        b[..16].copy_from_slice(MAGIC);
        b[16..20].copy_from_slice(&self.version.to_le_bytes());
        b[20..24].copy_from_slice(&self.flags.to_le_bytes());
        b[24..26].copy_from_slice(&self.ealgo.to_le_bytes());
        b[26..28].copy_from_slice(&self.keylen.to_le_bytes());
        b[28..30].copy_from_slice(&self.aalgo.to_le_bytes());
        b[30..38].copy_from_slice(&self.provsize.to_le_bytes());
        b[38..42].copy_from_slice(&self.sectorsize.to_le_bytes());
        b[42] = self.keys;
        b[43..SALT_AT].copy_from_slice(&self.iterations.to_le_bytes());
        b[SALT_AT..SALT_AT + SALT_LEN].copy_from_slice(&self.salt);
        b[SALT_AT + SALT_LEN..BODY_LEN].copy_from_slice(&self.mkeys);
        let hash = md5::md5(&b[..BODY_LEN]);
        b[BODY_LEN..].copy_from_slice(&hash);
        b
    }

    /// Whether the loader may unlock it at boot (`geli init -b -g`).
    #[must_use]
    pub fn boots(&self) -> bool {
        self.flags & flag::BOOT != 0 && self.flags & flag::GELIBOOT != 0
    }

    /// The decrypted provider's size (`eli_mediasize`): all but the underlying provider's last
    /// sector, which holds the metadata, cut to whole GELI sectors.
    #[must_use]
    pub fn data_bytes(&self, provider_sector: u32) -> u64 {
        let mut size = self.provsize.saturating_sub(u64::from(provider_sector));
        if self.flags & flag::ONETIME != 0 {
            size = self.provsize;
        }
        size - size % u64::from(self.sectorsize)
    }

    /// The key a passphrase gives, as `geli attach` computes it and hands to the kernel.
    #[must_use]
    pub fn user_key(&self, passphrase: &[u8]) -> UserKey {
        let mut m = hmac::Key::<Sha512>::new(&[]).start();
        if self.iterations == 0 {
            m.update(&self.salt);
            m.update(passphrase);
        } else {
            let mut dkey = [0u8; KEY_LEN];
            pbkdf2::derive::<Sha512>(
                passphrase,
                &self.salt,
                self.iterations.unsigned_abs(),
                &mut dkey,
            );
            m.update(&dkey);
            crypto::wipe(&mut dkey);
        }
        UserKey(m.finish())
    }

    /// The master key `key` opens, from the first slot it opens (`g_eli_mkey_decrypt_any`).
    pub fn unlock(&self, key: &UserKey) -> Result<MasterKey, Error> {
        let mut enckey = hmac::Key::<Sha512>::new(&key.0).mac(&[1]);
        let aes = Aes::new(&enckey[..usize::from(self.keylen / 8)]);
        crypto::wipe(&mut enckey);
        let aes = aes.ok_or(Error::Unsupported("this key length"))?;
        // The HMAC's key: HMAC-SHA-512(user key, 0).
        let mut hmkey = hmac::Key::<Sha512>::new(&key.0).mac(&[0]);
        let check = hmac::Key::<Sha512>::new(&hmkey);
        crypto::wipe(&mut hmkey);
        for slot in 0..MAX_KEYS {
            if self.keys & (1 << slot) == 0 {
                continue;
            }
            let mut m = [0u8; MKEY_LEN];
            m.copy_from_slice(&self.mkeys[slot * MKEY_LEN..(slot + 1) * MKEY_LEN]);
            aes.cbc_decrypt(&mut [0; 16], &mut m);
            let mac = check.mac(&m[..2 * KEY_LEN]);
            if constant_time_eq(&mac, &m[2 * KEY_LEN..]) {
                let mut out = [0u8; 2 * KEY_LEN];
                out.copy_from_slice(&m[..2 * KEY_LEN]);
                crypto::wipe(&mut m);
                return Ok(MasterKey(out));
            }
            crypto::wipe(&mut m);
        }
        Err(Error::WrongKey)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// The key `geli attach` derives from the passphrase (64 bytes), wiped when dropped.
pub struct UserKey(pub [u8; KEY_LEN]);

impl core::fmt::Debug for UserKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UserKey").finish_non_exhaustive()
    }
}

impl Drop for UserKey {
    fn drop(&mut self) {
        crypto::wipe(&mut self.0);
    }
}

/// The master key: the IV key, then the data key; wiped when dropped.
pub struct MasterKey(pub [u8; 2 * KEY_LEN]);

impl core::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MasterKey").finish_non_exhaustive()
    }
}

impl Drop for MasterKey {
    fn drop(&mut self) {
        crypto::wipe(&mut self.0);
    }
}

impl MasterKey {
    /// The data key every sector key is derived from (version 7: not the IV key).
    fn data_key(&self) -> &[u8] {
        &self.0[KEY_LEN..]
    }
}

/// An attached provider's ciphers: each sector's AES-XTS under its run's key.
pub struct Provider {
    data: hmac::Key<Sha512>,
    keylen: usize,
    sectorsize: u64,
    data_bytes: u64,
}

impl core::fmt::Debug for Provider {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Provider").finish_non_exhaustive()
    }
}

impl Provider {
    /// The provider `md` describes, opened with `key`; `provider_sector` is the underlying
    /// provider's sector size.
    pub fn new(md: &Metadata, key: &MasterKey, provider_sector: u32) -> Result<Self, Error> {
        if md.keylen != 128 && md.keylen != 256 {
            return Err(Error::Unsupported(
                "a key length other than 128 or 256 bits",
            ));
        }
        if !md.sectorsize.is_power_of_two()
            || md.sectorsize < 512
            || u64::from(md.sectorsize) > md.provsize
        {
            return Err(Error::Unsupported("this sector size"));
        }
        Ok(Self {
            data: hmac::Key::new(key.data_key()),
            keylen: usize::from(md.keylen / 8),
            sectorsize: u64::from(md.sectorsize),
            data_bytes: md.data_bytes(provider_sector),
        })
    }

    #[must_use]
    pub fn sector_size(&self) -> u64 {
        self.sectorsize
    }

    #[must_use]
    pub fn data_bytes(&self) -> u64 {
        self.data_bytes
    }

    /// Which run's key covers the sector at byte `offset`.
    #[must_use]
    pub fn key_number(&self, offset: u64) -> u64 {
        (offset >> KEY_SHIFT) / self.sectorsize
    }

    /// The cipher for run `n` (`g_eli_key_fill`): its XTS key is
    /// HMAC-SHA-512(data key, "ekey" ‖ n), cut to both halves' length.
    #[must_use]
    pub fn cipher(&self, n: u64) -> Option<Xts> {
        self.cipher_with(n)
    }

    /// As [`Self::cipher`], with the XTS implementation `E` (the CPU's instructions in the kernel).
    pub fn cipher_with<E: xts::Engine>(&self, n: u64) -> Option<E> {
        let mut msg = [0u8; 12];
        msg[..4].copy_from_slice(b"ekey");
        msg[4..].copy_from_slice(&n.to_le_bytes());
        let mut k = self.data.mac(&msg);
        // 32 or 64 bytes, as `new` checked: never None.
        let x = E::new(&k[..2 * self.keylen]);
        crypto::wipe(&mut k);
        x
    }

    /// Decrypts whole sectors read from byte `offset` of the decrypted provider.
    pub fn decrypt(&self, offset: u64, data: &mut [u8]) -> Result<(), Error> {
        self.run::<Xts>(offset, data, false)
    }

    /// Encrypts whole sectors to be written at byte `offset`.
    pub fn encrypt(&self, offset: u64, data: &mut [u8]) -> Result<(), Error> {
        self.run::<Xts>(offset, data, true)
    }

    /// As [`Self::decrypt`], with the XTS implementation `E`.
    pub fn decrypt_with<E: xts::Engine>(&self, offset: u64, data: &mut [u8]) -> Result<(), Error> {
        self.run::<E>(offset, data, false)
    }

    /// As [`Self::encrypt`], with the XTS implementation `E`.
    pub fn encrypt_with<E: xts::Engine>(&self, offset: u64, data: &mut [u8]) -> Result<(), Error> {
        self.run::<E>(offset, data, true)
    }

    fn run<E: xts::Engine>(
        &self,
        offset: u64,
        data: &mut [u8],
        encrypt: bool,
    ) -> Result<(), Error> {
        let step =
            usize::try_from(self.sectorsize).map_err(|_| Error::Unsupported("this sector size"))?;
        if !offset.is_multiple_of(self.sectorsize) || !data.len().is_multiple_of(step) {
            return Err(Error::Unsupported("a transfer that is not whole sectors"));
        }
        let mut cached: Option<(u64, E)> = None;
        for (i, sector) in data.chunks_exact_mut(step).enumerate() {
            let at = offset + (i * step) as u64;
            let n = self.key_number(at);
            if cached.as_ref().is_none_or(|(k, _)| *k != n) {
                cached = Some((
                    n,
                    self.cipher_with::<E>(n)
                        .ok_or(Error::Unsupported("this key length"))?,
                ));
            }
            let Some((_, x)) = cached.as_ref() else {
                continue;
            };
            let mut iv = [0u8; 16];
            iv[..8].copy_from_slice(&at.to_le_bytes());
            if encrypt {
                x.encrypt(&iv, sector);
            } else {
                x.decrypt(&iv, sector);
            }
        }
        Ok(())
    }
}
