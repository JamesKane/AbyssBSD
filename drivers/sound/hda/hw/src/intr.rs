// SPDX-License-Identifier: BSD-2-Clause
//! The controller's interrupt and the codecs' unsolicited responses: what goes into `INTCTL`,
//! what `INTSTS` says, and the tags by which a function group knows its pins' news.
//!
//! Behavior reference: sys/dev/sound/pci/hda/hdac.c (`hdac_intr_handler`, `hdac_stream_start`)
//! and hdacc.c (`hdacc_unsol_alloc`), 15.1.

/// `INTCTL`: the controller may interrupt at all.
pub const GIE: u32 = 1 << 31;
/// `INTCTL`: the controller's own events (responses) interrupt.
pub const CIE: u32 = 1 << 30;
/// `INTSTS`: something enabled is pending.
const GIS: u32 = 1 << 31;
/// `INTSTS`: a controller event is pending.
const CIS: u32 = 1 << 30;
/// The streams' bits, in both registers.
const STREAMS: u32 = CIE - 1;

/// What `INTCTL` holds: the streams that interrupt, and whether the driver polls instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Enabled {
    streams: u32,
    /// The driver polls: nothing interrupts, and the rest is kept (`dev.hdac.N.polling`).
    pub polling: bool,
}

impl Enabled {
    /// Stream descriptor `index` interrupts from now on, or no longer.
    pub const fn stream(&mut self, index: usize, on: bool) {
        if index < 30 {
            if on {
                self.streams |= 1 << index;
            } else {
                self.streams &= !(1 << index);
            }
        }
    }

    /// The register.
    #[must_use]
    pub const fn register(self) -> u32 {
        self.streams | CIE | if self.polling { 0 } else { GIE }
    }
}

/// What one reading of `INTSTS` says is pending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    /// Responses came.
    pub controller: bool,
    streams: u32,
}

impl Pending {
    /// Decodes `INTSTS`, `None` if nothing is pending or the controller is gone (all ones).
    #[must_use]
    pub const fn of(intsts: u32) -> Option<Self> {
        if intsts == u32::MAX || intsts & GIS == 0 {
            return None;
        }
        Some(Self {
            controller: intsts & CIS != 0,
            streams: intsts & STREAMS,
        })
    }

    /// The stream descriptors with something pending, below `count`.
    pub fn streams(self, count: usize) -> impl Iterator<Item = usize> {
        (0..count.min(30)).filter(move |i| self.streams & (1 << i) != 0)
    }
}

/// `RIRB`: the response came without a command.
const UNSOLICITED: u32 = 1 << 4;

/// Which codec sent a response, by its extended word, and whether nobody asked for it.
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "a field of four bits")]
pub const fn response_from(extended: u32) -> (u8, bool) {
    ((extended & 0xf) as u8, extended & UNSOLICITED != 0)
}

/// The tag of an unsolicited response: which pin's, by what the pin was told.
#[must_use]
pub const fn tag_of(response: u32) -> u32 {
    response >> 26
}

/// A tag for pin `nid` on a codec whose tags `used` (a bit each) are taken: the node's number if
/// it is free, else the next free one (`hdacc_unsol_alloc`).
#[must_use]
pub fn allocate_tag(used: u64, nid: u8) -> Option<u8> {
    (0..64)
        .map(|i| (nid & 0x3f).wrapping_add(i) & 0x3f)
        .find(|&tag| used & (1 << tag) == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn the_enables_follow_streams_and_polling() {
        let mut e = Enabled::default();
        assert_eq!(e.register(), GIE | CIE);
        e.stream(4, true);
        e.stream(0, true);
        assert_eq!(e.register(), GIE | CIE | 0b1_0001);
        // Polling takes the one bit away and leaves the rest.
        e.polling = true;
        assert_eq!(e.register(), CIE | 0b1_0001);
        e.polling = false;
        e.stream(4, false);
        assert_eq!(e.register(), GIE | CIE | 1);
        // No stream reaches the controller's own bits.
        e.stream(30, true);
        e.stream(64, true);
        assert_eq!(e.register(), GIE | CIE | 1);
    }

    #[test]
    fn pending_events() {
        assert_eq!(Pending::of(0), None);
        assert_eq!(Pending::of(u32::MAX), None, "a controller that is gone");
        // A stream's bit alone, without the global one, is not an interrupt.
        assert_eq!(Pending::of(1 << 4), None);
        let p = Pending::of(GIS | CIS | 1 << 4 | 1 << 9).unwrap();
        assert!(p.controller);
        assert_eq!(p.streams(8).collect::<Vec<_>>(), [4]);
        assert_eq!(p.streams(64).collect::<Vec<_>>(), [4, 9]);
        assert!(!Pending::of(GIS | 1).unwrap().controller);
    }

    #[test]
    fn responses_and_tags() {
        assert_eq!(response_from(0x0000_0002), (2, false));
        assert_eq!(response_from(0x0000_0013), (3, true));
        assert_eq!(tag_of(0x5400_0001), 0x15);
        assert_eq!(allocate_tag(0, 0x15), Some(0x15));
        // Node numbers above 63 wrap, and a taken tag gives the next.
        assert_eq!(allocate_tag(1 << 0x15, 0x55), Some(0x16));
        assert_eq!(allocate_tag(1 << 63, 63), Some(0));
        assert_eq!(allocate_tag(u64::MAX, 3), None);
    }
}
