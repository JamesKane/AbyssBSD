// SPDX-License-Identifier: BSD-2-Clause
//! Answers to SYNs that are remembered by nobody here: the sequence number in
//! one says, to who has the key, that this filter sent it and what the SYN
//! asked for. So a flood of SYNs takes up no states, and one from a forged
//! address, whose answer never comes, costs nothing more.
//!
//! The number is 24 bits of a hash of the connection's ends, the SYN's number
//! and the other 8 bits, which are, from the lowest: which key it was made
//! with, whether selective acknowledgement was offered (never), and the window
//! scale and maximum segment size, each as a place in a table.
//!
//! Behavior reference: sys/netpfil/pf/pf_syncookies.c.

use core::sync::atomic::{AtomicBool, Ordering};

use crypto::siphash::siphash24;
use sync::SpinLock;

use crate::Syncookies;
use crate::packet::Ends;

/// `PF_SYNCOOKIE_SECRET_LIFETIME`, in seconds.
const KEY_LIFE: u64 = 15;

/// `pf_syncookie_msstab`, `pf_syncookie_wstab`: the smaller of two is taken.
const SIZES: [u16; 8] = [216, 536, 1200, 1360, 1400, 1440, 1452, 1460];
const SCALES: [u8; 8] = [0, 0, 1, 2, 4, 6, 7, 8];

#[derive(Debug)]
struct Jar {
    /// Whether SYNs are answered so now.
    active: bool,
    /// Which key new ones are made with; the other is for those on the way.
    odd: bool,
    keys: [[u8; 16]; 2],
    /// How many were sent with each and did not come back yet.
    away: [u64; 2],
    /// When there is to be a new key.
    due: u64,
}

/// A network stack's.
#[derive(Debug)]
pub(crate) struct Cookies {
    jar: SpinLock<Jar>,
    /// Whether any may come back: most packets need not take the lock.
    out: AtomicBool,
}

/// What a cookie that came back says of the SYN it was for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) size: u16,
    pub(crate) scale: u8,
}

/// Settings that say when.
#[derive(Clone, Copy, Debug)]
pub(crate) struct When {
    pub(crate) mode: Syncookies,
    pub(crate) high: u32,
    pub(crate) low: u32,
    /// How many states are half open.
    pub(crate) half: u64,
}

fn mac(key: &[u8; 16], e: &Ends, seq: u32, bits: u8) -> u32 {
    let mut b = [0; 41];
    b[..16].copy_from_slice(&e.addr[0]);
    b[16..32].copy_from_slice(&e.addr[1]);
    b[32..34].copy_from_slice(&e.port[0].to_be_bytes());
    b[34..36].copy_from_slice(&e.port[1].to_be_bytes());
    b[36..40].copy_from_slice(&seq.to_be_bytes());
    b[40] = bits;
    let h = siphash24(key, &b).to_le_bytes();
    u32::from_le_bytes([h[0], h[1], h[2], h[3]]) ^ u32::from_le_bytes([h[4], h[5], h[6], h[7]])
}

impl Jar {
    /// `pf_syncookie_newkey`.
    fn new_key(&mut self, random: fn() -> u32, now: u64) {
        self.odd = !self.odd;
        let i = usize::from(self.odd);
        self.away[i] = 0;
        for w in self.keys[i].as_chunks_mut::<4>().0 {
            *w = random().to_ne_bytes();
        }
        self.due = now + KEY_LIFE;
    }

    fn is_out(&self) -> bool {
        self.active || self.away != [0; 2]
    }
}

impl Default for Cookies {
    fn default() -> Self {
        let jar = Jar {
            active: false,
            odd: false,
            keys: [[0; 16]; 2],
            away: [0; 2],
            due: 0,
        };
        Self {
            jar: SpinLock::new(jar),
            out: AtomicBool::new(false),
        }
    }
}

impl Cookies {
    pub(crate) fn is_active(&self) -> bool {
        self.jar.lock().active
    }

    /// `pf_synflood_check`: whether SYNs are to be answered so, and whether
    /// that begins with this one.
    pub(crate) fn wanted(&self, w: &When, random: fn() -> u32, now: u64) -> (bool, bool) {
        if w.mode == Syncookies::Never {
            return (false, false);
        }
        let begin = w.mode == Syncookies::Always || w.half > u64::from(w.high);
        // Relaxed: at worst this one gets a state.
        if !begin && !self.out.load(Ordering::Relaxed) {
            return (false, false);
        }
        let mut jar = self.jar.lock();
        let new = begin && !jar.active;
        if new {
            jar.new_key(random, now);
            jar.active = true;
            self.out.store(true, Ordering::Relaxed);
        }
        (jar.active, new && w.mode == Syncookies::Adaptive)
    }

    /// `pf_syncookie_generate`: the number to answer with a SYN between `e`
    /// that has the number `seq`.
    pub(crate) fn bake(&self, e: &Ends, seq: u32, a: Asked) -> u32 {
        let last = |n: usize| u8::try_from(n.saturating_sub(1)).unwrap_or(0);
        let size = last(SIZES.iter().filter(|s| **s <= a.size).count());
        let scale = last(SCALES.iter().filter(|s| **s <= a.scale).count());
        let mut jar = self.jar.lock();
        let bits = size << 5 | scale << 2 | u8::from(jar.odd);
        let i = usize::from(jar.odd);
        jar.away[i] += 1;
        let h = mac(&jar.keys[i], e, seq, bits);
        drop(jar);
        // The bits are not to be seen as they are.
        h & !0xff | u32::from(bits) ^ h >> 24
    }

    /// `pf_syncookie_validate`: what was asked for, if the segment between `e`
    /// with these numbers acknowledges such an answer; and with `take` it is
    /// back.
    pub(crate) fn check(&self, e: &Ends, seq: u32, ack: u32, take: bool) -> Option<Asked> {
        // Relaxed: one whose cookie was just sent is not here yet.
        if !self.out.load(Ordering::Relaxed) {
            return None;
        }
        let (seq, ack) = (seq.wrapping_sub(1), ack.wrapping_sub(1));
        let [top, .., low] = ack.to_be_bytes();
        let bits = low ^ top;
        let i = usize::from(bits & 1);
        let mut jar = self.jar.lock();
        if jar.away[i] == 0 || (mac(&jar.keys[i], e, seq, bits) ^ ack) & !0xff != 0 {
            return None;
        }
        if take {
            jar.away[i] -= 1;
        }
        Some(Asked {
            size: SIZES[usize::from(bits >> 5)],
            scale: SCALES[usize::from(bits >> 2 & 7)],
        })
    }

    /// `pf_syncookie_rotate`, when it is time: whether they are no longer
    /// sent.
    pub(crate) fn turn(&self, w: &When, random: fn() -> u32, now: u64) -> bool {
        if !self.out.load(Ordering::Relaxed) {
            return false;
        }
        let mut jar = self.jar.lock();
        if now < jar.due {
            return false;
        }
        let few = w.half + jar.away[0] + jar.away[1] < u64::from(w.low);
        let end = jar.active
            && match w.mode {
                Syncookies::Never => true,
                Syncookies::Always => false,
                Syncookies::Adaptive => few,
            };
        if end {
            jar.active = false;
        }
        if jar.is_out() {
            jar.new_key(random, now);
        } else {
            jar.keys = [[0; 16]; 2];
            self.out.store(false, Ordering::Relaxed);
        }
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random() -> u32 {
        0x1234_5678
    }

    const fn when(mode: Syncookies, half: u64) -> When {
        When {
            mode,
            high: 10,
            low: 5,
            half,
        }
    }

    #[test]
    fn a_cookie_says_what_was_asked_and_only_to_its_ends() {
        let c = Cookies::default();
        assert_eq!(
            c.wanted(&when(Syncookies::Always, 0), random, 0),
            (true, false)
        );
        let e = Ends {
            addr: [[1; 16], [2; 16]],
            port: [1000, 80],
        };
        for (size, scale, back, back_scale) in [
            (1460, 7, 1460, 7),
            (1459, 5, 1452, 4),
            (9000, 14, 1460, 8),
            (100, 0, 216, 0),
        ] {
            let n = c.bake(&e, u32::MAX, Asked { size, scale });
            let ack = n.wrapping_add(1);
            let got = Asked {
                size: back,
                scale: back_scale,
            };
            assert_eq!(c.check(&e, 0, ack, false), Some(got));
            // Another place, another end, another number.
            assert_eq!(c.check(&e, 1, ack, false), None);
            assert_eq!(c.check(&e, 0, ack ^ 0x100, false), None);
            let o = Ends {
                port: [1001, 80],
                ..e
            };
            assert_eq!(c.check(&o, 0, ack, false), None);
            assert_eq!(c.check(&e, 0, ack, true), Some(got));
            // None is on the way any more.
            assert_eq!(c.check(&e, 0, ack, true), None);
        }
    }

    #[test]
    fn a_flood_starts_and_ends_them() {
        let c = Cookies::default();
        let adaptive = |half| when(Syncookies::Adaptive, half);
        assert_eq!(c.wanted(&adaptive(10), random, 0), (false, false));
        assert_eq!(c.wanted(&adaptive(11), random, 0), (true, true));
        // Until few are left, which is looked at with each new key.
        assert_eq!(c.wanted(&adaptive(1), random, 1), (true, false));
        assert!(!c.turn(&adaptive(1), random, KEY_LIFE - 1));
        assert!(!c.turn(&adaptive(5), random, KEY_LIFE) && c.is_active());
        let e = Ends {
            addr: [[1; 16], [2; 16]],
            port: [1000, 80],
        };
        let asked = Asked {
            size: 536,
            scale: 0,
        };
        let ack = c.bake(&e, 0, asked).wrapping_add(1);
        assert!(c.turn(&adaptive(0), random, 2 * KEY_LIFE) && !c.is_active());
        // One made with the last key is still good; with the one before, not.
        assert_eq!(c.check(&e, 1, ack, false), Some(asked));
        assert!(!c.turn(&adaptive(0), random, 3 * KEY_LIFE));
        assert_eq!(c.check(&e, 1, ack, false), None);
        assert!(!c.turn(&adaptive(0), random, 4 * KEY_LIFE));
        assert!(!c.out.load(Ordering::Relaxed));
        assert_eq!(c.wanted(&adaptive(1), random, 50), (false, false));
        assert_eq!(
            c.wanted(&when(Syncookies::Never, 99), random, 0),
            (false, false)
        );
    }
}
