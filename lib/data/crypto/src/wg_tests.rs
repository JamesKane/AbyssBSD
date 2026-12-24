// SPDX-License-Identifier: BSD-2-Clause
//! What `wg` uses: BLAKE2s, X25519 and XChaCha20-Poly1305, against the
//! published vectors and against other implementations' results.

extern crate std;
use std::format;
use std::vec::Vec;

use crate::blake2s::Blake2s;
use crate::chacha20poly1305::x;
use crate::hmac;
use crate::sha256::Sha256;
use crate::{chacha20, x25519};

fn bytes<const N: usize>(s: &str) -> [u8; N] {
    let v: Vec<u8> = (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    v.try_into().unwrap()
}

fn count<const N: usize>(from: u8) -> [u8; N] {
    core::array::from_fn(|i| from + i as u8)
}

/// RFC 7693 appendix E's test data.
fn sequence(n: usize, seed: u32) -> Vec<u8> {
    let (mut a, mut b) = (0xdead_4badu32.wrapping_mul(seed), 1u32);
    (0..n)
        .map(|_| {
            let t = a.wrapping_add(b);
            (a, b) = (b, t);
            (t >> 24) as u8
        })
        .collect()
}

/// RFC 7693 appendix E: every digest length and input length there, with and
/// without a key, the input in two pieces.
#[test]
fn blake2s_self_test_of_the_rfc() {
    fn all<const N: usize>(total: &mut Blake2s<32>) {
        for len in [0, 3, 64, 65, 255, 1024] {
            let data = sequence(len, len as u32);
            let key: [u8; N] = sequence(N, N as u32).try_into().unwrap();
            for mut h in [Blake2s::<N>::new(), Blake2s::<N>::keyed(&key)] {
                let (one, two) = data.split_at(len / 3);
                h.update(one);
                h.update(two);
                total.update(&h.finish());
            }
        }
    }
    let mut total = Blake2s::<32>::new();
    all::<16>(&mut total);
    all::<20>(&mut total);
    all::<28>(&mut total);
    all::<32>(&mut total);
    let want = "6a411f08ce25adcdfb02aba641451cec53c598b24f4fc787fbdc88797f4c1dfe";
    assert_eq!(total.finish(), bytes(want));
}

/// Python's `hmac` with `hashlib.blake2s`.
#[test]
fn hmac_over_blake2s() {
    let k = hmac::Key::<Blake2s<32>>::new(&count::<32>(0));
    let want = "856f1b248b4d5a741767b3242d3d7a3474e4c3ff1681af8bdd10d7fb6b428d1f";
    assert_eq!(k.mac(b"wireguard"), bytes(want));
}

#[test]
fn x25519_rfc7748() {
    // §5.2.
    let cases = [
        (
            "a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4",
            "e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c",
            "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552",
        ),
        (
            "4b66e9d4d1b4673c5ad22691957d6af5c11b6421e0ea01d42ca4169e7918ba0d",
            "e5210f12786811d3f4b7959d0538ae2c31dbe7106fc03c3efc4cd549c715a493",
            "95cbde9476e8907d7aade45cb4b873f88b595a68799fa152e6f8f7647aac7957",
        ),
    ];
    for (k, u, out) in cases {
        assert_eq!(x25519::shared(&bytes(k), &bytes(u)), Some(bytes(out)));
    }
    let (mut k, mut u) = (bytes(&format!("09{:0>62}", 0)), [0; 32]);
    u[0] = 9;
    for i in 1..=1000 {
        (k, u) = (x25519::shared(&k, &u).unwrap(), k);
        if i == 1 {
            let want = "422c8e7a6227d7bca1350b3e2bb7279f7897b87bb6854b783c60e80311ae3079";
            assert_eq!(k, bytes(want));
        }
    }
    let want = "684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51";
    assert_eq!(k, bytes(want));
    // §6.1.
    let a = bytes("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
    let b = bytes("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb");
    let (pa, pb) = (x25519::public(&a), x25519::public(&b));
    let want = "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a";
    assert_eq!(pa, bytes(want));
    let want = "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f";
    assert_eq!(pb, bytes(want));
    let want = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742";
    assert_eq!(x25519::shared(&a, &pb), Some(bytes(want)));
    assert_eq!(x25519::shared(&b, &pa), Some(bytes(want)));
}

/// OpenSSL's results for 200 secrets and public keys, among these ones that
/// are over the prime, and some that share only zeros.
#[test]
fn x25519_as_openssl() {
    let sha = |s: &str| {
        let mut h = Sha256::new();
        h.update(s.as_bytes());
        h.finish()
    };
    let mut all = Sha256::new();
    for i in 0..200usize {
        let (s, mut p) = (sha(&format!("s{i}")), sha(&format!("p{i}")));
        if i % 4 == 0 {
            p[..=i / 8 % 31].fill(0xff);
        }
        if i % 8 == 1 {
            p = [0; 32];
            if i / 8 < 19 {
                p.fill(0xff);
                p[0] = 0xed + (i / 8) as u8;
                p[31] = 0x7f;
            } else {
                p[0] = i as u8;
            }
        }
        all.update(&x25519::public(&s));
        match x25519::shared(&s, &p) {
            Some(r) => all.update(&r),
            None => all.update(b"zero"),
        }
    }
    let want = "69064983f3c76e8c794983551f2e8e72b7f42fc3c2ee39ffbe02554c25d388b6";
    assert_eq!(all.finish(), bytes(want));
}

/// draft-irtf-cfrg-xchacha-03 §2.2.1 and §A.3.1.
#[test]
fn xchacha20poly1305_of_the_draft() {
    let k = chacha20::subkey(&count(0), &bytes("000000090000004a0000000031415927"));
    let want = "82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc";
    assert_eq!(k, bytes(want));
    let text = b"Ladies and Gentlemen of the class of '99: If I could offer you \
                 only one tip for the future, sunscreen would be it.";
    let (key, nonce) = (count(0x80), count(0x40));
    let aad: [u8; 12] = bytes("50515253c0c1c2c3c4c5c6c7");
    let mut data = text.to_vec();
    let tag = x::seal(&key, &nonce, &aad, &mut data);
    assert_eq!(tag, bytes("c0875924c1c7987947deafd8780acf49"));
    assert_eq!(data[..16], bytes::<16>("bd6d179d3e83d43b9576579493c0e939"));
    let mut bad = tag;
    bad[3] ^= 1;
    let sealed = data.clone();
    assert!(!x::open(&key, &nonce, &aad, &mut data, &bad));
    assert_eq!(data, sealed);
    assert!(x::open(&key, &nonce, &aad, &mut data, &tag));
    assert_eq!(data, text);
}
