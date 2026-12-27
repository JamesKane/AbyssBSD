// SPDX-License-Identifier: BSD-2-Clause
use alloc::collections::BTreeSet;
use alloc::vec;

use super::*;

/// A process is its pid here.
type Pids = Family<i32>;

fn born(f: &mut Pids, pid: i32, parent: i32, by: Collector) {
    f.fork(pid, pid, (parent != 0).then_some(parent), by);
    f.started(pid);
}

/// `init` and each `(pid, parent)`.
fn family(members: &[(i32, i32)]) -> Pids {
    let mut f = Pids::new();
    born(&mut f, INIT, 0, Collector::Parent);
    for &(pid, parent) in members {
        born(&mut f, pid, parent, Collector::Parent);
    }
    f.check();
    f
}

/// `pid` exits, its parent told at once.
fn die(f: &mut Pids, pid: i32) -> Exited<i32> {
    f.leaving(pid);
    f.exiting(pid);
    let e = f.exit(pid, false);
    f.announced(pid);
    f.check();
    e
}

fn wait(f: &Pids, pid: i32) -> Wait<i32, ()> {
    f.wait(pid, true, |_| true, |_| None)
}

fn reaped(c: &Collected<i32>) -> &[i32] {
    match c {
        Collected::Reaped(l) => l,
        c => panic!("{c:?}"),
    }
}

impl Pids {
    /// What always holds between two operations.
    fn check(&self) {
        let list = |of: i32, pick: fn(&Node<i32>) -> &List| {
            pick(&self.nodes[&of])
                .iter()
                .map(move |(&at, &c)| (c, (of, at)))
        };
        self.check_groups();
        // Each list and the links into it say the same.
        for (&pid, n) in &self.nodes {
            for (c, link) in list(pid, |n| &n.children) {
                assert_eq!(self.nodes[&c].parent, Some(link), "child {c}");
            }
            for (c, link) in list(pid, |n| &n.orphans) {
                assert_eq!(self.nodes[&c].orphan_of, Some(link), "orphan {c}");
            }
            for (c, (r, at)) in list(pid, |n| &n.descendants) {
                let d = &self.nodes[&c];
                assert_eq!((d.reaper, d.reap_at), (r, Some(at)), "descendant {c}");
            }
            if let Some((p, at)) = n.parent {
                assert_eq!(self.nodes[&p].children.get(&at), Some(&pid));
            }
            if let Some((p, at)) = n.orphan_of {
                assert_eq!(self.nodes[&p].orphans.get(&at), Some(&pid));
                assert_eq!(n.real, Some(p), "{pid} is {p}'s orphan");
            }
            if let Some(at) = n.reap_at {
                assert_eq!(self.nodes[&n.reaper].descendants.get(&at), Some(&pid));
            }
            // It is in its group and no other.
            let ids: Vec<i32> = self
                .groups
                .iter()
                .filter(|(_, g)| g.members.contains(&pid))
                .map(|(&g, _)| g)
                .collect();
            assert_eq!(ids, [n.group], "{pid}'s groups");
            // Its reaper reaps, and is not the process itself.
            assert!(pid == INIT || n.reaper != pid && self.is_reaper(n.reaper));
            // Somebody can collect a zombie.
            if n.life == Life::Zombie {
                assert!(
                    n.descriptors > 0 || n.by_parent && n.parent.is_some(),
                    "nobody holds {pid}: {n:?}"
                );
            }
            // Nobody but a reaper keeps children once it has left them.
            if n.life >= Life::Announcing {
                let left = n.orphans.is_empty() && n.children.is_empty();
                assert!(n.reaps || left, "{pid} kept its children");
            }
        }
    }

    /// The groups, and what each number names.
    fn check_groups(&self) {
        let mut names: BTreeMap<i32, u32> = BTreeMap::new();
        for (&id, g) in &self.groups {
            assert!(!g.members.is_empty(), "group {id} is empty");
            for m in &g.members {
                assert!(self.nodes.contains_key(m), "{m} is not there");
            }
            *names.entry(id).or_default() += 1;
            *names.entry(g.session).or_default() += 1;
        }
        for n in self.nodes.values().filter(|n| n.reap_at.is_some()) {
            *names.entry(n.subtree).or_default() += 1;
        }
        assert_eq!(names, self.names);
    }

    /// Every zombie with the parent that may collect it.
    fn collectable(&self) -> BTreeSet<(i32, i32)> {
        self.nodes
            .iter()
            .filter(|(_, n)| n.life == Life::Zombie && n.by_parent)
            .filter_map(|(&pid, n)| Some((pid, n.parent?.0)))
            .collect()
    }
}

#[test]
fn an_embryo_is_not_found() {
    let mut f = family(&[]);
    f.fork(2, 2, Some(INIT), Collector::Parent);
    assert_eq!(f.find(2), None);
    assert!(f.all().any(|&p| p == 2));
    f.started(2);
    assert_eq!(f.find(2), Some(2));
}

#[test]
fn an_embryo_that_cannot_run_was_never_there() {
    let mut f = family(&[]);
    f.fork(2, 2, Some(INIT), Collector::Parent);
    assert_eq!(f.withdraw(2), [2]);
    f.check();
    assert_eq!(wait(&f, INIT), Wait::Childless);
}

#[test]
fn a_wait_finds_a_zombie_and_reaps_it_once() {
    let mut f = family(&[(2, 1), (3, 2)]);
    assert_eq!(wait(&f, 2), Wait::Nothing { soon: false });
    die(&mut f, 3);
    assert_eq!(wait(&f, 2), Wait::Zombie(3));
    assert_eq!(reaped(&f.collect(3)), [3]);
    assert_eq!(wait(&f, 2), Wait::Childless);
    assert_eq!(f.find(3), None);
    f.check();
}

#[test]
fn a_wait_knows_an_exit_that_is_being_announced() {
    let mut f = family(&[(2, 1), (3, 2)]);
    f.leaving(3);
    assert_eq!(wait(&f, 2), Wait::Nothing { soon: false });
    // `NOTE_EXIT` comes now.
    f.exiting(3);
    assert_eq!(wait(&f, 2), Wait::Nothing { soon: true });
    assert!(f.exit(3, false).tell);
    assert_eq!(wait(&f, 2), Wait::Nothing { soon: true });
    // Not if it does not ask for zombies.
    let w = f.wait(2, false, |_| true, |_| None::<()>);
    assert_eq!(w, Wait::Nothing { soon: false });
    assert_eq!(f.announced(3).0, Some(2));
    assert_eq!(wait(&f, 2), Wait::Zombie(3));
}

#[test]
fn a_wait_that_wants_no_zombies_has_no_child_in_one() {
    let mut f = family(&[(2, 1), (3, 2)]);
    die(&mut f, 3);
    let w = f.wait(2, false, |_| true, |_| None::<()>);
    assert_eq!(w, Wait::Childless);
}

#[test]
fn children_go_to_init_and_it_hears_of_zombies() {
    let mut f = family(&[(2, 1), (3, 2), (4, 2)]);
    die(&mut f, 4);
    let e = die(&mut f, 2);
    assert!(e.had_children);
    assert_eq!(e.inherited, [(INIT, 4)]);
    assert_eq!(e.bereaved, [3]);
    assert_eq!((f.ppid(3), f.ppid(4)), (INIT, INIT));
}

#[test]
fn a_reaper_gets_its_descendants_children() {
    let mut f = family(&[(2, 1)]);
    assert!(f.acquire_reaper(2));
    assert!(!f.acquire_reaper(2));
    born(&mut f, 3, 2, Collector::Parent);
    born(&mut f, 4, 3, Collector::Parent);
    assert_eq!(f.reaper_of(4), (2, 3));
    die(&mut f, 3);
    assert_eq!(f.ppid(4), 2);
    let (r, owned, list) = f.reaper_view(4);
    assert_eq!((r, owned), (2, false));
    let pids: Vec<i32> = list.iter().map(|d| d.process).collect();
    assert_eq!(pids, [4, 3]);
    // It keeps them as a zombie, until it is reaped itself.
    die(&mut f, 2);
    assert_eq!(f.ppid(4), 2);
    assert_eq!(reaped(&f.collect(2)), [2]);
    f.check();
    assert_eq!((f.ppid(4), f.reaper_of(4)), (INIT, (INIT, 1)));
}

#[test]
fn a_reaper_that_gives_up_the_role_keeps_its_children() {
    let mut f = family(&[(2, 1)]);
    f.acquire_reaper(2);
    born(&mut f, 3, 2, Collector::Parent);
    assert!(f.release_reaper(2));
    assert!(!f.release_reaper(2));
    assert!(!f.release_reaper(INIT));
    f.check();
    assert_eq!((f.ppid(3), f.reaper_of(3).0), (2, INIT));
}

#[test]
fn a_parent_that_keeps_no_zombies_leaves_them_to_the_reaper() {
    let mut f = family(&[(2, 1), (3, 2)]);
    let e = f.exit(3, true);
    assert_eq!(e.spurned, Some(2));
    assert_eq!(f.announced(3).0, Some(INIT));
    assert_eq!(wait(&f, 2), Wait::Childless);
    assert_eq!(wait(&f, INIT), Wait::Zombie(3));
}

#[test]
fn a_debugger_is_the_parent_while_it_traces() {
    let mut f = family(&[(2, 1), (3, 2), (4, 1)]);
    f.attach(3, 4).unwrap();
    f.check();
    assert_eq!((f.parent_of(3), f.ppid(3)), (4, 2));
    // The real parent still waits for it.
    assert_eq!(wait(&f, 2), Wait::Nothing { soon: false });
    assert_eq!(f.children(2), [(3, true)]);
    assert!(f.descends(3, 2) && !f.descends(3, 4));
    assert!(f.detach(3).is_empty());
    f.check();
    assert_eq!(f.children(2), [(3, false)]);
}

#[test]
fn a_debugger_collects_first_and_the_parent_after_it() {
    let mut f = family(&[(2, 1), (3, 2), (4, 1)]);
    f.attach(3, 4).unwrap();
    die(&mut f, 3);
    assert_eq!(wait(&f, 4), Wait::Zombie(3));
    assert!(matches!(f.collect(3), Collected::Returned(Some(2))));
    f.check();
    assert_eq!(wait(&f, 4), Wait::Childless);
    assert_eq!(wait(&f, 2), Wait::Zombie(3));
    assert_eq!(reaped(&f.collect(3)), [3]);
}

#[test]
fn a_traced_process_whose_parent_is_gone_goes_to_its_reaper() {
    let mut f = family(&[(2, 1), (3, 2), (4, 1)]);
    f.attach(3, 4).unwrap();
    assert_eq!(die(&mut f, 2).bereaved, [3]);
    assert_eq!(f.ppid(3), INIT);
    f.detach(3);
    f.check();
    assert_eq!(f.parent_of(3), INIT);
}

#[test]
fn a_debugger_that_exits_lets_go() {
    let mut f = family(&[(2, 1), (3, 2), (4, 1), (5, 4)]);
    f.attach(3, 4).unwrap();
    f.trace(5).unwrap();
    let e = die(&mut f, 4);
    assert_eq!(e.released, [5, 3]);
    assert!(e.bereaved.is_empty());
    assert_eq!((f.ppid(3), f.ppid(5)), (2, INIT));
}

#[test]
fn its_own_parent_as_debugger_reaps_it() {
    let mut f = family(&[(2, 1), (3, 2)]);
    f.trace(3).unwrap();
    assert_eq!(f.ppid(3), 2);
    die(&mut f, 3);
    assert_eq!(reaped(&f.collect(3)), [3]);
}

#[test]
fn one_that_goes_is_not_traced() {
    let mut f = family(&[(2, 1), (3, 2), (4, 1), (5, 1)]);
    f.attach(3, 4).unwrap();
    // The first debugger keeps it, and the parent its claim.
    assert_eq!(f.attach(3, 5), Err(Untraceable::Traced));
    assert_eq!(f.trace(3), Err(Untraceable::Traced));
    assert_eq!((f.parent_of(3), f.ppid(3)), (4, 2));
    f.leaving(2);
    assert_eq!(f.attach(2, 5), Err(Untraceable::Leaving));
    assert_eq!(f.attach(9, 5), Err(Untraceable::Leaving));
    assert!(!f.describe(2));
    f.check();
}

#[test]
fn a_followed_child_needs_its_parents_debugger() {
    let mut f = family(&[(2, 1), (3, 1)]);
    f.attach(2, 3).unwrap();
    born(&mut f, 4, 2, Collector::Parent);
    assert!(f.follow(4, 2));
    assert_eq!((f.parent_of(4), f.ppid(4)), (3, 2));
    born(&mut f, 5, 2, Collector::Parent);
    die(&mut f, 3);
    assert!(!f.follow(5, 2));
    assert_eq!((f.parent_of(4), f.parent_of(5)), (2, 2));
}

#[test]
fn a_walk_ends_though_a_child_traces_its_parent() {
    let mut f = family(&[(2, 1), (3, 2), (4, 2)]);
    f.attach(2, 3).unwrap();
    f.check();
    assert_eq!(f.descendants(2), [4, 3]);
    assert_eq!(f.descendants(3), [2, 4]);
    assert!(f.is_under(3, 2) && f.is_under(2, 3) && !f.is_under(3, INIT));
}

#[test]
fn a_real_parents_pid_may_be_anothers() {
    let mut f = family(&[(2, 1), (3, 1)]);
    f.acquire_reaper(2);
    born(&mut f, 4, 2, Collector::Parent);
    born(&mut f, 5, 4, Collector::Parent);
    f.attach(5, 3).unwrap();
    // Its parent goes, so it is the reaper's, which goes too.
    die(&mut f, 4);
    assert_eq!(f.ppid(5), 2);
    die(&mut f, 2);
    f.collect(2);
    born(&mut f, 2, 3, Collector::Parent);
    f.detach(5);
    f.check();
    assert_eq!(f.parent_of(5), INIT);
}

#[test]
fn a_wait_takes_the_newest_child_first() {
    let mut f = family(&[(2, 1), (3, 2), (4, 2), (5, 2)]);
    die(&mut f, 3);
    die(&mut f, 4);
    assert_eq!(wait(&f, 2), Wait::Zombie(4));
    // News of a newer one comes before a zombie.
    let w = f.wait(2, true, |_| true, |&p| (p == 5).then_some("stopped"));
    assert_eq!(w, Wait::News("stopped"));
}

#[test]
fn a_debugger_does_not_wait_in_for_who_may_not() {
    let mut f = family(&[(2, 1), (4, 1)]);
    f.fork(3, 3, Some(2), Collector::Descriptor);
    f.describe(3);
    f.started(3);
    f.attach(3, 4).unwrap();
    // Its debugger waits for it, its parent cannot.
    assert_eq!(wait(&f, 4), Wait::Nothing { soon: false });
    assert_eq!(wait(&f, 2), Wait::Childless);
}

#[test]
fn a_debuggers_zombie_goes_back_as_its_descriptor_closes() {
    let mut f = family(&[(2, 1), (3, 2), (4, 1)]);
    f.describe(3);
    f.attach(3, 4).unwrap();
    die(&mut f, 3);
    assert_eq!(f.ppid(3), 2);
    assert!(matches!(f.collect(3), Collected::Held));
    let c = f.close(3, true);
    assert_eq!((c.returned, c.reaped), (Some((4, 2)), vec![]));
    f.check();
    assert_eq!(wait(&f, 2), Wait::Zombie(3));
    assert_eq!(reaped(&f.collect(3)), [3]);
}

#[test]
fn a_group_that_goes_with_its_last_member_hangs_it_up() {
    let mut f = family(&[(2, 1)]);
    f.new_session(2).unwrap();
    born(&mut f, 3, 2, Collector::Parent);
    f.set_group(3, 3).unwrap();
    assert_eq!(f.set_group(3, 2), Ok(Some(3)));
    assert_eq!(f.session_of(3), None);
}

#[test]
fn a_descriptor_keeps_what_the_parent_has_collected() {
    let mut f = family(&[(2, 1), (3, 2)]);
    assert!(f.describe(3));
    die(&mut f, 3);
    assert!(!f.describe(3));
    assert!(matches!(f.collect(3), Collected::Held));
    assert_eq!(wait(&f, 2), Wait::Childless);
    let c = f.close(3, true);
    assert!(c.last && !c.alive);
    assert_eq!(c.reaped, [3]);
}

#[test]
fn the_parent_collects_after_the_descriptor() {
    let mut f = family(&[(2, 1), (3, 2)]);
    f.describe(3);
    die(&mut f, 3);
    assert!(f.close(3, true).reaped.is_empty());
    assert_eq!(wait(&f, 2), Wait::Zombie(3));
    assert_eq!(reaped(&f.collect(3)), [3]);
}

#[test]
fn only_its_descriptor_holds_a_process_made_so() {
    let mut f = family(&[(2, 1)]);
    f.fork(3, 3, Some(2), Collector::Descriptor);
    f.describe(3);
    f.started(3);
    assert_eq!(wait(&f, 2), Wait::Childless);
    assert!(!die(&mut f, 3).tell);
    assert_eq!(f.close(3, true).reaped, [3]);
}

#[test]
fn without_its_descriptor_the_reaper_takes_it() {
    let mut f = family(&[(2, 1)]);
    f.fork(3, 3, Some(2), Collector::Descriptor);
    f.describe(3);
    f.describe(3);
    f.started(3);
    assert!(!f.close(3, true).last);
    let c = f.close(3, true);
    assert!(c.last && c.alive);
    assert_eq!(c.adopted, Some(INIT));
    f.check();
    assert!(die(&mut f, 3).tell);
    assert_eq!(wait(&f, INIT), Wait::Zombie(3));
}

#[test]
fn a_reaper_that_traces_a_descriptors_process_has_it_once() {
    let mut f = family(&[(2, 1)]);
    f.fork(3, 3, Some(2), Collector::Descriptor);
    f.describe(3);
    f.started(3);
    f.attach(3, INIT).unwrap();
    f.close(3, true);
    f.check();
    assert_eq!(f.children(INIT), [(3, false), (2, false)]);
    f.detach(3);
    f.check();
}

#[test]
fn a_descriptor_never_handed_out_moves_nobody() {
    let mut f = family(&[(2, 1)]);
    f.fork(3, 3, Some(2), Collector::Descriptor);
    f.describe(3);
    f.started(3);
    assert_eq!(f.close(3, false).adopted, None);
    assert_eq!(f.parent_of(3), 2);
}

#[test]
fn one_nobody_can_collect_is_gone_at_once() {
    let mut f = Pids::new();
    born(&mut f, 2, 0, Collector::Parent);
    born(&mut f, 3, 2, Collector::Parent);
    die_unchecked(&mut f, 3);
    f.exiting(2);
    // There is no init to take its zombie.
    assert_eq!(f.exit(2, false).gone, [3]);
    assert_eq!(f.announced(2).1, [2]);
    assert!(f.all().next().is_none());
}

/// A shell 2 in its own session, its job 3 in a group, whose child is 4.
fn shell() -> Pids {
    let mut f = family(&[(2, 1)]);
    assert_eq!(f.new_session(2), Ok(None));
    born(&mut f, 3, 2, Collector::Parent);
    assert_eq!(f.set_group(3, 3), Ok(None));
    born(&mut f, 4, 3, Collector::Parent);
    f.check();
    f
}

#[test]
fn a_child_is_in_its_parents_group() {
    let f = shell();
    assert_eq!((f.group_of(2), f.group_of(4)), ((2, 2), (3, 2)));
    assert_eq!(f.members(3).copied().collect::<Vec<_>>(), [3, 4]);
    assert_eq!((f.session_of(3), f.session_of(9)), (Some(2), None));
}

#[test]
fn a_group_is_orphaned_when_the_last_that_was_minded_exits() {
    let mut f = shell();
    // The shell minds 3, and nobody 4.
    assert!(!f.is_orphaned(3));
    assert_eq!(f.leave_group(3), [3]);
    assert!(f.is_orphaned(3));
}

#[test]
fn a_shell_that_exits_orphans_its_jobs() {
    let mut f = shell();
    assert_eq!(f.leave_group(2), [3]);
    // Its own was minded by nobody, and is not orphaned by that.
    assert!(!f.is_orphaned(2));
}

#[test]
fn a_group_counts_the_members_somebody_minds() {
    let mut f = shell();
    assert_eq!(f.job_count(2), 0, "its parent is in another session");
    // The shell minds 3, and nobody 4, whose parent is in the group.
    assert_eq!(f.job_count(3), 1);
    born(&mut f, 5, 2, Collector::Parent);
    f.set_group(5, 3).unwrap();
    assert_eq!(f.job_count(3), 2);
    f.leave_group(3);
    assert_eq!(f.job_count(3), 1, "one that exits does not count");
    f.leave_group(2);
    assert_eq!(f.job_count(3), 0, "nobody left to continue it");
    assert_eq!(f.job_count(99), 0);
}

#[test]
fn a_new_sessions_group_is_not_orphaned() {
    let mut f = family(&[(2, 1)]);
    f.new_session(2).unwrap();
    assert!(!f.is_orphaned(2));
}

#[test]
fn whoever_leaves_a_group_may_orphan_it() {
    let mut f = shell();
    assert_eq!(f.set_group(3, 2), Ok(Some(3)));
    assert!(f.is_orphaned(3));
    // The shell's child is back, and minds it again.
    assert_eq!(f.set_group(3, 3), Ok(None));
    assert!(!f.is_orphaned(3));
}

#[test]
fn a_debuggers_child_is_minded_by_its_real_parent() {
    let mut f = shell();
    born(&mut f, 5, 1, Collector::Parent);
    f.attach(3, 5).unwrap();
    assert_eq!(f.leave_group(2), [3]);
}

#[test]
fn a_group_stays_until_its_last_member_is_reaped() {
    let mut f = shell();
    die(&mut f, 4);
    assert_eq!(f.set_group(3, 2), Ok(Some(3)));
    assert_eq!(f.session_of(3), Some(2));
    f.collect(4);
    f.check();
    assert_eq!(f.session_of(3), None);
}

#[test]
fn a_number_in_use_is_a_name() {
    let mut f = shell();
    die(&mut f, 3);
    f.collect(3);
    // Its group is still there, with 4 in it.
    assert!(f.find(3).is_none() && f.is_name(3));
    die(&mut f, 4);
    f.collect(4);
    assert!(!f.is_name(3));
}

#[test]
fn groups_are_entered_only_within_the_session() {
    let mut f = shell();
    born(&mut f, 5, 1, Collector::Parent);
    let refused = Err(Refused);
    assert_eq!(f.set_group(5, 3), refused);
    assert_eq!(f.set_group(5, 77), refused);
    // A session's leader stays; one that leads a group starts no session.
    assert_eq!(f.set_group(2, 2), refused);
    assert_eq!(f.new_session(3), refused);
    assert_eq!(f.set_group(3, 3), Ok(None));
    f.check();
}

fn die_unchecked(f: &mut Pids, pid: i32) {
    f.exiting(pid);
    f.exit(pid, false);
    f.announced(pid);
}

/// The next number of a fixed sequence, below `n` (xorshift).
fn random(x: &mut u64, n: usize) -> usize {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    usize::try_from(*x >> 33).unwrap() % n
}

/// Random operations on a few processes: what [`Family::check`] says
/// always holds, every process is accounted for, and whoever comes to be
/// able to collect a zombie is told of it.
#[test]
fn random_families_stay_whole() {
    for seed in 1..=400_u64 {
        let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut f = family(&[]);
        let mut pid = INIT;
        let mut gone = BTreeSet::new();
        for step in 0..300 {
            let alive: Vec<i32> = f
                .nodes
                .iter()
                .filter(|(_, n)| n.life == Life::Running)
                .map(|(&p, _)| p)
                .collect();
            let all: Vec<i32> = f.nodes.keys().copied().collect();
            let one = alive[random(&mut x, alive.len())];
            let any = all[random(&mut x, all.len())];
            let before = f.collectable();
            let mut told: Vec<i32> = Vec::new();
            // Zombies that move as their late reaper is reaped tell nobody
            // (`reaper_abandon_children`).
            let mut quiet = false;
            let mut out: Vec<i32> = Vec::new();
            match random(&mut x, 14) {
                0..=2 if all.len() < 12 => {
                    pid += 1;
                    let by = if random(&mut x, 4) == 0 {
                        Collector::Descriptor
                    } else {
                        Collector::Parent
                    };
                    f.fork(pid, pid, Some(one), by);
                    if by == Collector::Descriptor {
                        assert!(f.describe(pid));
                    }
                    if random(&mut x, 8) == 0 {
                        out = f.withdraw(pid);
                        quiet = true;
                    } else {
                        f.started(pid);
                    }
                }
                3 | 4 if one != INIT => {
                    f.leaving(one);
                    f.exiting(one);
                    for g in f.leave_group(one) {
                        assert!(f.is_orphaned(g) && !f.is_minded(g, None));
                    }
                    f.check();
                    let e = f.exit(one, random(&mut x, 5) == 0);
                    f.check();
                    told.extend(e.inherited.iter().map(|i| i.0));
                    out = e.gone;
                    let (parent, more) = f.announced(one);
                    told.extend(parent);
                    out.extend(more);
                }
                5 => {
                    f.acquire_reaper(one);
                }
                6 => {
                    f.release_reaper(one);
                }
                7 => {
                    // As `ptrace` has it: nobody its own debugger, nor, if
                    // traced, that of one above it.
                    let up = any == one || f.nodes[&one].traced && f.is_under(one, any);
                    if any != INIT && !up && f.nodes[&any].life == Life::Running {
                        if f.nodes[&any].traced {
                            out = f.detach(any);
                        } else {
                            f.attach(any, one).unwrap();
                        }
                    }
                }
                8 => {
                    if f.nodes[&any].life == Life::Running {
                        assert!(f.describe(any));
                    }
                }
                9 => {
                    if f.nodes[&any].descriptors > 0 {
                        let c = f.close(any, random(&mut x, 6) != 0);
                        told.extend(c.adopted);
                        told.extend(c.returned.map(|r| r.1));
                        quiet = !c.reaped.is_empty();
                        out = c.reaped;
                    }
                }
                10 => {
                    let old = f.group_of(one).0;
                    let minded = f.is_minded(old, None);
                    let new = if random(&mut x, 3) == 0 {
                        f.new_session(one)
                    } else {
                        f.set_group(one, [one, any, f.group_of(any).0][random(&mut x, 3)])
                    };
                    if let Ok(Some(g)) = new {
                        assert_eq!(g, old);
                        assert!(minded && (f.is_orphaned(g) || f.session_of(g).is_none()));
                    }
                }
                _ => {
                    if let Wait::Zombie(z) = wait(&f, one) {
                        assert!(before.contains(&(z, one)));
                        match f.collect(z) {
                            Collected::Held => assert!(f.nodes[&z].descriptors > 0),
                            Collected::Returned(p) => told.extend(p),
                            Collected::Reaped(l) => {
                                quiet = true;
                                out = l;
                            }
                        }
                    }
                }
            }
            f.check();
            // Whatever debuggers made of the tree, every walk ends.
            assert!(f.descendants(one).len() < f.nodes.len());
            assert!(!f.descends(any, -1));
            for z in out {
                assert!(gone.insert(z), "seed {seed} step {step}: {z} gone twice");
            }
            assert_eq!(
                f.nodes.len() + gone.len(),
                usize::try_from(pid).unwrap(),
                "seed {seed} step {step}: somebody is lost"
            );
            for (z, p) in f.collectable().difference(&before) {
                assert!(
                    quiet || told.contains(p),
                    "seed {seed} step {step}: {p} was not told of {z}"
                );
            }
        }
        // Whoever is left can be collected to the last.
        for p in f.nodes.keys().copied().collect::<Vec<_>>() {
            while f.nodes.get(&p).is_some_and(|n| n.descriptors > 0) {
                f.close(p, true);
            }
        }
        while let Some(p) = f
            .nodes
            .iter()
            .find(|(p, n)| **p != INIT && n.life == Life::Running)
            .map(|(&p, _)| p)
        {
            die(&mut f, p);
        }
        while f.nodes.len() > 1 {
            let (z, _) = *f
                .collectable()
                .first()
                .expect("a zombie nobody can collect");
            f.collect(z);
            f.check();
        }
        assert_eq!(f.nodes.keys().copied().collect::<Vec<_>>(), vec![INIT]);
    }
}

#[test]
fn a_group_of_the_same_number_is_another() {
    let mut f = family(&[(2, INIT), (3, INIT)]);
    f.leave(2);
    f.enter(2, 2, 1);
    let first = f.group_life(2).expect("a group");
    assert_eq!(first.strong_count(), 1);
    f.leave(3);
    f.enter(3, 2, 1);
    f.leave(2);
    assert_eq!(first.strong_count(), 1, "one member left");
    f.leave(3);
    assert_eq!(first.strong_count(), 0, "gone with its last");
    assert!(f.group_life(2).is_none());
    f.enter(2, 2, 1);
    f.enter(3, 2, 1);
    let next = f.group_life(2).expect("another group");
    assert_eq!((first.strong_count(), next.strong_count()), (0, 1));
}
