// SPDX-License-Identifier: BSD-2-Clause
//! Poly1305 (RFC 8439 §2.5), in constant time with limbs of 44, 44 and 42
//! bits, whose products have 128.

/// Bytes in a tag.
pub const TAG: usize = 16;

const M44: u64 = (1 << 44) - 1;
const M42: u64 = (1 << 42) - 1;
/// What a whole block has above its last bit, in the last limb.
const HIGH: u64 = 1 << 40;

/// A MAC in progress.
#[derive(Clone)]
pub struct Poly1305 {
    r: [u64; 3],
    h: [u64; 3],
    pad: [u64; 3],
    buf: [u8; 16],
    fill: usize,
}

impl core::fmt::Debug for Poly1305 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never the key.
        f.debug_struct("Poly1305").finish_non_exhaustive()
    }
}

/// 128 bits as limbs.
fn limbs(b: &[u8; 16]) -> [u64; 3] {
    let v = u128::from_le_bytes(*b);
    [v as u64 & M44, (v >> 44) as u64 & M44, (v >> 88) as u64]
}

fn times(a: u64, b: u64) -> u128 {
    u128::from(a) * u128::from(b)
}

impl Poly1305 {
    /// The one-time key: r (clamped) then s.
    #[must_use]
    pub fn new(key: &[u8; 32]) -> Self {
        let (mut r, mut pad) = ([0; 16], [0; 16]);
        r.copy_from_slice(&key[..16]);
        pad.copy_from_slice(&key[16..]);
        let r = u128::from_le_bytes(r) & 0x0fff_fffc_0fff_fffc_0fff_fffc_0fff_ffff;
        Self {
            r: limbs(&r.to_le_bytes()),
            h: [0; 3],
            pad: limbs(&pad),
            buf: [0; 16],
            fill: 0,
        }
    }

    /// Adds each block (`high` is [`HIGH`] for whole ones) and multiplies by
    /// r.
    fn blocks(&mut self, m: &[[u8; 16]], high: u64) {
        let [r0, r1, r2] = self.r;
        // What is above 2^130 counts five times, and the limbs have two bits
        // more than that.
        let (s1, s2) = (r1 * 20, r2 * 20);
        let [mut h0, mut h1, mut h2] = self.h;
        for b in m {
            let [m0, m1, m2] = limbs(b);
            h0 += m0;
            h1 += m1;
            h2 += m2 | high;
            let d0 = times(h0, r0) + times(h1, s2) + times(h2, s1);
            let mut d1 = times(h0, r1) + times(h1, r0) + times(h2, s2);
            let mut d2 = times(h0, r2) + times(h1, r1) + times(h2, r0);
            d1 += u128::from((d0 >> 44) as u64);
            d2 += u128::from((d1 >> 44) as u64);
            h0 = (d0 as u64 & M44) + (d2 >> 42) as u64 * 5;
            h1 = (d1 as u64 & M44) + (h0 >> 44);
            h0 &= M44;
            h2 = d2 as u64 & M42;
        }
        self.h = [h0, h1, h2];
    }

    pub fn update(&mut self, mut data: &[u8]) {
        if self.fill != 0 {
            let n = (16 - self.fill).min(data.len());
            self.buf[self.fill..self.fill + n].copy_from_slice(&data[..n]);
            self.fill += n;
            data = &data[n..];
            if self.fill < 16 {
                return;
            }
            let b = self.buf;
            self.blocks(&[b], HIGH);
            self.fill = 0;
        }
        let (blocks, rest) = data.as_chunks::<16>();
        self.blocks(blocks, HIGH);
        self.buf[..rest.len()].copy_from_slice(rest);
        self.fill = rest.len();
    }

    /// Pads what was added so far to a block boundary with zeros (the
    /// AEAD construction's padding).
    pub fn pad16(&mut self) {
        if self.fill != 0 {
            self.update(&[0; 16][..16 - self.fill]);
        }
    }

    #[must_use]
    pub fn finish(mut self) -> [u8; TAG] {
        if self.fill != 0 {
            let mut b = [0u8; 16];
            b[..self.fill].copy_from_slice(&self.buf[..self.fill]);
            b[self.fill] = 1;
            self.blocks(&[b], 0);
        }
        // Every carry of h; twice around is enough.
        let [mut h0, mut h1, mut h2] = self.h;
        for _ in 0..2 {
            h2 += h1 >> 44;
            h1 &= M44;
            h0 += (h2 >> 42) * 5;
            h2 &= M42;
            h1 += h0 >> 44;
            h0 &= M44;
        }
        // g = h + 5 - 2^130; take g if it did not borrow.
        let g0 = h0 + 5;
        let g1 = h1 + (g0 >> 44);
        let g2 = (h2 + (g1 >> 44)).wrapping_sub(1 << 42);
        let take = (g2 >> 63).wrapping_sub(1);
        let of = |h: u64, g: u64| h & !take | g & take;
        // h + s, of which 128 bits count.
        let h0 = of(h0, g0 & M44) + self.pad[0];
        let h1 = of(h1, g1 & M44) + self.pad[1] + (h0 >> 44);
        let h2 = of(h2, g2 & M42) + self.pad[2] + (h1 >> 44);
        let tag = u128::from(h0 & M44) | u128::from(h1 & M44) << 44 | u128::from(h2) << 88;
        tag.to_le_bytes()
    }
}

impl Drop for Poly1305 {
    fn drop(&mut self) {
        self.r = [0; 3];
        self.pad = [0; 3];
        self.h = [0; 3];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8439 §A.3, vectors 7 to 11: sums about 2^130 - 5 and 2^128.
    #[test]
    fn carries_and_the_modulus() {
        const F: [u8; 16] = [0xff; 16];
        let low = |b: u8, rest: u8| {
            let mut v = [rest; 16];
            v[0] = b;
            v
        };
        let tag = |r: [u8; 16], s: [u8; 16], m: &[[u8; 16]]| {
            let mut key = [0; 32];
            key[..16].copy_from_slice(&r);
            key[16..].copy_from_slice(&s);
            let mut p = Poly1305::new(&key);
            p.update(m.as_flattened());
            p.finish()
        };
        let (one, two, none) = (low(1, 0), low(2, 0), [0; 16]);
        assert_eq!(tag(two, none, &[F]), low(3, 0));
        assert_eq!(tag(two, F, &[two]), low(3, 0));
        let mut x = F;
        x[0] = 0xf0;
        assert_eq!(tag(one, none, &[F, x, low(0x11, 0)]), low(5, 0));
        let mut y = [0xfe; 16];
        y[0] = 0xfb;
        assert_eq!(tag(one, none, &[F, y, [1; 16]]), none);
        assert_eq!(tag(two, none, &[low(0xfd, 0xff)]), low(0xfa, 0xff));
    }
}
