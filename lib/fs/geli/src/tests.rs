// SPDX-License-Identifier: BSD-2-Clause
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test patterns are bytes cut from counters"
)]

extern crate std;
use std::vec::Vec;

use super::*;

/// Metadata as `geli init` writes it, for a known master key: the slot
/// encrypted under the passphrase's key, its HMAC appended (`g_eli_mkey_encrypt`).
fn init(
    passphrase: &[u8],
    iterations: i32,
    keylen: u16,
    mkey: &[u8; 128],
    provsize: u64,
) -> Metadata {
    let mut md = Metadata {
        version: VERSION,
        flags: flag::BOOT | flag::GELIBOOT,
        ealgo: CRYPTO_AES_XTS,
        keylen,
        aalgo: 0,
        provsize,
        sectorsize: 4096,
        keys: 1,
        iterations,
        salt: [0; SALT_LEN],
        mkeys: [0; MAX_KEYS * MKEY_LEN],
    };
    for (i, b) in md.salt.iter_mut().enumerate() {
        *b = (i * 3) as u8;
    }
    let key = md.user_key(passphrase);
    let hmkey = hmac::Key::<Sha512>::new(&key.0).mac(&[0]);
    let mut slot = [0u8; MKEY_LEN];
    slot[..128].copy_from_slice(mkey);
    let mac = hmac::Key::<Sha512>::new(&hmkey).mac(mkey);
    slot[128..].copy_from_slice(&mac);
    let enckey = hmac::Key::<Sha512>::new(&key.0).mac(&[1]);
    Aes::new(&enckey[..usize::from(keylen / 8)])
        .unwrap()
        .cbc_encrypt(&mut [0; 16], &mut slot);
    md.mkeys[..MKEY_LEN].copy_from_slice(&slot);
    md
}

fn mkey() -> [u8; 128] {
    core::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(11))
}

#[test]
fn metadata_round_trips_and_is_checked() {
    let md = init(b"hunter2", 1000, 256, &mkey(), 8 << 30);
    let mut sector = [0u8; 4096];
    sector[..METADATA_LEN].copy_from_slice(&md.encode());
    let parsed = Metadata::parse(&sector).unwrap();
    assert!(parsed == md && parsed.boots());
    assert_eq!(parsed.data_bytes(512), (8 << 30) - 4096);
    assert_eq!(parsed.data_bytes(4096), (8 << 30) - 4096);
    // Any byte changed: damaged, not misread.
    for at in [16, 30, 47, 200, BODY_LEN - 1, BODY_LEN] {
        let mut bad = sector;
        bad[at] ^= 1;
        assert_eq!(
            Metadata::parse(&bad).err(),
            Some(Error::Damaged),
            "byte {at}"
        );
    }
    assert_eq!(Metadata::parse(&[0; 4096]).err(), Some(Error::NotGeli));
    assert_eq!(Metadata::parse(&sector[..100]).err(), Some(Error::NotGeli));
}

#[test]
fn what_it_cannot_read_is_named() {
    let base = init(b"pw", 10, 128, &mkey(), 1 << 20);
    let refused = |change: fn(&mut Metadata)| {
        let mut md = base.clone();
        change(&mut md);
        Metadata::parse(&md.encode())
    };
    assert_eq!(
        refused(|m| m.version = 6).err(),
        Some(Error::Unsupported("metadata before version 7"))
    );
    assert_eq!(
        refused(|m| m.flags |= flag::AUTH).err(),
        Some(Error::Unsupported("data authentication"))
    );
    assert_eq!(
        refused(|m| m.ealgo = 11).err(),
        Some(Error::Unsupported("encryption other than AES-XTS"))
    );
    assert!(matches!(
        refused(|m| m.keylen = 192),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        refused(|m| m.sectorsize = 1000),
        Err(Error::Unsupported(_))
    ));
    assert_eq!(refused(|m| m.iterations = -1).err(), Some(Error::Damaged));
}

#[test]
fn the_passphrase_opens_the_master_key_and_no_other_does() {
    for (keylen, iterations) in [(128, 0), (256, 1), (256, 2000)] {
        let md = init(b"correct horse", iterations, keylen, &mkey(), 1 << 30);
        let m = md.unlock(&md.user_key(b"correct horse")).unwrap();
        assert_eq!(m.0, mkey());
        assert_eq!(
            md.unlock(&md.user_key(b"correct horsf")).err(),
            Some(Error::WrongKey)
        );
    }
    // A key in the second slot only.
    let mut md = init(b"two", 5, 256, &mkey(), 1 << 30);
    md.mkeys.copy_within(..MKEY_LEN, MKEY_LEN);
    md.mkeys[..MKEY_LEN].fill(0);
    md.keys = 0b10;
    assert_eq!(md.unlock(&md.user_key(b"two")).unwrap().0, mkey());
    md.keys = 0b01;
    assert_eq!(md.unlock(&md.user_key(b"two")).err(), Some(Error::WrongKey));
}

#[test]
fn sectors_round_trip_and_each_run_has_its_own_key() {
    let md = init(b"pw", 1, 256, &mkey(), 16 << 30);
    let p = Provider::new(&md, &md.unlock(&md.user_key(b"pw")).unwrap(), 512).unwrap();
    // The first key's last sector and the second key's first (2^20 sectors of 4 KiB each).
    let edge = (1u64 << 20) * 4096;
    assert_eq!((p.key_number(edge - 4096), p.key_number(edge)), (0, 1));
    let plain: Vec<u8> = (0..8192).map(|i| (i % 251) as u8).collect();
    let mut data = plain.clone();
    p.encrypt(edge - 4096, &mut data).unwrap();
    assert_ne!(data[..4096], plain[..4096]);
    // The same plaintext under the next key, at the next offset, encrypts differently.
    let mut again = plain[..4096].to_vec();
    p.encrypt(edge, &mut again).unwrap();
    assert_ne!(again, data[4096..]);
    p.decrypt(edge - 4096, &mut data).unwrap();
    assert_eq!(data, plain);
    assert!(p.decrypt(100, &mut data).is_err(), "not on a sector");
    assert!(p.decrypt(0, &mut data[..100]).is_err(), "not whole sectors");
}

/// What FreeBSD 15.2's `geli init -b -g -B none -e AES-XTS -l <bits> -s 4096 -i 1000` wrote on a
/// 4 MiB md(4) device, after `geli attach` and 4 sectors of a pattern written through `.eli`:
/// the first 4 sectors, then the last 4 KiB (the metadata is in its last 512 bytes, md(4)'s sector).
fn freebsd_written(fixture: &[u8], keylen: u16) {
    let data = &fixture[..4 * 4096];
    let meta = &fixture[fixture.len() - 512..];
    let md = Metadata::parse(meta).unwrap();
    assert_eq!(
        (md.version, md.keylen, md.sectorsize, md.iterations),
        (7, keylen, 4096, 1000)
    );
    assert_eq!((md.provsize, md.keys), (4 << 20, 1));
    assert!(md.boots());
    // Encoding what was parsed gives the same bytes back.
    assert_eq!(md.encode().as_slice(), &meta[..METADATA_LEN]);
    assert_eq!(
        md.unlock(&md.user_key(b"correct horse battery stapl"))
            .err(),
        Some(Error::WrongKey)
    );
    let key = md
        .unlock(&md.user_key(b"correct horse battery staple"))
        .unwrap();
    let p = Provider::new(&md, &key, 512).unwrap();
    assert_eq!(p.data_bytes(), (4 << 20) - 4096);
    let mut plain = data.to_vec();
    p.decrypt(0, &mut plain).unwrap();
    let pattern: Vec<u8> = (0..4)
        .flat_map(|i| (0..4096).map(move |j| ((i * 7 + j) % 251) as u8))
        .collect();
    assert_eq!(plain, pattern);
    // And encrypting the pattern writes what FreeBSD wrote.
    let mut again = pattern;
    p.encrypt(0, &mut again).unwrap();
    assert_eq!(again, data);
}

#[test]
fn reads_and_writes_what_freebsd_geli_wrote_256() {
    freebsd_written(include_bytes!("fixtures/geli-xts256.bin"), 256);
}

#[test]
fn reads_and_writes_what_freebsd_geli_wrote_128() {
    freebsd_written(include_bytes!("fixtures/geli-xts128.bin"), 128);
}
