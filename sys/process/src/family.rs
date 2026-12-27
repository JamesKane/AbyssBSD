// SPDX-License-Identifier: BSD-2-Clause
//! Every process and what it is to the others: parents and children,
//! debuggers and the children they took, reapers, process groups and
//! sessions, and each one's life from `fork` until it is reaped.
//!
//! The kernel keeps one [`Family`] under one lock (`proctree_lock`). Each
//! operation changes all that belongs together and says what is to follow
//! once the lock is let go: whom to tell, whom to wake, and which
//! processes are gone. What holds a reference to a process is returned and
//! never dropped here, as its end may need the lock.
//!
//! Behavior reference: sys/kern/kern_exit.c, sys/kern/kern_fork.c,
//! sys/kern/kern_proc.c, sys/kern/sys_procdesc.c.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

#[cfg(test)]
mod tests;

/// `init`, the reaper of whoever has no other.
pub const INIT: i32 = 1;

/// How far a process is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Life {
    /// Forked, and not running yet (`PRS_NEW`): not found by its pid.
    Embryo,
    Running,
    /// It has begun to exit (`P_WEXIT`): nobody traces it any more, nor
    /// gets a descriptor for it.
    Leaving,
    /// Its status is set, and whoever asks is told, its relations as they
    /// were.
    Exiting,
    /// It has left its children, and its parent is being told
    /// (`PRS_ZOMBIE`, before the parent's lock is let go).
    Announcing,
    /// A wait finds it.
    Zombie,
}

/// Who may collect a new process's zombie (`p_zombieref`), besides its
/// descriptors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collector {
    /// Its parent, with `wait`, also one it is handed back to
    /// (`PZOMBIEREF_PARENT`, `PZOMBIEREF_NEEDPARENT`).
    Parent,
    /// Nobody else (`PD_NOWAITPID`).
    Descriptor,
}

/// A list with its members in the order they came, each in a place of its
/// own.
type List = BTreeMap<u64, i32>;

#[derive(Debug)]
struct Node<P> {
    process: P,
    life: Life,
    /// `p_pptr`, a debugger while traced, and its place in the children
    /// there.
    parent: Option<(i32, u64)>,
    children: List,
    /// The real parent while a debugger has it (`p_oppid`): until it is
    /// detached, or its debugger has collected it.
    real: Option<i32>,
    /// `P_TRACED`.
    traced: bool,
    /// The real parent's list of the children debuggers took, and the
    /// place in it (`p_orphan`).
    orphan_of: Option<(i32, u64)>,
    orphans: List,
    /// `p_reaper`.
    reaper: i32,
    /// Its place among the reaper's descendants, if it is one.
    reap_at: Option<u64>,
    /// The reaper's direct child it descends from (`p_reapsubtree`).
    subtree: i32,
    /// It reaps for its descendants (`P_TREE_REAPER`).
    reaps: bool,
    /// `p_reaplist`.
    descendants: List,
    /// Its parent may collect it (`PZOMBIEREF_PARENT`).
    by_parent: bool,
    /// A parent it goes back to may too (`PZOMBIEREF_NEEDPARENT`).
    wanted: bool,
    /// Its open process descriptors (`pd_fpcount`); they hold its zombie
    /// (`PZOMBIEREF_PROCDESC`).
    descriptors: u32,
    /// `p_pgrp`, until it is reaped.
    group: i32,
    /// It is exiting, and keeps no group from being orphaned any more
    /// (`P_TREE_GRPEXITED`).
    left_group: bool,
}

/// A process group (`struct pgrp`).
#[derive(Debug)]
struct Group {
    session: i32,
    members: BTreeSet<i32>,
    /// `PGRP_ORPHANED`: it has lost the last member with a parent in
    /// another group of the session. One that never had such a member is
    /// not orphaned, as a new session's.
    orphaned: bool,
    /// Goes with the group, for whoever holds on to the number ([`Family::group_life`]).
    life: Option<Arc<()>>,
}

/// Why a process cannot be traced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Untraceable {
    /// It is exiting, or gone: `ESRCH`.
    Leaving,
    /// It is traced already: `EBUSY`.
    Traced,
}

/// The group cannot be entered: `EPERM`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

/// One of a reaper's descendants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Descendant<P> {
    pub process: P,
    pub subtree: i32,
    /// Its parent is the reaper.
    pub child: bool,
    /// It is a reaper itself.
    pub reaper: bool,
}

/// What follows from an exit ([`Family::exit`]).
#[derive(Debug)]
pub struct Exited<P> {
    /// Its parent is to be told: not for one that only descriptors hold.
    pub tell: bool,
    /// It had children: init is to look at its own again.
    pub had_children: bool,
    /// The parent that keeps no zombies: it is to look again.
    pub spurned: Option<P>,
    /// Processes it traced, let go.
    pub released: Vec<P>,
    /// Reapers, each with a zombie that is now its child.
    pub inherited: Vec<(P, P)>,
    /// Its living children, for the signal each asked for
    /// (`p_pdeathsig`).
    pub bereaved: Vec<P>,
    /// Zombies nobody can collect any more, for want of a reaper.
    pub gone: Vec<P>,
}

/// What a wait found ([`Family::wait`]).
#[derive(Debug, PartialEq, Eq)]
pub enum Wait<P, R> {
    /// No such child: `ECHILD`.
    Childless,
    /// A zombie, for [`Family::collect`].
    Zombie(P),
    /// News of a living child.
    News(R),
    /// Nothing yet. If `soon`, a child's exit is being told: it is a
    /// zombie in a moment, and even a wait that does not sleep waits for
    /// that.
    Nothing { soon: bool },
}

/// What became of a zombie its parent waited for.
#[derive(Debug)]
pub enum Collected<P> {
    /// A descriptor holds it.
    Held,
    /// It goes back to its real parent, or its reaper, which is to be
    /// told.
    Returned(Option<P>),
    /// It is reaped, and with it whoever is given.
    Reaped(Vec<P>),
}

/// What the closing of a process descriptor did.
#[derive(Debug)]
pub struct Closed<P> {
    /// It was the process's last.
    pub last: bool,
    /// The process lives: the closing may kill it.
    pub alive: bool,
    /// The parent it has now, which is to look again.
    pub adopted: Option<P>,
    /// The debugger that had collected the zombie, and whom it goes back
    /// to, which is to be told.
    pub returned: Option<(P, P)>,
    /// The zombie, reaped, and with it whoever else had nobody left.
    pub reaped: Vec<P>,
}

/// Every process by pid.
#[derive(Debug)]
pub struct Family<P> {
    nodes: BTreeMap<i32, Node<P>>,
    groups: BTreeMap<i32, Group>,
    /// How many groups, sessions of groups and subtrees each number names
    /// (`proc_id_set`).
    names: BTreeMap<i32, u32>,
    /// The next place in any list.
    place: u64,
}

impl<P: Clone> Default for Family<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: Clone> Family<P> {
    pub const fn new() -> Self {
        Self {
            nodes: BTreeMap::new(),
            groups: BTreeMap::new(),
            names: BTreeMap::new(),
            place: 0,
        }
    }

    fn next_place(&mut self) -> u64 {
        self.place += 1;
        self.place
    }

    fn is_reaper(&self, pid: i32) -> bool {
        pid == INIT || self.nodes.get(&pid).is_some_and(|n| n.reaps)
    }

    /// The process with pid `pid`, unless it is an embryo (`pfind_any`).
    pub fn find(&self, pid: i32) -> Option<P> {
        self.nodes
            .get(&pid)
            .filter(|n| n.life != Life::Embryo)
            .map(|n| n.process.clone())
    }

    /// Every process, embryos and zombies too, by pid.
    pub fn all(&self) -> impl Iterator<Item = &P> {
        self.nodes.values().map(|n| &n.process)
    }

    pub fn life(&self, pid: i32) -> Option<Life> {
        self.nodes.get(&pid).map(|n| n.life)
    }

    /// The parent's pid (`p_pptr`: the debugger's while traced), 0 without
    /// one.
    pub fn parent_of(&self, pid: i32) -> i32 {
        self.nodes
            .get(&pid)
            .and_then(|n| n.parent)
            .map_or(0, |p| p.0)
    }

    pub fn parent(&self, pid: i32) -> Option<P> {
        self.find(self.parent_of(pid))
    }

    /// Whether `of` is above `pid` in the tree, where debuggers are the
    /// parents. With two debuggers a process can come to be above its own
    /// parent, so the walk stops where it has been.
    pub fn is_under(&self, pid: i32, of: i32) -> bool {
        let mut seen = BTreeSet::new();
        let mut up = self.parent_of(pid);
        while up != 0 && seen.insert(up) {
            if up == of {
                return true;
            }
            up = self.parent_of(up);
        }
        false
    }

    /// The parent's pid as the process sees it (`p_oppid`): the real one's
    /// as long as a debugger has it, exited or not.
    pub fn ppid(&self, pid: i32) -> i32 {
        let real = self.nodes.get(&pid).and_then(|n| n.real);
        real.unwrap_or_else(|| self.parent_of(pid))
    }

    /// The reaper it answers to, and its subtree.
    pub fn reaper_of(&self, pid: i32) -> (i32, i32) {
        self.nodes
            .get(&pid)
            .map_or((INIT, INIT), |n| (n.reaper, n.subtree))
    }

    /// The children, newest first, then those debuggers took, each with
    /// whether it is one of those. Of these the first comes first and the
    /// others newest first, as FreeBSD's list has them (`proc_add_orphan`).
    pub fn children(&self, pid: i32) -> Vec<(P, bool)> {
        let Some(n) = self.nodes.get(&pid) else {
            return Vec::new();
        };
        let first = n.orphans.values().take(1);
        let orphans = first.chain(n.orphans.values().skip(1).rev());
        let children = n.children.values().rev().map(|c| (c, false));
        children
            .chain(orphans.map(|c| (c, true)))
            .filter_map(|(c, taken)| Some((self.nodes.get(c)?.process.clone(), taken)))
            .collect()
    }

    /// The child forked last.
    pub fn newest_child(&self, pid: i32) -> Option<i32> {
        self.nodes.get(&pid)?.children.values().next_back().copied()
    }

    /// The descendants, each once and after its parent.
    /// A debugger's children are those it traces too, and its own parent
    /// may be one of them, so the walk can come back to where it was.
    pub fn descendants(&self, pid: i32) -> Vec<P> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::from([pid]);
        let mut stack = alloc::vec![pid];
        while let Some(n) = stack.pop().and_then(|p| self.nodes.get(&p)) {
            for &c in n.children.values().rev() {
                if seen.insert(c)
                    && let Some(child) = self.nodes.get(&c)
                {
                    out.push(child.process.clone());
                    stack.push(c);
                }
            }
        }
        out
    }

    /// Adds the embryo `pid` (`fork1`), its parent `parent`; none for one
    /// the kernel makes. Its reaper is the parent if that is one, or else
    /// the parent's.
    pub fn fork(&mut self, pid: i32, process: P, parent: Option<i32>, by: Collector) {
        let (reaper, subtree) = match parent {
            None => (INIT, INIT),
            Some(p) if p == INIT => (INIT, self.reaper_of(p).1),
            Some(p) if self.is_reaper(p) => (p, pid),
            Some(p) => self.reaper_of(p),
        };
        let by_parent = by == Collector::Parent;
        let group = parent.map_or(pid, |p| self.group_of(p).0);
        self.nodes.insert(
            pid,
            Node {
                process,
                life: Life::Embryo,
                parent: None,
                children: List::new(),
                real: None,
                traced: false,
                orphan_of: None,
                orphans: List::new(),
                reaper,
                reap_at: None,
                subtree,
                reaps: false,
                descendants: List::new(),
                by_parent,
                wanted: by_parent,
                descriptors: 0,
                group,
                left_group: false,
            },
        );
        self.enter(pid, group, pid);
        if let Some(p) = parent {
            self.link(pid, p);
            self.join_reaper(pid, reaper, subtree);
        }
    }

    /// `pid` runs.
    pub fn started(&mut self, pid: i32) {
        if let Some(n) = self.nodes.get_mut(&pid)
            && n.life == Life::Embryo
        {
            n.life = Life::Running;
        }
    }

    /// The embryo `pid` cannot run after all.
    pub fn withdraw(&mut self, pid: i32) -> Vec<P> {
        let mut gone = Vec::new();
        self.remove(pid, &mut gone);
        gone
    }

    /// Makes `pid` the newest child of `to`; it is nobody's now.
    fn link(&mut self, pid: i32, to: i32) {
        let at = self.next_place();
        let Some(p) = self.nodes.get_mut(&to) else {
            return;
        };
        p.children.insert(at, pid);
        if let Some(n) = self.nodes.get_mut(&pid) {
            n.parent = Some((to, at));
        }
    }

    fn unlink(&mut self, pid: i32) {
        let old = self.nodes.get_mut(&pid).and_then(|n| n.parent.take());
        if let Some((parent, at)) = old
            && let Some(p) = self.nodes.get_mut(&parent)
        {
            p.children.remove(&at);
        }
    }

    /// Makes `pid` the newest descendant of `reaper`.
    fn join_reaper(&mut self, pid: i32, reaper: i32, subtree: i32) {
        self.leave_reaper(pid);
        let at = self.next_place();
        let listed = match self.nodes.get_mut(&reaper) {
            Some(r) => {
                r.descendants.insert(at, pid);
                true
            }
            None => false,
        };
        if let Some(n) = self.nodes.get_mut(&pid) {
            n.reaper = reaper;
            n.subtree = subtree;
            n.reap_at = listed.then_some(at);
        }
        if listed {
            self.name(subtree);
        }
    }

    fn leave_reaper(&mut self, pid: i32) {
        let Some(n) = self.nodes.get_mut(&pid) else {
            return;
        };
        let (reaper, subtree, at) = (n.reaper, n.subtree, n.reap_at.take());
        if let Some(at) = at {
            if let Some(r) = self.nodes.get_mut(&reaper) {
                r.descendants.remove(&at);
            }
            self.unname(subtree);
        }
    }

    /// `proc_add_orphan`: `parent` waits for `pid`, which a debugger has.
    fn orphan(&mut self, pid: i32, parent: i32) {
        self.clear_orphan(pid);
        let at = self.next_place();
        let Some(p) = self.nodes.get_mut(&parent) else {
            return;
        };
        p.orphans.insert(at, pid);
        if let Some(n) = self.nodes.get_mut(&pid) {
            n.orphan_of = Some((parent, at));
        }
    }

    /// The children debuggers took from `pid` answer to their reapers;
    /// they are returned. One that has exited gets more as long as it
    /// reaps, if a debugger takes a child it still has.
    fn forsake(&mut self, pid: i32) -> Vec<P> {
        let taken: Vec<i32> = self
            .nodes
            .get(&pid)
            .map(|n| n.orphans.values().copied().collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for q in taken {
            self.clear_orphan(q);
            if let Some(n) = self.nodes.get_mut(&q) {
                n.real = Some(n.reaper);
                out.push(n.process.clone());
            }
        }
        out
    }

    /// `proc_clear_orphan`.
    fn clear_orphan(&mut self, pid: i32) {
        let old = self.nodes.get_mut(&pid).and_then(|n| n.orphan_of.take());
        if let Some((parent, at)) = old
            && let Some(p) = self.nodes.get_mut(&parent)
        {
            p.orphans.remove(&at);
        }
    }

    /// `proc_reparent`: `pid` becomes the child of `to`. A traced one
    /// stays its real parent's to wait for. Its reaper, or a real parent
    /// it goes back to, may collect it from now on, or whoever it is if no
    /// descriptor holds it. Without such a parent
    /// it has none, and a zombie is gone.
    fn reparent(&mut self, pid: i32, to: i32, gone: &mut Vec<P>) {
        let Some(n) = self.nodes.get(&pid) else {
            return;
        };
        let (old, real, traced) = (n.parent.map(|p| p.0), n.real, n.traced);
        if old != Some(to) {
            self.clear_orphan(pid);
            if traced
                && real != Some(to)
                && let Some(old) = old
            {
                self.orphan(pid, old);
            }
            self.unlink(pid);
            self.link(pid, to);
        }
        let Some(n) = self.nodes.get_mut(&pid) else {
            return;
        };
        if n.parent.is_none() {
            if n.life == Life::Zombie && n.descriptors == 0 {
                self.remove(pid, gone);
            }
        } else if !traced && (n.wanted || n.reaper == to || n.descriptors == 0) {
            n.by_parent = true;
        }
    }

    /// `proc_realparent`: the real parent, if a debugger has it and that
    /// parent still lives, or else its reaper; the parent without one. The
    /// links say who the real parent is: its pid may be another's by now.
    fn real_parent(&self, pid: i32) -> i32 {
        let Some(n) = self.nodes.get(&pid) else {
            return 0;
        };
        let parent = n.parent.map(|p| p.0);
        if n.real.is_none() {
            return parent.unwrap_or(0);
        }
        parent
            .filter(|_| n.real == parent)
            .or(n.orphan_of.map(|o| o.0))
            .filter(|&r| self.life(r).is_some_and(|l| l < Life::Announcing))
            .unwrap_or(n.reaper)
    }

    /// Whether `pid` descends from `of`, by real parents (`inferior`).
    pub fn descends(&self, pid: i32, of: i32) -> bool {
        let mut pid = pid;
        loop {
            let up = self.real_parent(pid);
            if up == of {
                return true;
            }
            // The kernel's and init's are nobody else's. A process may be
            // its own reaper's debugger, but never its own ancestor.
            if up <= INIT || up == pid {
                return false;
            }
            pid = up;
        }
    }

    /// `pid` is traced by its own parent (`PT_TRACE_ME`).
    pub fn trace(&mut self, pid: i32) -> Result<(), Untraceable> {
        let n = self
            .nodes
            .get_mut(&pid)
            .filter(|n| n.life < Life::Leaving)
            .ok_or(Untraceable::Leaving)?;
        if n.traced {
            return Err(Untraceable::Traced);
        }
        n.traced = true;
        n.real = Some(n.parent.map_or(0, |p| p.0));
        Ok(())
    }

    /// `debugger` traces `pid`, and is its parent as long as it does
    /// (`PT_ATTACH`).
    pub fn attach(&mut self, pid: i32, debugger: i32) -> Result<(), Untraceable> {
        self.trace(pid)?;
        // Its debugger is there, so nobody goes.
        self.reparent(pid, debugger, &mut Vec::new());
        Ok(())
    }

    /// `child`, just forked by `of`, is traced by `of`'s debugger too, if
    /// that has not let `of` go meanwhile (`PTRACE_FORK`). Whether it is.
    pub fn follow(&mut self, child: i32, of: i32) -> bool {
        let traced = self.nodes.get(&of).is_some_and(|n| n.traced);
        traced && self.attach(child, self.parent_of(of)).is_ok()
    }

    fn untrace(&mut self, pid: i32) {
        if let Some(n) = self.nodes.get_mut(&pid) {
            n.traced = false;
        }
    }

    /// `PT_DETACH`: `pid` goes back to its real parent, or its reaper.
    pub fn detach(&mut self, pid: i32) -> Vec<P> {
        let mut gone = Vec::new();
        self.untrace(pid);
        self.give_back(pid, &mut gone);
        gone
    }

    /// `PROC_REAP_ACQUIRE`: whether `pid` was no reaper before.
    pub fn acquire_reaper(&mut self, pid: i32) -> bool {
        if self.is_reaper(pid) {
            return false;
        }
        self.nodes.get_mut(&pid).map(|n| n.reaps = true).is_some()
    }

    /// `PROC_REAP_RELEASE`: whether `pid` was a reaper; init stays one.
    pub fn release_reaper(&mut self, pid: i32) -> bool {
        let was = pid != INIT && self.is_reaper(pid);
        if was {
            self.abandon(pid, false, &mut Vec::new());
        }
        was
    }

    /// `reaper_abandon_children`: reaper `pid`'s descendants go to its own
    /// reaper, its children too if it is `exiting` (reaped).
    fn abandon(&mut self, pid: i32, exiting: bool, gone: &mut Vec<P>) {
        let Some(n) = self.nodes.get_mut(&pid).filter(|n| n.reaps) else {
            return;
        };
        n.reaps = false;
        let (reaper, subtree) = (n.reaper, n.subtree);
        let newest_first: Vec<i32> = n.descendants.values().rev().copied().collect();
        for d in newest_first {
            self.join_reaper(d, reaper, subtree);
            if exiting && self.parent_of(d) == pid {
                self.reparent(d, reaper, gone);
            }
        }
    }

    /// The reaper `pid` answers to, itself if it is one; whether it is; and
    /// that reaper's descendants, newest first.
    pub fn reaper_view(&self, pid: i32) -> (i32, bool, Vec<Descendant<P>>) {
        let owned = self.is_reaper(pid);
        let r = if owned { pid } else { self.reaper_of(pid).0 };
        let list = self.nodes.get(&r).map_or_else(Vec::new, |n| {
            n.descendants
                .values()
                .rev()
                .filter_map(|&d| {
                    let n = self.nodes.get(&d)?;
                    Some(Descendant {
                        process: n.process.clone(),
                        subtree: n.subtree,
                        child: n.parent.is_some_and(|p| p.0 == r),
                        reaper: self.is_reaper(d),
                    })
                })
                .collect()
        });
        (r, owned, list)
    }

    /// `pid` begins to exit (`exit1`): it stops for no debugger any more,
    /// but the one it has still collects it first.
    pub fn leaving(&mut self, pid: i32) {
        if let Some(n) = self.nodes.get_mut(&pid) {
            n.life = Life::Leaving;
            n.traced = false;
        }
    }

    /// `pid`'s status is set.
    pub fn exiting(&mut self, pid: i32) {
        if let Some(n) = self.nodes.get_mut(&pid) {
            n.life = Life::Exiting;
        }
    }

    /// `pid` leaves its children (`exit1`): those it traced go back to
    /// their real parents, the others to their reapers, but for those it
    /// reaps for itself, which stay until it is reaped. If its parent
    /// keeps no zombies (`spurned`), its reaper is its parent now.
    pub fn exit(&mut self, pid: i32, spurned: bool) -> Exited<P> {
        let mut e = Exited {
            tell: false,
            had_children: false,
            spurned: None,
            released: Vec::new(),
            inherited: Vec::new(),
            bereaved: Vec::new(),
            gone: Vec::new(),
        };
        let Some(n) = self.nodes.get_mut(&pid) else {
            return e;
        };
        n.life = Life::Announcing;
        n.traced = false;
        // Its last descriptor may have gone without giving it a collector
        // (one never handed out): then the parent is it.
        n.by_parent |= n.descriptors == 0;
        e.tell = n.by_parent;
        let children: Vec<i32> = n.children.values().copied().collect();
        e.had_children = !children.is_empty();
        e.bereaved = self.forsake(pid);
        for q in children {
            let Some(n) = self.nodes.get(&q) else {
                continue;
            };
            let (process, reaper) = (n.process.clone(), n.reaper);
            if n.traced {
                let to = self.real_parent(q);
                self.untrace(q);
                if let Some(n) = self.nodes.get_mut(&q) {
                    n.real = None;
                }
                self.reparent(q, if to == pid { reaper } else { to }, &mut e.gone);
                e.released.push(process);
                continue;
            }
            let zombie = n.life >= Life::Announcing;
            if reaper != pid {
                // For good: a debugger's zombie does not go back.
                if let Some(n) = self.nodes.get_mut(&q) {
                    n.real = None;
                }
                self.reparent(q, reaper, &mut e.gone);
                if zombie && let Some(r) = self.find(reaper) {
                    e.inherited.push((r, process.clone()));
                }
            }
            if !zombie {
                e.bereaved.push(process);
            }
        }
        if e.tell && spurned {
            e.spurned = self.parent(pid);
            let reaper = self.reaper_of(pid).0;
            if self.parent_of(pid) != reaper {
                // Its real parent too, if a debugger has it.
                if let Some(n) = self.nodes.get_mut(&pid)
                    && n.real.is_some()
                {
                    n.real = Some(reaper);
                }
                self.reparent(pid, reaper, &mut e.gone);
            }
        }
        e
    }

    /// `pid`'s parent has been told: a wait finds its zombie. The parent it
    /// has, which is to look; and whoever is gone, as one without a parent
    /// or a descriptor is.
    pub fn announced(&mut self, pid: i32) -> (Option<P>, Vec<P>) {
        let mut gone = Vec::new();
        let parent = self.parent(pid);
        if let Some(n) = self.nodes.get_mut(&pid) {
            n.life = Life::Zombie;
            if n.parent.is_none() && n.descriptors == 0 {
                self.remove(pid, &mut gone);
            }
        }
        (parent, gone)
    }

    /// What a wait by `pid` finds among its children that `selects` says
    /// (`kern_wait6`): the newest that is a zombie, if it asks for those
    /// (`exited`), or has `news`. Only a child its parent may collect
    /// counts, or one it traces.
    pub fn wait<R>(
        &self,
        pid: i32,
        exited: bool,
        selects: impl Fn(&P) -> bool,
        mut news: impl FnMut(&P) -> Option<R>,
    ) -> Wait<P, R> {
        let Some(me) = self.nodes.get(&pid) else {
            return Wait::Childless;
        };
        let counts = |n: &Node<P>| (exited || n.life != Life::Zombie) && selects(&n.process);
        let (mut any, mut soon) = (false, false);
        for n in me.children.values().rev() {
            let Some(n) = self.nodes.get(n) else {
                continue;
            };
            if !(n.by_parent || n.traced) || !counts(n) {
                continue;
            }
            if n.life == Life::Zombie {
                return Wait::Zombie(n.process.clone());
            }
            if let Some(r) = news(&n.process) {
                return Wait::News(r);
            }
            any = true;
            // Told of from the first on, as by `NOTE_EXIT`: FreeBSD's
            // process stays locked from there until it is a zombie.
            soon |= exited && matches!(n.life, Life::Exiting | Life::Announcing);
        }
        // Those a debugger took are still waited for, if they come back.
        let mut taken = me.orphans.values().filter_map(|c| self.nodes.get(c));
        if any || taken.any(|n| n.by_parent && counts(n)) {
            Wait::Nothing { soon }
        } else {
            Wait::Childless
        }
    }

    /// `pid`, which its debugger is done with, goes back to its real
    /// parent, or its reaper. `false` if no debugger took it.
    fn give_back(&mut self, pid: i32, gone: &mut Vec<P>) -> bool {
        let to = self.real_parent(pid);
        let taken = self.nodes.get_mut(&pid).is_some_and(|n| {
            let real = n.real.take();
            real.is_some() && n.parent.is_some_and(|p| Some(p.0) != real)
        });
        if taken {
            self.reparent(pid, to, gone);
        }
        taken
    }

    /// Zombie `pid`'s parent has its status (`proc_reap`).
    pub fn collect(&mut self, pid: i32) -> Collected<P> {
        let mut gone = Vec::new();
        let Some(n) = self.nodes.get_mut(&pid) else {
            return Collected::Reaped(gone);
        };
        n.by_parent = false;
        if n.descriptors > 0 {
            return Collected::Held;
        }
        if self.give_back(pid, &mut gone) {
            return if gone.is_empty() {
                Collected::Returned(self.parent(pid))
            } else {
                Collected::Reaped(gone)
            };
        }
        self.remove(pid, &mut gone);
        Collected::Reaped(gone)
    }

    /// Another descriptor for `pid`, `false` if it is exiting
    /// (`procdesc_finit`).
    pub fn describe(&mut self, pid: i32) -> bool {
        let n = self.nodes.get_mut(&pid).filter(|n| n.life < Life::Leaving);
        n.map(|n| n.descriptors += 1).is_some()
    }

    /// One of `pid`'s descriptors is closed (`procdesc_close`). With the
    /// last, a zombie its parent has collected is reaped, or goes back to
    /// its real parent if that was its debugger; a living process no
    /// parent would collect goes to its reaper, unless the descriptor
    /// was never handed out (`installed`).
    pub fn close(&mut self, pid: i32, installed: bool) -> Closed<P> {
        let mut c = Closed {
            last: true,
            alive: false,
            adopted: None,
            returned: None,
            reaped: Vec::new(),
        };
        let Some(n) = self.nodes.get_mut(&pid) else {
            return c;
        };
        n.descriptors = n.descriptors.saturating_sub(1);
        c.last = n.descriptors == 0;
        c.alive = n.life < Life::Announcing;
        // One without a parent has nobody else.
        let parent = n.by_parent && (n.parent.is_some() || n.life != Life::Zombie);
        if !c.last || parent {
            return c;
        }
        let (reaper, traced) = (n.reaper, n.traced);
        if !c.alive {
            let debugger = self.parent(pid);
            if !self.give_back(pid, &mut c.reaped) {
                self.remove(pid, &mut c.reaped);
            } else if c.reaped.is_empty() {
                c.returned = debugger.zip(self.parent(pid));
            }
        } else if installed && traced {
            // Its debugger keeps it, for its reaper, unless it is that.
            self.clear_orphan(pid);
            if self.parent_of(pid) != reaper {
                self.orphan(pid, reaper);
            }
            if let Some(n) = self.nodes.get_mut(&pid) {
                n.real = Some(reaper);
            }
        } else if installed {
            // Also if that was its parent already, which may collect it now.
            let moved = self.parent_of(pid) != reaper;
            self.reparent(pid, reaper, &mut c.reaped);
            if moved {
                c.adopted = self.parent(pid);
            }
        }
        c
    }

    fn name(&mut self, id: i32) {
        *self.names.entry(id).or_default() += 1;
    }

    fn unname(&mut self, id: i32) {
        if let Some(n) = self.names.get_mut(&id) {
            *n -= 1;
            if *n == 0 {
                self.names.remove(&id);
            }
        }
    }

    /// Whether `pid` names a group, a session, or a reaper's subtree: no
    /// new process may have it, though the one it was is gone.
    pub fn is_name(&self, pid: i32) -> bool {
        self.names.contains_key(&pid)
    }

    /// The group and session of `pid`, 0 for one that is not there.
    pub fn group_of(&self, pid: i32) -> (i32, i32) {
        self.nodes
            .get(&pid)
            .map_or((0, 0), |n| (n.group, self.session_of(n.group).unwrap_or(0)))
    }

    /// The session group `group` is in, `None` without such a group. One
    /// is there until its last member is reaped.
    pub fn session_of(&self, group: i32) -> Option<i32> {
        self.groups.get(&group).map(|g| g.session)
    }

    /// Something that lasts as long as group `group` does: a later group of the same number has
    /// another.
    pub fn group_life(&mut self, group: i32) -> Option<Weak<()>> {
        let g = self.groups.get_mut(&group)?;
        Some(Arc::downgrade(g.life.get_or_insert_with(|| Arc::new(()))))
    }

    /// The members of group `group`, by pid, zombies too.
    pub fn members(&self, group: i32) -> impl Iterator<Item = &P> {
        self.groups
            .get(&group)
            .into_iter()
            .flat_map(|g| &g.members)
            .filter_map(|m| Some(&self.nodes.get(m)?.process))
    }

    /// Whether group `group` is orphaned (`PGRP_ORPHANED`): a terminal does
    /// not stop it.
    pub fn is_orphaned(&self, group: i32) -> bool {
        self.groups.get(&group).is_some_and(|g| g.orphaned)
    }

    /// Puts `pid` into group `group`, made in session `session` if it is
    /// not there.
    fn enter(&mut self, pid: i32, group: i32, session: i32) {
        if let Some(g) = self.groups.get_mut(&group) {
            g.members.insert(pid);
        } else {
            let g = Group {
                session,
                members: BTreeSet::from([pid]),
                orphaned: false,
                life: None,
            };
            self.groups.insert(group, g);
            self.name(group);
            self.name(session);
        }
        if let Some(n) = self.nodes.get_mut(&pid) {
            n.group = group;
        }
    }

    /// Takes `pid` out of its group, which goes with its last member
    /// (`leavepgrp`).
    fn leave(&mut self, pid: i32) {
        let (group, session) = self.group_of(pid);
        if let Some(g) = self.groups.get_mut(&group) {
            g.members.remove(&pid);
            if g.members.is_empty() {
                self.groups.remove(&group);
                self.unname(group);
                self.unname(session);
            }
        }
    }

    /// `isjobproc`: a parent `pid` could continue `group`: it is in another
    /// group of the session.
    fn minds(&self, pid: i32, group: i32) -> bool {
        let (g, session) = self.group_of(pid);
        g != group && self.session_of(group) == Some(session)
    }

    /// `jobc_parent`: who minds `pid`'s group for it: its real parent, or a
    /// reaper above once that is leaving. One that is `exiting` still
    /// counts.
    fn minder(&self, pid: i32, exiting: Option<i32>) -> i32 {
        let left = |p: i32| self.nodes.get(&p).is_some_and(|n| n.left_group);
        let mut up = self.real_parent(pid);
        if Some(up) == exiting {
            return up;
        }
        while up != INIT && left(up) {
            up = self.reaper_of(up).0;
        }
        up
    }

    /// The members of `group` somebody could continue it for.
    fn minded(&self, group: i32) -> impl Iterator<Item = i32> {
        let members = self.groups.get(&group).into_iter().flat_map(|g| &g.members);
        members.copied().filter(move |&m| {
            self.nodes.get(&m).is_some_and(|n| !n.left_group)
                && self.minds(self.minder(m, None), group)
        })
    }

    /// Whether a member of `group` but `without` has somebody to mind it.
    fn is_minded(&self, group: i32, without: Option<i32>) -> bool {
        self.minded(group).any(|m| Some(m) != without)
    }

    /// How many members of `group` have a parent that could continue it
    /// (`pgrp_calc_jobc`, `ki_jobc`).
    pub fn job_count(&self, group: i32) -> usize {
        self.minded(group).count()
    }

    fn set_orphaned(&mut self, group: i32, orphaned: bool) {
        if let Some(g) = self.groups.get_mut(&group) {
            g.orphaned = orphaned;
        }
    }

    /// `pid` exits, and keeps no group from being orphaned any more
    /// (`fixjobc_kill`): its own, or a child's. Those that are orphaned by
    /// it are returned: if a member is stopped, all are to be hung up and
    /// continued (`orphanpg`).
    pub fn leave_group(&mut self, pid: i32) -> Vec<i32> {
        let mut orphaned = Vec::new();
        let Some(n) = self.nodes.get_mut(&pid).filter(|n| !n.left_group) else {
            return orphaned;
        };
        n.left_group = true;
        let own = n.group;
        let children: Vec<i32> = n
            .children
            .values()
            .chain(n.orphans.values())
            .copied()
            .collect();
        if self.minds(self.minder(pid, None), own) && !self.is_minded(own, None) {
            orphaned.push(own);
        }
        // The groups its children are in, each with whether it was the one
        // to mind it.
        let mut groups: BTreeMap<i32, bool> = BTreeMap::new();
        for c in children {
            let g = self.group_of(c).0;
            let minded = self.minder(c, Some(pid)) == pid && self.minds(pid, g);
            *groups.entry(g).or_default() |= minded;
        }
        for (g, minded) in groups {
            if self.is_minded(g, None) {
                self.set_orphaned(g, false);
            } else if minded {
                orphaned.push(g);
            }
        }
        for &g in &orphaned {
            self.set_orphaned(g, true);
        }
        orphaned
    }

    /// `pid` leads a new session and group (`setsid`), unless its pid names
    /// a group already. The group it orphaned by leaving, if so.
    pub fn new_session(&mut self, pid: i32) -> Result<Option<i32>, Refused> {
        if self.groups.contains_key(&pid) {
            return Err(Refused);
        }
        Ok(self.move_to(pid, pid, pid))
    }

    /// `pid` enters group `group` of its session, a new one if that is its
    /// own pid (`setpgid`). A session's leader stays where it is. The group
    /// it orphaned by leaving, if so.
    pub fn set_group(&mut self, pid: i32, group: i32) -> Result<Option<i32>, Refused> {
        let (old, session) = self.group_of(pid);
        if pid == session {
            return Err(Refused);
        }
        match self.session_of(group) {
            None if group != pid => return Err(Refused),
            Some(s) if s != session => return Err(Refused),
            _ => {}
        }
        if group == old {
            return Ok(None);
        }
        Ok(self.move_to(pid, group, session))
    }

    /// `doenterpgrp`. Only who minds `pid` is asked, as FreeBSD does: a
    /// group it leaves a child in is orphaned too, though `pid` could now
    /// continue it. So is one that goes with `pid`, which may be stopped.
    fn move_to(&mut self, pid: i32, group: i32, session: i32) -> Option<i32> {
        let old = self.group_of(pid).0;
        let minder = self.minder(pid, None);
        let orphans = self.minds(minder, old) && !self.is_minded(old, Some(pid));
        self.set_orphaned(old, orphans || self.is_orphaned(old));
        self.leave(pid);
        self.enter(pid, group, session);
        if self.minds(minder, group) {
            self.set_orphaned(group, false);
        }
        orphans.then_some(old)
    }

    /// Takes `pid` out; `gone` gets its process, and whoever else has
    /// nobody left with it.
    fn remove(&mut self, pid: i32, gone: &mut Vec<P>) {
        self.abandon(pid, true, gone);
        self.forsake(pid);
        self.leave_reaper(pid);
        self.leave(pid);
        self.clear_orphan(pid);
        self.unlink(pid);
        if let Some(n) = self.nodes.remove(&pid) {
            gone.push(n.process);
        }
    }
}
