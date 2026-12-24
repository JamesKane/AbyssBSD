// SPDX-License-Identifier: BSD-2-Clause
//! X25519, Diffie-Hellman on Curve25519 (RFC 7748 §5), in time that does not
//! depend on the secret.

use core::hint::black_box;

/// Bytes in a secret, in a public key, and in what two of them share.
pub const KEY: usize = 32;

const MASK: u64 = (1 << 51) - 1;

/// An element of the field of 2^255 - 19, in five limbs of 51 bits: `mul`
/// takes limbs under 2^54 and leaves them under 2^52.
#[derive(Clone, Copy)]
struct Fe([u64; 5]);

const ZERO: Fe = Fe([0; 5]);
const ONE: Fe = Fe([1, 0, 0, 0, 0]);

fn wide(a: u64, b: u64) -> u128 {
    u128::from(a) * u128::from(b)
}

impl Fe {
    /// The element of bytes `b`, whose highest bit is not looked at.
    fn from_bytes(b: &[u8; KEY]) -> Self {
        let mut w = [0u64; 4];
        for (w, b) in w.iter_mut().zip(b.as_chunks::<8>().0) {
            *w = u64::from_le_bytes(*b);
        }
        Self([
            w[0] & MASK,
            (w[0] >> 51 | w[1] << 13) & MASK,
            (w[1] >> 38 | w[2] << 26) & MASK,
            (w[2] >> 25 | w[3] << 39) & MASK,
            w[3] >> 12 & MASK,
        ])
    }

    /// The one number under 2^255 - 19 that it is.
    fn to_bytes(self) -> [u8; KEY] {
        let mut l = self.0;
        for _ in 0..2 {
            let mut c = 0;
            for x in &mut l {
                *x += c;
                c = *x >> 51;
                *x &= MASK;
            }
            l[0] += 19 * c;
        }
        // Now under 2^255 + 19: 1 if it is 2^255 - 19 or more, which is then
        // taken off by adding 19 and dropping bit 255.
        let mut q = 19;
        for x in l {
            q = (x + q) >> 51;
        }
        let mut c = 19 * q;
        for x in &mut l {
            *x += c;
            c = *x >> 51;
            *x &= MASK;
        }
        let w = [
            l[0] | l[1] << 51,
            l[1] >> 13 | l[2] << 38,
            l[2] >> 26 | l[3] << 25,
            l[3] >> 39 | l[4] << 12,
        ];
        let mut out = [0; KEY];
        for (b, w) in out.as_chunks_mut::<8>().0.iter_mut().zip(w) {
            *b = w.to_le_bytes();
        }
        out
    }

    fn add(self, o: Self) -> Self {
        Self(core::array::from_fn(|i| self.0[i] + o.0[i]))
    }

    /// `self - o`, with twice the prime added so that no limb is under 0.
    fn sub(self, o: Self) -> Self {
        const TWO_P: [u64; 5] = [2 * (MASK - 18), 2 * MASK, 2 * MASK, 2 * MASK, 2 * MASK];
        // Limbs under 2^52 may be over those of twice the prime.
        let o = o.carry();
        Self(core::array::from_fn(|i| self.0[i] + TWO_P[i] - o.0[i]))
    }

    fn carry(self) -> Self {
        let mut l = self.0;
        let mut c = 0;
        for x in &mut l {
            *x += c;
            c = *x >> 51;
            *x &= MASK;
        }
        l[0] += 19 * c;
        Self(l)
    }

    fn reduce(r: [u128; 5]) -> Self {
        let mut l = [0u64; 5];
        let mut c = 0u128;
        for (l, r) in l.iter_mut().zip(r) {
            let x = r + c;
            *l = x as u64 & MASK;
            c = x >> 51;
        }
        // What is over 2^255 comes back in 19 times.
        let x = u128::from(l[0]) + c * 19;
        l[0] = x as u64 & MASK;
        l[1] += (x >> 51) as u64;
        Self(l)
    }

    fn mul(self, o: Self) -> Self {
        let (a, b) = (self.0, o.0);
        let n = [0, 19 * b[1], 19 * b[2], 19 * b[3], 19 * b[4]];
        Self::reduce([
            wide(a[0], b[0])
                + wide(a[1], n[4])
                + wide(a[2], n[3])
                + wide(a[3], n[2])
                + wide(a[4], n[1]),
            wide(a[0], b[1])
                + wide(a[1], b[0])
                + wide(a[2], n[4])
                + wide(a[3], n[3])
                + wide(a[4], n[2]),
            wide(a[0], b[2])
                + wide(a[1], b[1])
                + wide(a[2], b[0])
                + wide(a[3], n[4])
                + wide(a[4], n[3]),
            wide(a[0], b[3])
                + wide(a[1], b[2])
                + wide(a[2], b[1])
                + wide(a[3], b[0])
                + wide(a[4], n[4]),
            wide(a[0], b[4])
                + wide(a[1], b[3])
                + wide(a[2], b[2])
                + wide(a[3], b[1])
                + wide(a[4], b[0]),
        ])
    }

    fn square(self) -> Self {
        self.mul(self)
    }

    /// Squared `n` times.
    fn squares(self, n: u32) -> Self {
        (0..n).fold(self, |x, _| x.square())
    }

    /// `a24` of the ladder.
    fn mul_121665(self) -> Self {
        Self::reduce(self.0.map(|x| wide(x, 121_665)))
    }

    /// 1 / `self`, as `self` to the power of 2^255 - 21; 0 for 0.
    fn invert(self) -> Self {
        let z2 = self.square();
        let z9 = z2.squares(2).mul(self);
        let z11 = z9.mul(z2);
        // `z_n` is to the power of 2^n - 1.
        let z_5 = z11.square().mul(z9);
        let z_10 = z_5.squares(5).mul(z_5);
        let z_20 = z_10.squares(10).mul(z_10);
        let z_40 = z_20.squares(20).mul(z_20);
        let z_50 = z_40.squares(10).mul(z_10);
        let z_100 = z_50.squares(50).mul(z_50);
        let z_200 = z_100.squares(100).mul(z_100);
        let z_250 = z_200.squares(50).mul(z_50);
        z_250.squares(5).mul(z11)
    }
}

/// Swaps `a` and `b` if `bit` is 1, without a branch on it.
fn swap(bit: u64, a: &mut Fe, b: &mut Fe) {
    let mask = black_box(bit).wrapping_neg();
    for (a, b) in a.0.iter_mut().zip(&mut b.0) {
        let x = mask & (*a ^ *b);
        *a ^= x;
        *b ^= x;
    }
}

/// `secret` with the bits set and cleared that every secret has so
/// (`curve25519_clamp_secret`).
#[must_use]
pub fn clamp(mut secret: [u8; KEY]) -> [u8; KEY] {
    secret[0] &= 248;
    secret[31] = secret[31] & 127 | 64;
    secret
}

fn ladder(secret: &[u8; KEY], point: &[u8; KEY]) -> [u8; KEY] {
    let k = clamp(*secret);
    let x1 = Fe::from_bytes(point);
    let (mut x2, mut z2, mut x3, mut z3) = (ONE, ZERO, x1, ONE);
    let mut last = 0;
    for t in (0..255).rev() {
        let bit = u64::from(k[t / 8] >> (t % 8) & 1);
        swap(last ^ bit, &mut x2, &mut x3);
        swap(last ^ bit, &mut z2, &mut z3);
        last = bit;
        let a = x2.add(z2);
        let b = x2.sub(z2);
        let (aa, bb) = (a.square(), b.square());
        let e = aa.sub(bb);
        let da = x3.sub(z3).mul(a);
        let cb = x3.add(z3).mul(b);
        x3 = da.add(cb).square();
        z3 = da.sub(cb).square().mul(x1);
        x2 = aa.mul(bb);
        z2 = e.mul(aa.add(e.mul_121665()));
    }
    swap(last, &mut x2, &mut x3);
    swap(last, &mut z2, &mut z3);
    x2.mul(z2.invert()).to_bytes()
}

/// What the holder of `secret` shares with the holder of `public`'s secret;
/// `None` if that is nothing but zeros, which some public keys give with any
/// secret.
#[must_use]
pub fn shared(secret: &[u8; KEY], public: &[u8; KEY]) -> Option<[u8; KEY]> {
    let s = ladder(secret, public);
    (!crate::ct_eq(&s, &[0; KEY])).then_some(s)
}

/// The public key of `secret`.
#[must_use]
pub fn public(secret: &[u8; KEY]) -> [u8; KEY] {
    let mut base = [0; KEY];
    base[0] = 9;
    ladder(secret, &base)
}
