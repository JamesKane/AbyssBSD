// SPDX-License-Identifier: BSD-2-Clause
//! How long a queue's jobs may run (07 §7.10.3). A stream may loop for ever: a branch counts as
//! progress to the firmware, whose own timeout then never comes.

/// How long a queue with jobs in flight may go without finishing one.
pub const LIMIT_NS: u64 = 5_000_000_000;

/// How often the queues are looked at while a job is in flight. A group kept from running until
/// just before a look has the limit less this for itself.
pub const LOOK_NS: u64 = 1_000_000_000;

/// How many groups' streams the GPU runs at once, whatever the number of slots. Measured on the
/// Immortalis-G720: beside three endless streams a group of a lower priority goes on as if alone,
/// and beside four it does not run at all.
const AT_ONCE: usize = 4;

/// A resident group with a job in flight, by what it is chosen to run by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rank {
    /// Its priority as the program gave it, 0 to 3.
    pub user: u8,
    /// Its CSG priority, which no other resident group has.
    pub csg: u8,
}

/// Whether the group `me` may be kept from running by the groups in flight, `all`: by any of a
/// higher priority, which the shader cores go to first, or by as many before it as run at once.
/// Its jobs cannot be blamed for taking long then.
#[must_use]
pub fn held_back(me: Rank, all: &[Rank]) -> bool {
    all.iter().any(|o| o.user > me.user) || all.iter().filter(|o| o.csg > me.csg).count() >= AT_ONCE
}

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
    /// While the queue's group is [`held_back`] its time does not run.
    pub fn look(&mut self, done: u64, issued: u64, held: bool, now: u64) -> Look {
        let idle = done >= issued;
        if idle || held || done != self.done {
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
    use super::{LIMIT_NS, Look, Rank, Watch, held_back};

    #[test]
    fn an_endless_job_is_overdue_after_the_limit() {
        let mut w = Watch::default();
        // The look before the submission: the queue was idle until now.
        assert_eq!(w.look(0, 0, false, 100), Look::Idle);
        assert_eq!(w.look(0, 1, false, 100), Look::Until(100 + LIMIT_NS));
        assert_eq!(
            w.look(0, 1, false, 99 + LIMIT_NS),
            Look::Until(100 + LIMIT_NS)
        );
        assert_eq!(w.look(0, 1, false, 100 + LIMIT_NS), Look::Overdue);
    }

    #[test]
    fn time_spent_idle_does_not_count() {
        let mut w = Watch::default();
        assert_eq!(w.look(0, 0, false, 0), Look::Idle);
        let late = 50 * LIMIT_NS;
        assert_eq!(w.look(0, 0, false, late), Look::Idle);
        assert_eq!(w.look(0, 1, false, late + 1), Look::Until(late + LIMIT_NS));
    }

    #[test]
    fn a_finished_job_starts_the_clock_again() {
        let mut w = Watch::default();
        w.look(0, 0, false, 0);
        // Always two in flight, one finishing just in time: never overdue.
        let mut now = 0;
        for done in 0..100 {
            now += LIMIT_NS - 1;
            assert_eq!(
                w.look(done + 1, done + 3, false, now),
                Look::Until(now + LIMIT_NS)
            );
        }
        // More submitted behind one that does not end changes nothing.
        assert_eq!(w.look(100, 200, false, now + LIMIT_NS), Look::Overdue);
    }

    #[test]
    fn a_job_that_finished_at_the_last_moment_is_not_overdue() {
        let mut w = Watch::default();
        w.look(0, 0, false, 0);
        assert_eq!(w.look(1, 1, false, 3 * LIMIT_NS), Look::Idle);
        assert_eq!(w.look(1, 2, false, 3 * LIMIT_NS), Look::Until(4 * LIMIT_NS));
    }

    #[test]
    fn a_queue_held_back_has_the_whole_limit_once_it_can_run() {
        let mut w = Watch::default();
        w.look(0, 0, false, 0);
        let free = 7 * LIMIT_NS;
        assert_eq!(w.look(0, 1, true, free), Look::Until(free + LIMIT_NS));
        assert_eq!(
            w.look(0, 1, false, free + LIMIT_NS - 1),
            Look::Until(free + LIMIT_NS)
        );
        assert_eq!(w.look(0, 1, false, free + LIMIT_NS), Look::Overdue);
    }

    #[test]
    fn four_groups_run_and_the_rest_are_held_back() {
        let at = |csg| Rank { user: 1, csg };
        let all = [at(7), at(6), at(5), at(4), at(3), at(2)];
        let held: std::vec::Vec<bool> = all.iter().map(|&g| held_back(g, &all)).collect();
        assert_eq!(held, [false, false, false, false, true, true]);
    }

    #[test]
    fn one_group_of_a_higher_priority_holds_a_lower_one_back() {
        let (low, medium) = (Rank { user: 0, csg: 3 }, Rank { user: 1, csg: 7 });
        assert!(held_back(low, &[low, medium]));
        assert!(!held_back(medium, &[low, medium]));
        assert!(!held_back(low, &[low]));
    }
}
