// SPDX-License-Identifier: BSD-2-Clause
//! What a network driver's once-a-second tick decides (`rge_tick`, `igc_if_timer`): the transmit
//! watchdog's countdown (`sc_watchdog`), a receive ring that has frames
//! waiting with nothing taking them, and a controller that no longer
//! answers.
//!
//! - The watchdog arms when a frame is queued on an idle ring, rearms
//!   whenever a completion is reaped with frames still out, and disarms
//!   when the ring empties. A tick that finds it armed counts it down; at
//!   zero, [`TX_TIMEOUT_TICKS`] seconds have passed with frames on the
//!   controller and none completed, and the driver reinitializes the
//!   chip (`rge_init_locked`).
//! - A returned receive descriptor that two ticks in a row find at the
//!   head of the ring, with no frame taken in between, waited a second
//!   for an interrupt that never came.
//! - An interface taken down stops its chip, and one brought up again starts
//!   it afresh ([`UpDown`]), so the link is negotiated and reported again.
//! - Register reads of all ones mean the device has left the bus (a PCIe
//!   link down, a surprise removal): the registers never read so.
//!
//! Behavior reference: sys/dev/rge/if_rge.c (`rge_tick`, `rge_txeof`,
//! `rge_tx_task`). Shared by `rge` and `igc`.

#![no_std]
#![forbid(unsafe_code)]

use core::sync::atomic::{AtomicBool, Ordering};

/// Ticks (seconds) without a transmit completion before the watchdog
/// fires: `rge_txeof`'s and `rge_tx_task`'s `sc_watchdog = 5`.
pub const TX_TIMEOUT_TICKS: u8 = 5;

/// What the watchdog prints when it fires, after the device name
/// (`RGE_PRINT_ERROR(sc, "TX timeout (watchdog)\n")`).
pub const MSG_TX_TIMEOUT: &str = "[ERR] TX timeout (watchdog)";
/// What a system error interrupt prints before the reinitialization.
pub const MSG_SYSTEM_ERR: &str = "[ERR] system error, reinitializing";
/// What a receive stall prints (with the count so far).
pub const MSG_RX_STALL: &str = "[ERR] RX stall: frames waiting with no interrupt";
/// What a device that left the bus prints, once.
pub const MSG_GONE: &str = "[ERR] device not responding (registers read all ones), stopped";
/// What a failed reinitialization prints.
pub const MSG_INIT_FAILED: &str = "[ERR] reinitialization failed";

/// The transmit watchdog (`sc_watchdog`): seconds left before a stalled
/// transmitter is declared, or 0 when nothing is out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TxWatchdog {
    timer: u8,
}

impl TxWatchdog {
    /// A frame was handed to the controller: the countdown starts unless
    /// it runs already, so a stream of new frames cannot hold off a
    /// stalled ring.
    pub fn queued(&mut self) {
        if self.timer == 0 {
            self.timer = TX_TIMEOUT_TICKS;
        }
    }

    /// Completions were reaped (`progress`: at least one frame), and
    /// `pending` frames remain on the controller (`rge_txeof`'s end).
    pub fn reaped(&mut self, progress: bool, pending: bool) {
        if !pending {
            self.timer = 0;
        } else if progress {
            self.timer = TX_TIMEOUT_TICKS;
        }
    }

    /// One second passed (`rge_tick`); whether the watchdog fired. It
    /// disarms when it fires.
    pub fn tick(&mut self) -> bool {
        if self.timer == 0 {
            return false;
        }
        self.timer -= 1;
        self.timer == 0
    }

    /// Disarms (`rge_stop_locked`).
    pub fn clear(&mut self) {
        self.timer = 0;
    }

    /// Whether frames are out and the countdown runs.
    #[must_use]
    pub fn armed(&self) -> bool {
        self.timer != 0
    }
}

/// The receive stall check: the head of the ring and the frames taken
/// so far, as the last tick saw them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RxWatch {
    last: Option<(usize, u64)>,
    stalls: u64,
}

impl RxWatch {
    /// One second passed: `waiting` is the head descriptor if the
    /// controller has returned it, `taken` the descriptors taken so far.
    /// Some(the stall count) if it is the same returned descriptor as at
    /// the last tick, with nothing taken since.
    pub fn check(&mut self, waiting: Option<usize>, taken: u64) -> Option<u64> {
        let now = waiting.map(|d| (d, taken));
        let stalled = now.is_some() && now == self.last;
        self.last = now;
        if !stalled {
            return None;
        }
        // Taken now (by the caller), so the next tick starts afresh.
        self.last = None;
        self.stalls += 1;
        Some(self.stalls)
    }

    /// Forgets the last tick's view (the rings were reset).
    pub fn clear(&mut self) {
        self.last = None;
    }
}

/// What `ifconfig down` and `up` ask of the chip (the drivers' `SIOCSIFFLAGS`: `rge_stop_locked`
/// with `IFF_UP` gone, `rge_init_locked` with it back unless the chip runs).
///
/// The flags change under the interfaces' lock, where nothing may sleep, so [`UpDown::set`]
/// records it there and the driver's tick thread acts. A down and an up in quick succession
/// still stop and start the chip: what reads the link's reports (`dhclient` leaves with the
/// down, `devd` starts it again with the link) must get one.
///
/// The chip runs from attach, before the interface is first up, where FreeBSD's waits for that:
/// the first up then finds the link negotiated, and starts nothing.
#[derive(Debug)]
pub struct UpDown {
    up: AtomicBool,
    /// It went down since the thread last looked.
    dropped: AtomicBool,
    /// Suspended: the chip stays off whatever the interface is.
    asleep: AtomicBool,
}

impl Default for UpDown {
    fn default() -> Self {
        Self::new()
    }
}

impl UpDown {
    /// For a chip running since attach.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            up: AtomicBool::new(true),
            dropped: AtomicBool::new(false),
            asleep: AtomicBool::new(false),
        }
    }

    /// The interface's flags changed, `up` if it is up by them. Whether the thread is to be
    /// woken.
    pub fn set(&self, up: bool) -> bool {
        let was = self.up.swap(up, Ordering::AcqRel);
        if was && !up {
            self.dropped.store(true, Ordering::Release);
        }
        was != up
    }

    /// Whether the thread has something to do, `off` if the chip is stopped for a down
    /// interface. The link is not to be believed meanwhile: it is about to go.
    #[must_use]
    pub fn pending(&self, off: bool) -> bool {
        !self.asleep.load(Ordering::Acquire)
            && (self.dropped.load(Ordering::Acquire) || off && self.up.load(Ordering::Acquire))
    }

    /// Whether the chip is to be stopped; asked once per down.
    pub fn take_stop(&self) -> bool {
        self.dropped.swap(false, Ordering::AcqRel)
    }

    /// Whether a chip that is `off` is to be started again.
    #[must_use]
    pub fn start(&self, off: bool) -> bool {
        off && self.up.load(Ordering::Acquire) && !self.asleep.load(Ordering::Acquire)
    }

    /// The device is being suspended: the caller stops the chip, and nothing starts it before
    /// [`UpDown::wake`].
    pub fn sleep(&self) {
        self.asleep.store(true, Ordering::Release);
    }

    /// Whether it is suspended.
    pub fn asleep(&self) -> bool {
        self.asleep.load(Ordering::Acquire)
    }

    /// The device resumes: a chip whose interface is up is to be started ([`UpDown::start`]).
    pub fn wake(&self) {
        self.asleep.store(false, Ordering::Release);
    }
}

/// Whether the `n`th occurrence of something is reported: the 1st, 2nd,
/// 4th, 8th, ..., so a recurring fault is seen without flooding.
#[must_use]
pub const fn report(n: u64) -> bool {
    n.is_power_of_two()
}

/// Whether a 32-bit register read came from the device: one that has
/// left the bus completes reads with all ones.
#[must_use]
pub const fn responding(v: u32) -> bool {
    v != u32::MAX
}

#[cfg(test)]
mod tests {
    use super::UpDown;

    /// What the thread does, from a chip that is `off` or not: (stopped, started, off after).
    fn act(u: &UpDown, off: bool) -> (bool, bool, bool) {
        let stop = u.take_stop() && !off;
        let off = off || stop;
        let start = u.start(off);
        (stop, start, off && !start)
    }

    #[test]
    fn the_first_up_leaves_a_running_chip_alone() {
        let u = UpDown::new();
        assert!(!u.set(true));
        assert!(!u.pending(false));
        assert_eq!(act(&u, false), (false, false, false));
    }

    #[test]
    fn down_stops_and_up_starts() {
        let u = UpDown::new();
        assert!(u.set(false));
        assert!(u.pending(false));
        assert_eq!(act(&u, false), (true, false, true));
        // Nothing more to do while it stays down: the thread sleeps.
        assert!(!u.set(false));
        assert!(!u.pending(true));
        assert!(u.set(true));
        assert!(u.pending(true));
        assert_eq!(act(&u, true), (false, true, false));
        assert!(!u.pending(false));
    }

    #[test]
    fn a_down_and_up_the_thread_missed_still_restart_the_chip() {
        let u = UpDown::new();
        u.set(false);
        u.set(true);
        assert!(u.pending(false));
        assert_eq!(act(&u, false), (true, true, false));
        assert!(!u.pending(false));
    }

    #[test]
    fn an_up_and_down_the_thread_missed_leave_it_stopped() {
        let u = UpDown::new();
        u.set(false);
        assert_eq!(act(&u, false), (true, false, true));
        u.set(true);
        u.set(false);
        assert_eq!(act(&u, true), (false, false, true));
        assert!(!u.pending(true));
    }

    #[test]
    fn a_suspended_chip_starts_only_once_awake_and_up() {
        let u = UpDown::new();
        u.sleep();
        // Stopped for the suspend, it stays so through a down and an up.
        assert!(!u.pending(true));
        u.set(false);
        u.set(true);
        assert!(!u.pending(true));
        assert!(!u.start(true));
        u.wake();
        assert!(u.pending(true));
        assert_eq!(act(&u, true), (false, true, false));
        // Down when it resumes, it stays off.
        u.sleep();
        u.set(false);
        u.wake();
        assert_eq!(act(&u, true), (false, false, true));
    }

    #[test]
    fn a_chip_that_left_the_bus_keeps_no_one_awake() {
        // It is never "off", and the down is asked about once.
        let u = UpDown::new();
        u.set(false);
        assert!(u.take_stop());
        assert!(!u.pending(false));
        u.set(true);
        assert!(!u.pending(false));
    }
}
