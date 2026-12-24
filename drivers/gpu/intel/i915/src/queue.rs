// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Which contexts an engine runs (`intel_execlists_submission.c`). The engine
//! takes a list of two; it tells when it has taken a list, and when it is done
//! with a context and goes on to the next. Whoever is not in a list waits
//! here. Contexts of equal priority take turns.
//!
//! Nothing here allocates or frees but [`Queue::swap_room`]'s caller, so that
//! an interrupt handler may use it.

use alloc::vec::Vec;

/// A context's place here.
pub type Slot = usize;

/// The number of the last job of a context that is done, as the engine stored
/// it.
pub trait Progress {
    fn stored(&self) -> u32;
}

impl<P: Progress> Progress for alloc::sync::Arc<P> {
    fn stored(&self) -> u32 {
        (**self).stored()
    }
}

/// Whether job `number` is done when `stored` is the last that is.
#[must_use]
pub const fn done(stored: u32, number: u32) -> bool {
    stored.wrapping_sub(number).cast_signed() >= 0
}

/// How far a context's ring is filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Filled {
    /// The number of the last job.
    number: u32,
    /// Where it ends in the ring, and where the spare bytes after it do.
    end: u32,
    spare: u32,
}

/// A context and what is known of it.
#[derive(Debug)]
pub struct Entry<C> {
    pub context: C,
    priority: i32,
    filled: Option<Filled>,
    /// The end the engine was last told.
    told: Option<u32>,
    /// Lower is earlier.
    turn: u64,
    /// It is not to run any more, whatever it has.
    barred: bool,
    /// Up to this job it has this priority, if that is higher: somebody of it waits for the job.
    raised: Option<(u32, i32)>,
    /// Whether it is in the queue's list of those with work, and who comes after it there.
    listed: bool,
    next: Option<Slot>,
}

impl<C: Progress> Entry<C> {
    fn has_work(&self) -> bool {
        !self.barred
            && self
                .filled
                .is_some_and(|f| !done(self.context.stored(), f.number))
    }

    fn rank(&self) -> i32 {
        match self.raised {
            Some((job, p)) if !done(self.context.stored(), job) => self.priority.max(p),
            _ => self.priority,
        }
    }

    /// Whether the engine knows of all of it.
    fn is_told(&self) -> bool {
        self.filled
            .is_none_or(|f| self.told == Some(f.end) || self.told == Some(f.spare))
    }
}

/// One context of a list for the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Told {
    pub slot: Slot,
    /// Run its ring up to here.
    pub tail: u32,
    /// Load it anew, even if it runs: the end is not a new one.
    pub reload: bool,
}

/// The engine tells of something it was not given: it needs a reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfStep;

/// The contexts of one engine.
#[derive(Debug)]
pub struct Queue<C> {
    entries: Vec<Option<Entry<C>>>,
    /// How many there are, and a place before which none is free.
    count: usize,
    free: Slot,
    /// The first of those with work, in no order; some may be done by now. There can be tens of
    /// thousands without.
    busy: Option<Slot>,
    /// What the engine runs, and what comes after.
    running: [Option<Slot>; 2],
    /// A list it has not taken yet.
    given: Option<[Option<Slot>; 2]>,
    clock: u64,
}

impl<C> Default for Queue<C> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            count: 0,
            free: 0,
            busy: None,
            running: [None; 2],
            given: None,
            clock: 0,
        }
    }
}

impl<C: Progress> Queue<C> {
    /// The capacity a vector for [`Queue::swap_room`] must have before another
    /// context can be added; `None` if there is room.
    #[must_use]
    pub fn wants_room(&self) -> Option<usize> {
        let full = self.count == self.entries.capacity();
        full.then(|| (self.entries.len() * 2).max(16))
    }

    /// Moves into `room`, which is empty; the old memory is to be dropped
    /// where that is allowed. Does nothing if `room` is too small.
    #[must_use]
    pub fn swap_room(&mut self, mut room: Vec<Option<Entry<C>>>) -> Vec<Option<Entry<C>>> {
        if room.is_empty() && room.capacity() > self.entries.len() {
            room.append(&mut self.entries);
            core::mem::swap(&mut room, &mut self.entries);
        }
        room
    }

    /// Adds a context without work; gives it back if there is no room.
    ///
    /// # Errors
    ///
    /// The context.
    pub fn add(&mut self, context: C, priority: i32) -> Result<Slot, C> {
        let entry = Some(Entry {
            context,
            priority,
            filled: None,
            told: None,
            turn: 0,
            barred: false,
            raised: None,
            listed: false,
            next: None,
        });
        let after = self.entries.iter().skip(self.free);
        let n = self.free + after.take_while(|e| e.is_some()).count();
        self.free = n;
        if let Some(e) = self.entries.get_mut(n) {
            *e = entry;
        } else if self.entries.len() < self.entries.capacity() {
            self.entries.push(entry);
        } else {
            return entry.map_or(Ok(0), |e| Err(e.context));
        }
        self.count += 1;
        self.free += 1;
        Ok(n)
    }

    /// Takes a context out, unless the engine has it still. The caller drops
    /// it.
    pub fn remove(&mut self, slot: Slot) -> Option<Entry<C>> {
        if self.has(slot) {
            return None;
        }
        if self.entry(slot)?.listed {
            self.sort_out(|n, e| n != slot && e.has_work());
        }
        let entry = self.entries.get_mut(slot)?.take()?;
        self.count -= 1;
        self.free = self.free.min(slot);
        while let Some(None) = self.entries.last() {
            self.entries.pop();
        }
        Some(entry)
    }

    /// Those that may have work.
    fn busy(&self) -> impl Iterator<Item = (Slot, &Entry<C>)> {
        let mut at = self.busy;
        core::iter::from_fn(move || {
            let slot = at?;
            let e = self.entries.get(slot)?.as_ref()?;
            at = e.next;
            Some((slot, e))
        })
    }

    /// Leaves in that list whom `stays` says.
    fn sort_out(&mut self, stays: impl Fn(Slot, &Entry<C>) -> bool) {
        let mut at = self.busy.take();
        while let Some(slot) = at {
            let first = self.busy;
            let Some(e) = self.entry(slot) else { break };
            at = e.next.take();
            e.listed = stays(slot, e);
            if e.listed {
                e.next = first;
                self.busy = Some(slot);
            }
        }
    }

    /// Whether the engine has the context, or was given it.
    #[must_use]
    pub fn has(&self, slot: Slot) -> bool {
        let given = self.given.iter().flatten();
        self.running.iter().chain(given).any(|s| *s == Some(slot))
    }

    #[must_use]
    pub fn context(&self, slot: Slot) -> Option<&C> {
        self.entries.get(slot)?.as_ref().map(|e| &e.context)
    }

    pub fn contexts(&self) -> impl Iterator<Item = (Slot, &C)> {
        self.contexts_from(0)
    }

    /// Those at `first` and after it.
    pub fn contexts_from(&self, first: Slot) -> impl Iterator<Item = (Slot, &C)> {
        let all = self.entries.iter().enumerate().skip(first);
        all.filter_map(|(n, e)| Some((n, &e.as_ref()?.context)))
    }

    fn entry(&mut self, slot: Slot) -> Option<&mut Entry<C>> {
        self.entries.get_mut(slot)?.as_mut()
    }

    fn later(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    pub fn set_priority(&mut self, slot: Slot, priority: i32) {
        if let Some(e) = self.entry(slot) {
            e.priority = priority;
        }
    }

    #[must_use]
    pub fn priority(&self, slot: Slot) -> Option<i32> {
        self.entries.get(slot)?.as_ref().map(Entry::rank)
    }

    /// Somebody of `priority` waits for job `number` of the context, which until then is as
    /// important. Whether that is news.
    pub fn raise(&mut self, slot: Slot, number: u32, priority: i32) -> bool {
        let Some(e) = self.entry(slot).filter(|e| priority > e.priority) else {
            return false;
        };
        let stored = e.context.stored();
        if done(stored, number) {
            return false;
        }
        // For two at once, up to the later one and as high as the higher: a ring keeps its order.
        let wish = match e.raised {
            Some((job, p)) if !done(stored, job) => {
                let last = if done(job, number) { job } else { number };
                (last, p.max(priority))
            }
            _ => (number, priority),
        };
        e.raised.replace(wish) != Some(wish)
    }

    /// The engine is to leave the context, for good. It does once it is given another.
    pub fn bar(&mut self, slot: Slot) {
        if let Some(e) = self.entry(slot) {
            e.barred = true;
        }
    }

    #[must_use]
    pub fn is_barred(&self, slot: Slot) -> bool {
        let entry = self.entries.get(slot).and_then(Option::as_ref);
        entry.is_some_and(|e| e.barred)
    }

    /// The context's ring has job `number`, up to `end`, and the spare bytes
    /// after it up to `spare`.
    pub fn fill(&mut self, slot: Slot, number: u32, end: u32, spare: u32) {
        let turn = self.later();
        let first = self.busy;
        let Some(e) = self.entry(slot) else { return };
        if !e.has_work() {
            e.turn = turn;
        }
        e.filled = Some(Filled { number, end, spare });
        if !e.listed {
            e.listed = true;
            e.next = first;
            self.busy = Some(slot);
        }
    }

    /// Takes an event of the engine (`gen8_csb_parse`, `process_csb`).
    ///
    /// # Errors
    ///
    /// [`OutOfStep`].
    pub fn event(&mut self, status: u32) -> Result<(), OutOfStep> {
        const WAS_IDLE: u32 = 1 << 0;
        const PREEMPTED: u32 = 1 << 1;
        if status & (WAS_IDLE | PREEMPTED) != 0 {
            self.running = self.given.take().ok_or(OutOfStep)?;
        } else {
            self.running[0].ok_or(OutOfStep)?;
            self.running = [self.running[1], None];
        }
        Ok(())
    }

    /// The two that should run, the first now.
    fn best(&self) -> [Option<Slot>; 2] {
        let mut best = [None; 2];
        let key = |n: Slot| {
            let e = self.entries[n].as_ref();
            e.map(|e| (core::cmp::Reverse(e.rank()), e.turn))
        };
        for (n, _) in self.busy().filter(|(_, e)| e.has_work()) {
            let before = |other: Option<Slot>| other.is_none_or(|o| key(n) < key(o));
            if before(best[0]) {
                best = [Some(n), best[0]];
            } else if before(best[1]) {
                best[1] = Some(n);
            }
        }
        best
    }

    /// The next list for the engine, if it is to have another. It counts as
    /// given; the caller writes the ends into the contexts' images and submits
    /// it.
    pub fn next_list(&mut self) -> Option<[Option<Told>; 2]> {
        if self.given.is_some() {
            return None;
        }
        self.sort_out(|_, e| e.has_work());
        let best = self.best();
        best[0]?;
        let has_work = |s: &Slot| self.entries[*s].as_ref().is_some_and(Entry::has_work);
        let mut now = self.running.iter().flatten().copied().filter(has_work);
        let now = [now.next(), now.next()];
        let told = |s: &Slot| self.entries[*s].as_ref().is_some_and(Entry::is_told);
        if now == best && best.iter().flatten().all(told) {
            return None;
        }
        self.given = Some(best);
        Some(best.map(|s| s.and_then(|s| self.tell(s))))
    }

    fn tell(&mut self, slot: Slot) -> Option<Told> {
        let e = self.entry(slot)?;
        let f = e.filled?;
        // Never the same end twice (`WaIdleLiteRestore`).
        let (tail, reload) = if e.told == Some(f.spare) {
            (f.spare, true)
        } else if e.told == Some(f.end) {
            (f.spare, false)
        } else {
            (f.end, false)
        };
        e.told = Some(tail);
        Some(Told { slot, tail, reload })
    }

    /// The running context's time is up. Whether somebody else is to have the
    /// engine now: then [`Queue::next_list`] has a list.
    pub fn turn_over(&mut self) -> bool {
        let Some(first) = self.running[0].filter(|_| self.given.is_none()) else {
            return false;
        };
        if !self.others_wait() {
            return false;
        }
        let turn = self.later();
        if let Some(e) = self.entry(first) {
            e.turn = turn;
        }
        true
    }

    /// Whether another context of the same priority or a higher one waits for
    /// the running one's turn to end.
    #[must_use]
    pub fn others_wait(&self) -> bool {
        let running = self.running[0].and_then(|s| self.entries[s].as_ref().map(|e| (s, e)));
        running.is_some_and(|(s, r)| {
            self.busy()
                .any(|(n, e)| n != s && e.rank() >= r.rank() && e.has_work())
        })
    }

    /// Whether contexts have to take turns, as soon as the engine has them.
    #[must_use]
    pub fn is_shared(&self) -> bool {
        let priority = |s: Option<Slot>| self.entries[s?].as_ref().map(Entry::rank);
        let [first, second] = self.best().map(priority);
        first.is_some() && first == second
    }

    /// The context the engine runs, as far as it has told.
    #[must_use]
    pub fn running(&self) -> Option<Slot> {
        self.running[0]
    }

    /// Whether a list was given and not taken.
    #[must_use]
    pub fn is_given(&self) -> bool {
        self.given.is_some()
    }

    /// Whether the engine has nothing, and has saved all contexts.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.running == [None; 2] && self.given.is_none()
    }

    /// Whether the context has work.
    #[must_use]
    pub fn waits(&self, slot: Slot) -> bool {
        let entry = self.entries.get(slot).and_then(Option::as_ref);
        entry.is_some_and(Entry::has_work)
    }

    /// Whether any context has work.
    #[must_use]
    pub fn has_work(&self) -> bool {
        self.busy().any(|(_, e)| e.has_work())
    }

    /// The engine was reset: it has nothing, and knows nothing.
    pub fn forget(&mut self) {
        self.running = [None; 2];
        self.given = None;
        for e in self.entries.iter_mut().flatten() {
            e.told = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::rc::Rc;
    use core::cell::Cell;

    #[derive(Clone, Debug, Default)]
    struct Context(Rc<Cell<u32>>);

    impl Progress for Context {
        fn stored(&self) -> u32 {
            self.0.get()
        }
    }

    const TAKEN: u32 = 1 << 1;
    const FROM_IDLE: u32 = 1 << 0;
    const FINISHED: u32 = 1 << 4 | 1 << 2;

    fn queue(priorities: &[i32]) -> (Queue<Context>, Vec<Context>) {
        let mut q = Queue::default();
        let room = q.wants_room().unwrap();
        assert!(q.swap_room(Vec::with_capacity(room)).is_empty());
        let all = priorities.iter().map(|p| {
            let c = Context::default();
            q.add(c.clone(), *p).unwrap();
            c
        });
        let all = all.collect();
        (q, all)
    }

    fn slots(list: Option<[Option<Told>; 2]>) -> [Option<Slot>; 2] {
        list.unwrap().map(|t| t.map(|t| t.slot))
    }

    #[test]
    fn a_context_is_as_important_as_who_waits_for_it() {
        let (mut q, c) = queue(&[-5, 0]);
        q.fill(0, 1, 100, 108);
        q.fill(1, 1, 100, 108);
        assert!(q.raise(0, 1, 9));
        // Not lowered by one that matters less.
        assert!(!q.raise(0, 1, 3));
        // A later job keeps it after the first is done.
        q.fill(0, 2, 200, 208);
        assert!(q.raise(0, 2, 9));
        assert_eq!(q.priority(0), Some(9));
        assert_eq!(slots(q.next_list()), [Some(0), Some(1)]);
        c[0].0.set(1);
        assert_eq!(q.priority(0), Some(9));
        c[0].0.set(2);
        assert_eq!(q.priority(0), Some(-5));
    }

    #[test]
    fn a_barred_context_makes_way() {
        let (mut q, _c) = queue(&[0, 9]);
        q.fill(0, 1, 100, 108);
        assert_eq!(slots(q.next_list()), [Some(0), None]);
        q.event(FROM_IDLE).unwrap();
        q.bar(0);
        assert!(q.is_barred(0) && !q.is_barred(1));
        // It has it until there is something else to do.
        assert!(!q.has_work() && q.next_list().is_none() && q.has(0));
        q.fill(1, 1, 100, 108);
        assert_eq!(slots(q.next_list()), [Some(1), None]);
        q.event(TAKEN).unwrap();
        assert!(!q.has(0) && q.remove(0).is_some());
    }

    #[test]
    fn one_after_the_other() {
        let (mut q, c) = queue(&[0, 0, 0]);
        assert!(q.next_list().is_none());
        q.fill(0, 1, 100, 108);
        assert_eq!(slots(q.next_list()), [Some(0), None]);
        // It must take one list before it gets another.
        q.fill(1, 1, 100, 108);
        q.fill(2, 1, 100, 108);
        assert!(q.next_list().is_none());
        q.event(FROM_IDLE).unwrap();
        let list = q.next_list().unwrap();
        // The first is told an end it does not know yet.
        let told = |slot, tail, reload| Some(Told { slot, tail, reload });
        assert_eq!(list, [told(0, 108, false), told(1, 100, false)]);
        q.event(TAKEN).unwrap();
        assert!(q.next_list().is_none());
        c[0].0.set(1);
        q.event(FINISHED).unwrap();
        assert_eq!(q.running(), Some(1));
        let list = q.next_list().unwrap();
        assert_eq!(list, [told(1, 108, false), told(2, 100, false)]);
        q.event(TAKEN).unwrap();
        c[1].0.set(1);
        q.event(FINISHED).unwrap();
        c[2].0.set(1);
        q.event(FINISHED).unwrap();
        assert!(q.is_idle() && !q.has_work());
        assert_eq!(q.event(FINISHED), Err(OutOfStep));
        assert_eq!(q.event(TAKEN), Err(OutOfStep));
    }

    #[test]
    fn turns_and_priorities() {
        let (mut q, _c) = queue(&[0, 0, 0, 5]);
        for s in 0..3 {
            q.fill(s, 1, 100, 108);
        }
        assert_eq!(slots(q.next_list()), [Some(0), Some(1)]);
        q.event(FROM_IDLE).unwrap();
        assert!(q.next_list().is_none() && q.others_wait() && q.is_shared());
        assert!(q.turn_over());
        assert_eq!(slots(q.next_list()), [Some(1), Some(2)]);
        // Not before the engine has taken it.
        assert!(!q.turn_over());
        q.event(TAKEN).unwrap();
        q.fill(3, 1, 100, 108);
        assert_eq!(slots(q.next_list()), [Some(3), Some(1)]);
        q.event(TAKEN).unwrap();
        // The important one has nobody to share with.
        assert!(!q.others_wait() && !q.is_shared() && !q.turn_over());
        q.set_priority(3, -5);
        assert_eq!(slots(q.next_list()), [Some(1), Some(2)]);
    }

    #[test]
    fn never_the_same_end_twice() {
        let (mut q, _c) = queue(&[0, 1]);
        q.fill(0, 1, 100, 108);
        q.next_list().unwrap();
        q.event(FROM_IDLE).unwrap();
        for (n, want) in [(1, (108, false)), (2, (108, true)), (3, (108, true))] {
            q.fill(1, n, 100 * n, 100 * n + 8);
            let list = q.next_list().unwrap();
            assert_eq!(list[1].map(|t| (t.tail, t.reload)), Some(want));
            q.event(TAKEN).unwrap();
        }
        q.forget();
        let list = q.next_list().unwrap();
        assert_eq!(list[1].map(|t| (t.tail, t.reload)), Some((100, false)));
    }

    #[test]
    fn leaving() {
        let (mut q, c) = queue(&[0; 16]);
        assert_eq!(q.wants_room(), Some(32));
        assert!(q.add(Context::default(), 0).is_err());
        let old = q.swap_room(Vec::with_capacity(32));
        assert!(old.is_empty());
        assert_eq!(q.add(Context::default(), 0).ok(), Some(16));
        q.fill(3, 1, 8, 16);
        q.next_list().unwrap();
        assert!(q.remove(3).is_none());
        q.event(FROM_IDLE).unwrap();
        c[3].0.set(1);
        assert!(q.remove(3).is_none());
        q.event(FINISHED).unwrap();
        assert!(q.remove(3).is_some());
        assert_eq!(q.add(Context::default(), 0).ok(), Some(3));
    }

    #[test]
    fn many_come_and_go() {
        let (mut q, c) = queue(&[0; 4]);
        q.fill(1, 1, 100, 108);
        q.fill(3, 1, 100, 108);
        while q.count < 1000 {
            if let Some(n) = q.wants_room() {
                drop(q.swap_room(Vec::with_capacity(n)));
            }
            q.add(Context::default(), 0).unwrap();
        }
        // One with work goes, and one without.
        assert!(q.remove(3).is_some() && q.remove(2).is_some() && q.remove(2).is_none());
        assert_eq!(q.busy().map(|(n, _)| n).collect::<Vec<_>>(), [1]);
        for n in 4..1000 {
            assert!(q.remove(n).is_some());
        }
        // Nothing is left of them, and the free places are found again.
        assert_eq!((q.entries.len(), q.count), (2, 2));
        assert_eq!(q.contexts_from(1).count(), 1);
        for n in 2..5 {
            assert_eq!(q.add(Context::default(), 0).ok(), Some(n));
        }
        c[1].0.set(1);
        assert!(!q.has_work() && q.next_list().is_none() && q.busy.is_none());
        q.fill(4, 1, 100, 108);
        assert_eq!(slots(q.next_list()), [Some(4), None]);
    }

    /// An engine that runs contexts by the lists alone, against numbers from a
    /// generator: every job is done, in each context's order.
    #[test]
    fn everything_runs() {
        let (mut q, c) = queue(&[0, 0, 1, 2, 0]);
        let mut seed = 7u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % n
        };
        let mut wanted = [0u32; 5];
        type List = Vec<(Slot, u32)>;
        let mut lists: (List, Option<List>) = (List::new(), None);
        for step in 0..200_000 {
            if step < 100_000 && random(3) == 0 {
                let s = random(5) as usize;
                wanted[s] += 1;
                q.fill(s, wanted[s], wanted[s] * 16, wanted[s] * 16 + 8);
            }
            if random(4) == 0 {
                q.turn_over();
            }
            if let Some(list) = q.next_list() {
                assert!(lists.1.is_none());
                lists.1 = Some(list.iter().flatten().map(|t| (t.slot, t.tail)).collect());
            }
            match random(3) {
                // The engine takes the list it was given.
                0 => {
                    if let Some(new) = lists.1.take() {
                        let idle = lists.0.is_empty();
                        lists.0 = new;
                        q.event(if idle { FROM_IDLE } else { TAKEN }).unwrap();
                    }
                }
                _ if lists.0.is_empty() => {}
                // Or does a job, or is through with a context.
                _ => {
                    let (s, tail) = lists.0[0];
                    let n = c[s].0.get();
                    if n < tail / 16 {
                        c[s].0.set(n + 1);
                    } else {
                        lists.0.remove(0);
                        q.event(FINISHED).unwrap();
                    }
                }
            }
        }
        for (c, w) in c.iter().zip(wanted) {
            assert_eq!(c.0.get(), w);
        }
        assert!(q.is_idle());
    }
}
