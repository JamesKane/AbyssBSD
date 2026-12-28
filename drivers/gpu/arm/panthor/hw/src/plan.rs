// SPDX-License-Identifier: BSD-2-Clause
//! Which groups are on the firmware, and in what order it prefers them (07 §7.6.3).
//!
//! The firmware runs the groups on its slots by their CSG priority, and only the first few at
//! once ([`crate::watch`]). So groups take turns by the order changing on a tick: the group that
//! led its userspace priority goes behind its equals, and one without a slot takes that of the
//! last. By that alone a lower priority gets nothing while enough of a higher one always have
//! work, so one that has waited for [`STARVED_NS`] leads for a tick, at most once in that time.

use alloc::vec::Vec;

/// A turn (07 §7.6.2).
pub const TICK_NS: u64 = 10_000_000;

/// How long a group may wait for a turn before it is given one ahead of higher priorities, and
/// how often that happens: a tenth of the time at most goes to it.
pub const STARVED_NS: u64 = 100_000_000;

/// The userspace priority no group is put ahead of.
const REALTIME: u8 = 3;

/// The highest CSG priority.
const HIGHEST: u8 = 15;

/// A group to choose from: one with work, or one that is on a slot.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Its priority as the program gave it, 0 to 3.
    pub user: u8,
    /// Its CSG priority, if it is on a slot.
    pub csg: Option<u8>,
    /// Its address space, whatever tells them apart.
    pub space: (u64, u32),
    /// It has work in flight.
    pub busy: bool,
    /// When it last could run, or got work after it had none.
    pub ran: u64,
}

/// What there is to give out.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// CSG slots.
    pub slots: usize,
    /// MMU slots for groups.
    pub spaces: usize,
}

/// What [`plan`] chose.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    /// The groups for the slots, by their index, the most preferred first.
    pub order: Vec<usize>,
    /// The first was put ahead of higher priorities.
    pub ahead: bool,
}

/// Chooses at time `now`. A `full` tick ends a turn; another only finds room for new work and
/// puts the priorities in order. `due` says that a starved group may be put ahead.
#[must_use]
pub fn plan(all: &[Entry], room: Room, now: u64, full: bool, due: bool) -> Plan {
    // Every group in the order it is preferred in: idle ones that are on a slot come first among
    // their equals, so that work which comes now and then does not wait for a tick.
    let mut wanted: Vec<usize> = Vec::with_capacity(all.len());
    for user in (0..=REALTIME).rev() {
        let of = |f: &dyn Fn(&Entry) -> bool| -> Vec<usize> {
            (0..all.len())
                .filter(|&i| all[i].user.min(REALTIME) == user && f(&all[i]))
                .collect()
        };
        let by_csg = |v: &mut Vec<usize>| v.sort_by_key(|&i| core::cmp::Reverse(all[i].csg));
        let mut idle = of(&|e| e.csg.is_some() && !e.busy);
        by_csg(&mut idle);
        let mut on = of(&|e| e.csg.is_some() && e.busy);
        by_csg(&mut on);
        let mut off = of(&|e| e.csg.is_none() && e.busy);
        off.sort_by_key(|&i| all[i].ran);
        let led = (full && !on.is_empty()).then(|| on.remove(0));
        wanted.extend(idle);
        wanted.extend(on);
        wanted.extend(off);
        wanted.extend(led);
    }
    let starved = wanted
        .iter()
        .copied()
        .filter(|&i| {
            all[i].busy
                && all[i].user < REALTIME
                && now.saturating_sub(all[i].ran) >= STARVED_NS
                && all.iter().any(|o| o.busy && o.user > all[i].user)
        })
        .min_by_key(|&i| all[i].ran)
        .filter(|_| due);
    if let Some(i) = starved {
        wanted.retain(|&k| k != i);
        let at = wanted.iter().take_while(|&&k| all[k].user >= REALTIME);
        wanted.insert(at.count(), i);
    }
    // Those with work first; the idle ones keep a slot while nobody needs it.
    let mut chosen = alloc::vec![false; all.len()];
    let mut spaces: Vec<(u64, u32)> = Vec::new();
    let mut left = room.slots;
    for busy in [true, false] {
        for &i in wanted.iter().filter(|&&i| all[i].busy == busy) {
            let new = !spaces.contains(&all[i].space);
            if left == 0 || new && spaces.len() >= room.spaces {
                continue;
            }
            if new {
                spaces.push(all[i].space);
            }
            left -= 1;
            chosen[i] = true;
        }
    }
    wanted.retain(|&i| chosen[i]);
    let ahead = starved.is_some_and(|i| chosen[i]);
    Plan {
        order: wanted,
        ahead,
    }
}

/// The CSG priorities for the `n` groups of a plan, in its order: distinct, falling, and none of
/// `kept`, which has a bit for each that a group outside the plan still holds.
pub fn priorities(kept: u16, n: usize) -> impl Iterator<Item = u8> {
    (0..=HIGHEST)
        .rev()
        .filter(move |&p| kept & 1 << p == 0)
        .take(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::{Rank, held_back};
    use std::collections::BTreeMap;
    use std::vec;

    const SKY1: Room = Room {
        slots: 8,
        spaces: 7,
    };

    fn entry(user: u8, csg: Option<u8>, space: u32) -> Entry {
        Entry {
            user,
            csg,
            space: (0, space),
            busy: true,
            ran: 0,
        }
    }

    /// Runs groups that always have work for `ticks` ticks: the ticks each could run in.
    fn play(users: &[(u8, u32)], room: Room, ticks: u64) -> Vec<u64> {
        let mut all: Vec<Entry> = users.iter().map(|&(u, s)| entry(u, None, s)).collect();
        let mut turns = vec![0; all.len()];
        let mut last_ahead = 0;
        for t in 1..=ticks {
            let now = t * TICK_NS;
            let running: Vec<Rank> = (all.iter())
                .filter_map(|e| e.csg.map(|csg| Rank { user: e.user, csg }))
                .collect();
            for (e, n) in all.iter_mut().zip(&mut turns) {
                let Some(csg) = e.csg else { continue };
                if !held_back(Rank { user: e.user, csg }, &running) {
                    e.ran = now;
                    *n += 1;
                }
            }
            let p = plan(&all, room, now, true, now - last_ahead >= STARVED_NS);
            if p.ahead {
                last_ahead = now;
            }
            assert!(p.order.len() <= room.slots);
            let mut spaces: Vec<_> = p.order.iter().map(|&i| all[i].space).collect();
            spaces.sort_unstable();
            spaces.dedup();
            assert!(spaces.len() <= room.spaces);
            let given: BTreeMap<usize, u8> =
                p.order.iter().copied().zip(priorities(0, 16)).collect();
            for (i, e) in all.iter_mut().enumerate() {
                e.csg = given.get(&i).copied();
            }
        }
        turns
    }

    #[test]
    fn equals_share_whether_or_not_they_fit() {
        for n in [2, 5, 6, 8, 12, 30] {
            let users: Vec<(u8, u32)> = (0..n).map(|i| (1, i)).collect();
            let turns = play(&users, SKY1, 3000);
            let (least, most) = (turns.iter().min().unwrap(), turns.iter().max().unwrap());
            assert!(
                *least > 0 && most - least <= most / 10 + 2,
                "{n}: {turns:?}"
            );
        }
    }

    #[test]
    fn a_low_priority_gets_a_tenth_and_no_more() {
        // Eight medium ones hold every slot; one low one waits.
        let mut users: Vec<(u8, u32)> = (0..8).map(|i| (1, i)).collect();
        users.push((0, 100));
        let turns = play(&users, SKY1, 1000);
        assert!((80..=100).contains(&turns[8]), "{turns:?}");
        // Several of them share that tenth.
        users.extend([(0, 101), (0, 102)]);
        let turns = play(&users, SKY1, 3000);
        assert!(turns[8..].iter().sum::<u64>() <= 300, "{turns:?}");
        assert!(turns[8..].iter().all(|&n| n >= 60), "{turns:?}");
    }

    #[test]
    fn nobody_goes_ahead_of_realtime() {
        let mut all = vec![
            entry(3, Some(15), 1),
            entry(1, Some(14), 2),
            entry(0, None, 3),
        ];
        for e in &mut all[..2] {
            e.ran = STARVED_NS;
        }
        let p = plan(&all, SKY1, STARVED_NS, true, true);
        assert_eq!((p.order, p.ahead), (vec![0, 2, 1], true));
        // Nor when it is not due yet.
        let p = plan(&all, SKY1, STARVED_NS, true, false);
        assert_eq!((p.order, p.ahead), (vec![0, 1, 2], false));
    }

    #[test]
    fn a_tick_in_between_moves_nobody_of_the_same_priority() {
        let one = Room {
            slots: 2,
            spaces: 7,
        };
        let mut all = vec![
            entry(1, Some(7), 1),
            entry(1, Some(6), 2),
            entry(1, None, 3),
        ];
        assert_eq!(plan(&all, one, 0, false, false).order, [0, 1]);
        assert_eq!(plan(&all, one, 0, true, false).order, [1, 2]);
        // A higher one takes a slot at once.
        all[2].user = 2;
        assert_eq!(plan(&all, one, 0, false, false).order, [2, 0]);
    }

    #[test]
    fn idle_groups_keep_their_slots_until_they_are_needed() {
        let two = Room {
            slots: 2,
            spaces: 7,
        };
        let mut all = vec![entry(1, Some(7), 1), entry(1, Some(6), 2)];
        all[1].busy = false;
        // Ahead of its equal, for when it gets work.
        assert_eq!(plan(&all, two, 0, true, false).order, [1, 0]);
        all.push(entry(0, None, 3));
        assert_eq!(plan(&all, two, 0, true, false).order, [0, 2]);
    }

    #[test]
    fn address_spaces_are_a_limit_of_their_own() {
        let few = Room {
            slots: 8,
            spaces: 2,
        };
        let all: Vec<Entry> = [1, 1, 2, 3, 1].map(|s| entry(1, None, s)).into();
        // The fourth has no address space left; the fifth shares the first's.
        assert_eq!(plan(&all, few, 0, true, false).order, [0, 1, 2, 4]);
    }

    #[test]
    fn priorities_avoid_what_is_still_held() {
        let got: Vec<u8> = priorities(1 << 15 | 1 << 13, 3).collect();
        assert_eq!(got, [14, 12, 11]);
    }
}
