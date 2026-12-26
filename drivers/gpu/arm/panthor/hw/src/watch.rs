// SPDX-License-Identifier: BSD-2-Clause
//! How long a queue's jobs may run (07 §7.10.3). A stream may loop for ever: a branch counts as
//! progress to the firmware, whose own timeout then never comes.

/// How long a queue with jobs in flight may go without finishing one.
pub const LIMIT_NS: u64 = 5_000_000_000;

/// A queue's clock: it starts with the first job in flight and again with each one that finishes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Watch {
    done: u64,
    since: u64,
}

/// What [`Watch::look`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// No job is in flight.
    Idle,
    /// One is, and has until this time.
    Until(u64),
    /// None finished within the limit.
    Overdue,
}

impl Watch {
    /// The queue at time `now`, with `done` of the `issued` jobs finished. A job that finished
    /// since the last look counts from now, so a look that comes late gives more time, not less.
    pub fn look(&mut self, done: u64, issued: u64, now: u64) -> Look {
        let idle = done >= issued;
        if idle || done != self.done {
            self.done = done;
            self.since = now;
        }
        let until = self.since.saturating_add(LIMIT_NS);
        if idle {
            Look::Idle
        } else if now >= until {
            Look::Overdue
        } else {
            Look::Until(until)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LIMIT_NS, Look, Watch};

    #[test]
    fn an_endless_job_is_overdue_after_the_limit() {
        let mut w = Watch::default();
        // The look before the submission: the queue was idle until now.
        assert_eq!(w.look(0, 0, 100), Look::Idle);
        assert_eq!(w.look(0, 1, 100), Look::Until(100 + LIMIT_NS));
        assert_eq!(w.look(0, 1, 99 + LIMIT_NS), Look::Until(100 + LIMIT_NS));
        assert_eq!(w.look(0, 1, 100 + LIMIT_NS), Look::Overdue);
    }

    #[test]
    fn time_spent_idle_does_not_count() {
        let mut w = Watch::default();
        assert_eq!(w.look(0, 0, 0), Look::Idle);
        let late = 50 * LIMIT_NS;
        assert_eq!(w.look(0, 0, late), Look::Idle);
        assert_eq!(w.look(0, 1, late + 1), Look::Until(late + LIMIT_NS));
    }

    #[test]
    fn a_finished_job_starts_the_clock_again() {
        let mut w = Watch::default();
        w.look(0, 0, 0);
        // Always two in flight, one finishing just in time: never overdue.
        let mut now = 0;
        for done in 0..100 {
            now += LIMIT_NS - 1;
            assert_eq!(w.look(done + 1, done + 3, now), Look::Until(now + LIMIT_NS));
        }
        // More submitted behind one that does not end changes nothing.
        assert_eq!(w.look(100, 200, now + LIMIT_NS), Look::Overdue);
    }

    #[test]
    fn a_job_that_finished_at_the_last_moment_is_not_overdue() {
        let mut w = Watch::default();
        w.look(0, 0, 0);
        assert_eq!(w.look(1, 1, 3 * LIMIT_NS), Look::Idle);
        assert_eq!(w.look(1, 2, 3 * LIMIT_NS), Look::Until(4 * LIMIT_NS));
    }
}
