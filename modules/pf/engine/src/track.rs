// SPDX-License-Identifier: BSD-2-Clause
//! Whether a TCP segment belongs in the connection whose state it matches:
//! its place in the sequence must be one the two ends can have reached, or
//! anyone who knows the ports could write into the connection or end it.
//!
//! What each end may send is bounded by what the other has acknowledged and
//! the window it offered (Guido van Rooij, "Real Stateful TCP Packet
//! Filtering in IP Filter").
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_tcp_track_full`,
//! `pf_tcp_track_sloppy`, `pf_create_state`); `edit.rs` has what is done to
//! the numbers of a segment on its way.

use crate::Timeout;

pub(crate) const FIN: u8 = 0x01;
pub(crate) const SYN: u8 = 0x02;
pub(crate) const RST: u8 = 0x04;
pub(crate) const ACK: u8 = 0x10;

/// How far along an end is (`TCPS_*`, whose numbers `pfctl` shows). Other
/// protocols use the first three as none, one and several packets
/// (`PFUDPS_*`, `PFOTHERS_*`).
pub(crate) mod level {
    pub(crate) const SINGLE: u8 = 1;
    pub(crate) const MULTIPLE: u8 = 2;
    pub(crate) const SYN_SENT: u8 = 2;
    pub(crate) const ESTABLISHED: u8 = 4;
    pub(crate) const CLOSING: u8 = 7;
    pub(crate) const FIN_WAIT_2: u8 = 9;
    pub(crate) const TIME_WAIT: u8 = 10;
    /// `PF_TCPS_PROXY_SRC`, `PF_TCPS_PROXY_DST`: the filter opens the
    /// connection with the end that asked, and then with the other.
    pub(crate) const PROXY_FROM: u8 = 11;
    pub(crate) const PROXY_TO: u8 = 12;
}

/// `PF_WSCALE_FLAG`: the end sent a window scale, which may be 0; and
/// `PF_WSCALE_MASK`.
pub(crate) const SCALED: u8 = 0x80;
const SCALE: u8 = 0x0f;

/// `MAXACKWINDOW`: the largest window without a scale, and one packet.
const ACK_WINDOW: u32 = 0xffff + 1500;

/// One end of a connection (`struct pf_state_peer`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Peer {
    /// Whether it has been heard from. FreeBSD takes a `next` of 0 for that,
    /// which a connection's numbers also pass through: for that moment any
    /// number would do.
    pub(crate) heard: bool,
    /// The next it will send: the most it has sent.
    pub(crate) next: u32,
    /// The most it may send: what the other end acknowledged and its window.
    pub(crate) limit: u32,
    /// The largest window it offered, before scaling.
    pub(crate) window: u16,
    /// [`SCALED`] and its scale, or 0.
    pub(crate) scale: u8,
    /// [`level`].
    pub(crate) level: u8,
    /// What is added to its numbers on their way (`seqdiff`): 0 for nothing.
    /// Those here are its own.
    pub(crate) moved: u32,
    /// While the filter answers for the other end: the largest segment to ask
    /// for.
    pub(crate) size: u16,
}

impl Peer {
    /// The oldest it may send again: a window of the other end's back.
    pub(crate) fn oldest(&self, to: &Self) -> u32 {
        let scale = if self.scale != 0 && to.scale != 0 {
            to.scale & SCALE
        } else {
            0
        };
        self.next.wrapping_sub(u32::from(to.window) << scale)
    }
}

/// A segment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Segment {
    pub(crate) seq: u32,
    pub(crate) ack: u32,
    pub(crate) window: u16,
    pub(crate) flags: u8,
    /// Bytes of data.
    pub(crate) len: u32,
    /// Of a SYN: as [`Peer::scale`].
    pub(crate) scale: u8,
}

/// What a segment is to a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fit {
    /// It fits, and the connection lives on.
    In,
    /// It is near enough for a connection just begun, picked up midway, or
    /// just ended. It passes, and does not make the state last longer.
    Near,
    /// It does not belong: dropped.
    Out,
    /// Nor does this, from an end that is meeting the other: they disagree
    /// about where they are, and it is told so.
    Clash,
}

/// `SEQ_GEQ`.
pub(crate) fn at_or_after(a: u32, b: u32) -> bool {
    a.wrapping_sub(b).cast_signed() >= 0
}

/// `SEQ_GT`.
fn after(a: u32, b: u32) -> bool {
    a.wrapping_sub(b).cast_signed() > 0
}

impl Segment {
    fn has(&self, f: u8) -> bool {
        self.flags & f != 0
    }

    /// Its window without the scale, as `PF`'s first look at a SYN keeps it.
    fn unscaled(&self, scale: u8) -> u16 {
        let s = scale & SCALE;
        let w = (u32::from(self.window) + (1 << s) - 1) >> s;
        u16::try_from(w).unwrap_or(u16::MAX)
    }
}

/// The two ends after a connection's first packet: who sent it, and the
/// other (`pf_create_state`).
pub(crate) fn first(s: &Segment) -> (Peer, Peer) {
    let mut from = Peer {
        heard: true,
        next: s.seq,
        limit: s.seq.wrapping_add(s.len).wrapping_add(1),
        window: s.window.max(1),
        scale: 0,
        level: level::SYN_SENT,
        moved: 0,
        size: 0,
    };
    if s.has(SYN) {
        from.limit = from.limit.wrapping_add(1);
        from.scale = s.scale;
    }
    if from.scale & SCALE != 0 {
        let one = Segment {
            window: from.window,
            ..*s
        };
        from.window = one.unscaled(from.scale);
    }
    if s.has(FIN) {
        from.limit = from.limit.wrapping_add(1);
    }
    let to = Peer {
        limit: 1,
        window: 1,
        ..Peer::default()
    };
    (from, to)
}

/// `pf_tcp_track_full`: places `s`, sent by `from`, and moves both ends on.
pub(crate) fn full(from: &mut Peer, to: &mut Peer, s: &Segment) -> Fit {
    let mut window = s.window;
    // Scales count once both ends have said theirs, and never in a SYN.
    let (mut fs, mut ts) = if from.scale != 0 && to.scale != 0 && !s.has(SYN) {
        (from.scale & SCALE, to.scale & SCALE)
    } else {
        (0, 0)
    };
    let mut seq = s.seq;
    let mut end = seq.wrapping_add(s.len);
    let mut data_end;
    if !from.heard {
        from.heard = true;
        if s.has(SYN) {
            end = end.wrapping_add(1);
            if to.scale & SCALED != 0 {
                from.scale = s.scale;
                if from.scale & SCALED != 0 {
                    fs = from.scale & SCALE;
                    window = s.unscaled(fs);
                    ts = to.scale & SCALE;
                } else {
                    // This end does not scale, so neither does the other.
                    let w = u32::from(to.window) << (to.scale & SCALE);
                    to.window = u16::try_from(w).unwrap_or(u16::MAX);
                    // Should the SYN's answer be sent again.
                    to.scale = 0;
                }
            }
        }
        data_end = end;
        if s.has(FIN) {
            end = end.wrapping_add(1);
        }
        from.next = seq;
        from.level = from.level.max(level::SYN_SENT);
        // The limit may be from before anything was known of this end, or of
        // a connection picked up midway.
        let limit = end.wrapping_add((u32::from(to.window) << ts).max(1));
        if from.limit == 1 || at_or_after(limit, from.limit) {
            from.limit = limit;
        }
        from.window = from.window.max(window);
    } else {
        if s.has(SYN) {
            end = end.wrapping_add(1);
        }
        data_end = end;
        if s.has(FIN) {
            end = end.wrapping_add(1);
        }
    }

    // No acknowledgement to look at: none is there; it is a reset's empty
    // one; or the other end has not been heard from, and it is anything.
    let nothing = s.ack == 0 && s.flags & (ACK | RST) == ACK | RST;
    let ack = if !s.has(ACK) || nothing || to.level < level::SYN_SENT {
        to.next
    } else {
        s.ack
    };
    if seq == end {
        // No data: held to less.
        seq = from.next;
        data_end = seq;
        end = seq;
    }
    let skew = i64::from(to.next.wrapping_sub(ack).cast_signed());
    let back = from.next.wrapping_sub(u32::from(to.window) << ts);

    // A reset must be exactly in place, or in the window with an exact
    // acknowledgement: a guess in the window would end the connection.
    let off = s.seq.wrapping_sub(from.next).cast_signed();
    let reset_fits = !s.has(RST)
        || matches!(off, -1..=1)
        || (at_or_after(s.seq, back)
            && at_or_after(from.next.wrapping_add(1), s.seq)
            && skew == 0
            && s.flags & (ACK | RST) == ACK | RST);
    let fits = at_or_after(from.limit, data_end)
        && at_or_after(seq, back)
        && skew >= -i64::from(ACK_WINDOW)
        && skew <= i64::from(ACK_WINDOW) << fs
        && reset_fits;
    let loose = to.level < level::SYN_SENT
        || to.level >= level::FIN_WAIT_2
        || from.level >= level::FIN_WAIT_2;
    let near = loose
        && at_or_after(from.limit.wrapping_add(ACK_WINDOW), data_end)
        && at_or_after(seq, from.next.wrapping_sub(ACK_WINDOW));
    if !fits && !near {
        if from.level == level::SYN_SENT && to.level == level::SYN_SENT {
            // Two ends that disagree while they meet: this one starts anew.
            from.heard = false;
            from.next = 0;
            from.limit = 1;
            from.window = 1;
            return Fit::Clash;
        }
        return Fit::Out;
    }
    from.window = from.window.max(window);
    if after(end, from.next) {
        from.next = end;
    }
    let offered = u32::from(window) << fs;
    if at_or_after(ack.wrapping_add(offered), to.limit) {
        to.limit = ack.wrapping_add(offered.max(1));
    }
    if fits {
        advance(from, to, s);
        return Fit::In;
    }
    if s.has(FIN) {
        from.level = from.level.max(level::CLOSING);
    }
    if s.has(RST) {
        from.level = level::TIME_WAIT;
        to.level = level::TIME_WAIT;
    }
    Fit::Near
}

/// What a segment that fits says of how far both ends are.
fn advance(from: &mut Peer, to: &mut Peer, s: &Segment) {
    if s.has(SYN) {
        from.level = from.level.max(level::SYN_SENT);
    }
    if s.has(FIN) {
        from.level = from.level.max(level::CLOSING);
    }
    if s.has(ACK) {
        match to.level {
            level::SYN_SENT => to.level = level::ESTABLISHED,
            level::CLOSING => to.level = level::FIN_WAIT_2,
            _ => {}
        }
    }
    if s.has(RST) {
        from.level = level::TIME_WAIT;
        to.level = level::TIME_WAIT;
    }
}

/// `pf_tcp_track_sloppy`: goes by the flags alone, for a filter that sees one
/// direction only.
pub(crate) fn sloppy(from: &mut Peer, to: &mut Peer, s: &Segment) {
    if s.has(SYN) {
        from.level = from.level.max(level::SYN_SENT);
    }
    if s.has(FIN) {
        from.level = from.level.max(level::CLOSING);
    }
    if s.has(ACK) {
        if to.level == level::SYN_SENT {
            to.level = level::ESTABLISHED;
        } else if to.level == level::CLOSING {
            to.level = level::FIN_WAIT_2;
        } else if from.level == level::SYN_SENT && to.level < level::SYN_SENT {
            // The answer to the SYN went another way.
            from.level = level::ESTABLISHED;
            to.level = level::ESTABLISHED;
        } else if from.level == level::CLOSING && to.level == level::ESTABLISHED && !to.heard {
            // And so did the other end's close.
            to.level = level::CLOSING;
        }
    }
    if s.has(RST) {
        from.level = level::TIME_WAIT;
        to.level = level::TIME_WAIT;
    }
}

/// How long a connection with its ends at these levels is remembered.
pub(crate) fn timeout(a: &Peer, b: &Peer) -> Timeout {
    let (low, high) = (a.level.min(b.level), a.level.max(b.level));
    if low >= level::FIN_WAIT_2 {
        Timeout::TcpClosed
    } else if low >= level::CLOSING {
        Timeout::TcpFinWait
    } else if low < level::ESTABLISHED {
        Timeout::TcpOpening
    } else if high >= level::CLOSING {
        Timeout::TcpClosing
    } else {
        Timeout::TcpEstablished
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    const fn seg(seq: u32, ack: u32, flags: u8, len: u32) -> Segment {
        Segment {
            seq,
            ack,
            window: 1000,
            flags,
            len,
            scale: 0,
        }
    }

    /// A connection from `a` to `b`, open, with nothing sent yet.
    fn open(a: u32, b: u32) -> (Peer, Peer) {
        let (mut x, mut y) = first(&seg(a, 0, SYN, 0));
        assert_eq!(
            full(&mut y, &mut x, &seg(b, a.wrapping_add(1), SYN | ACK, 0)),
            Fit::In
        );
        let (a, b) = (a.wrapping_add(1), b.wrapping_add(1));
        assert_eq!(full(&mut x, &mut y, &seg(a, b, ACK, 0)), Fit::In);
        assert_eq!((x.level, y.level), (level::ESTABLISHED, level::ESTABLISHED));
        assert_eq!(timeout(&x, &y), Timeout::TcpEstablished);
        (x, y)
    }

    #[test]
    fn a_connection_opens_and_closes() {
        // At the end of the sequence numbers too.
        for (a, b) in [(100, 9000), (u32::MAX - 3, u32::MAX)] {
            let (mut x, mut y) = open(a, b);
            let (a, b) = (a.wrapping_add(1), b.wrapping_add(1));
            assert_eq!(full(&mut x, &mut y, &seg(a, b, ACK, 500)), Fit::In);
            let a = a.wrapping_add(500);
            assert_eq!(full(&mut y, &mut x, &seg(b, a, ACK, 0)), Fit::In);
            assert_eq!(full(&mut x, &mut y, &seg(a, b, FIN | ACK, 0)), Fit::In);
            assert_eq!(timeout(&x, &y), Timeout::TcpClosing);
            let a = a.wrapping_add(1);
            assert_eq!(full(&mut y, &mut x, &seg(b, a, FIN | ACK, 0)), Fit::In);
            assert_eq!(timeout(&x, &y), Timeout::TcpFinWait);
            assert_eq!(
                full(&mut x, &mut y, &seg(a, b.wrapping_add(1), ACK, 0)),
                Fit::In
            );
            assert_eq!(timeout(&x, &y), Timeout::TcpClosed);
        }
    }

    #[test]
    fn what_is_out_of_the_window_is_out() {
        let (x, y) = open(100, 9000);
        let ask = |s: Segment| full(&mut x.clone(), &mut y.clone(), &s);
        // Data past what the other end can take, and from long ago.
        assert_eq!(ask(seg(101, 9001, ACK, 1000)), Fit::In);
        assert_eq!(ask(seg(101, 9001, ACK, 1001)), Fit::Out);
        assert_eq!(ask(seg(5000, 9001, ACK, 10)), Fit::Out);
        assert_eq!(ask(seg(101u32.wrapping_sub(2000), 9001, ACK, 10)), Fit::Out);
        // An acknowledgement of what was never sent.
        assert_eq!(ask(seg(101, 9001 + ACK_WINDOW + 1, ACK, 10)), Fit::Out);
        // A blind reset in the window; one in place; one with the right
        // acknowledgement.
        assert_eq!(ask(seg(600, 0, RST, 0)), Fit::Out);
        assert_eq!(ask(seg(101, 0, RST, 0)), Fit::In);
        assert_eq!(ask(seg(50, 9001, RST | ACK, 0)), Fit::In);
        assert_eq!(ask(seg(50, 9000, RST | ACK, 0)), Fit::Out);
    }

    #[test]
    fn windows_are_scaled_when_both_ends_do() {
        let big = |seq, ack, flags, len, scale| Segment {
            window: 0xffff,
            scale,
            ..seg(seq, ack, flags, len)
        };
        for (theirs, room) in [(SCALED | 7, 0xffff << 7), (0, 0xffff)] {
            let (mut x, mut y) = first(&big(0, 0, SYN, 0, SCALED | 3));
            assert_eq!(
                full(&mut y, &mut x, &big(50, 1, SYN | ACK, 0, theirs)),
                Fit::In
            );
            assert_eq!(full(&mut x, &mut y, &big(1, 51, ACK, 0, 0)), Fit::In);
            assert_eq!(full(&mut y, &mut x, &big(51, 1, ACK, 0, 0)), Fit::In);
            let ask = |len| full(&mut x.clone(), &mut y.clone(), &big(1, 51, ACK, len, 0));
            assert_eq!((ask(room), ask(room + 1)), (Fit::In, Fit::Out), "{theirs}");
        }
    }

    /// Two ends that really talk, through a network that loses, repeats and
    /// disorders: nothing they send is ever out of place. And what is far
    /// from where they are always is.
    #[test]
    fn what_real_ends_send_always_fits() {
        #[derive(Clone, Copy)]
        struct End {
            sent: u32,
            acked: u32,
            got: u32,
        }
        let mut r = 1u32;
        let mut pick = |n: u32| {
            r = r.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (r >> 16) % n
        };
        let (mut sent, mut late) = (0, 0);
        for round in 0..200u32 {
            let (a, b) = (
                round.wrapping_mul(0x0100_0193),
                0u32.wrapping_sub(round * 7),
            );
            let (x, y) = open(a, b);
            let mut peers = [x, y];
            let (a, b) = (a.wrapping_add(1), b.wrapping_add(1));
            let mut ends = [
                End {
                    sent: a,
                    acked: a,
                    got: b,
                },
                End {
                    sent: b,
                    acked: b,
                    got: a,
                },
            ];
            // What is on the way: who sent it, and the segment.
            let mut wire: Vec<(usize, Segment)> = Vec::new();
            for _ in 0..200 {
                let i = pick(2) as usize;
                if pick(2) == 0 || wire.is_empty() {
                    let e = &mut ends[i];
                    let room = 1000 - e.sent.wrapping_sub(e.acked);
                    let len = pick(room.min(300) + 1);
                    wire.push((i, seg(e.sent, e.got, ACK, len)));
                    e.sent = e.sent.wrapping_add(len);
                    if pick(4) == 0 {
                        // Everything not acknowledged, again.
                        let len = e.sent.wrapping_sub(e.acked);
                        wire.push((i, seg(e.acked, e.got, ACK, len)));
                    }
                    continue;
                }
                let at = pick(u32::try_from(wire.len()).unwrap()) as usize;
                let (i, s) = wire.swap_remove(at);
                let (l, r) = peers.split_at_mut(1);
                let (from, to) = if i == 0 {
                    (&mut l[0], &mut r[0])
                } else {
                    (&mut r[0], &mut l[0])
                };
                // Forged first: a window and more off its place either way.
                for off in [0x10_0000u32, 0u32.wrapping_sub(0x10_0000)] {
                    let f = Segment {
                        seq: s.seq.wrapping_add(off),
                        len: 10,
                        ..s
                    };
                    assert_eq!(full(&mut from.clone(), &mut to.clone(), &f), Fit::Out);
                }
                sent += 1;
                if full(from, to, &s) == Fit::Out {
                    // Held up for longer than a window: only what begins
                    // with data the other end has already may be lost so.
                    assert!(after(ends[1 - i].got, s.seq), "{s:?} {from:?} {to:?}");
                    late += 1;
                    continue;
                }
                if pick(5) == 0 {
                    // Lost behind the filter.
                    continue;
                }
                let o = &mut ends[1 - i];
                let end = s.seq.wrapping_add(s.len);
                if at_or_after(o.got, s.seq) && after(end, o.got) {
                    o.got = end;
                }
                if after(s.ack, o.acked) {
                    o.acked = s.ack;
                }
            }
        }
        // And those are few.
        assert!(sent > 10_000 && late * 10 < sent, "{late} of {sent}");
    }

    #[test]
    fn sloppy_goes_by_flags() {
        let (mut x, mut y) = first(&seg(1, 0, SYN, 0));
        // Only this side is ever seen.
        sloppy(&mut x, &mut y, &seg(77, 5, ACK, 0));
        assert_eq!(timeout(&x, &y), Timeout::TcpEstablished);
        sloppy(&mut x, &mut y, &seg(99, 5, FIN | ACK, 0));
        assert_eq!(timeout(&x, &y), Timeout::TcpFinWait);
        sloppy(&mut x, &mut y, &seg(5, 5, RST, 0));
        assert_eq!(timeout(&x, &y), Timeout::TcpClosed);
    }
}
