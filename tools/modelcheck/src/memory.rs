// SPDX-License-Identifier: BSD-2-Clause
//! The memory model: locations, their stores, and what threads have seen.

use std::sync::atomic::Ordering;

/// Threads of a run, the one that sets up and finishes (0) included.
pub(crate) const MAX_THREADS: usize = 5;

/// How far a thread has seen.
#[derive(Clone, Debug, Default)]
pub(crate) struct View {
    /// For each location, the store seen last ([`Store::id`]); a location
    /// past the end is at its initial value, id 0.
    seen: Vec<u32>,
    /// What happens before this point: each thread's clock. Data races are
    /// judged by it, and sequentially consistent fences do not carry it.
    pub(crate) clock: [u32; MAX_THREADS],
}

impl View {
    fn seen(&self, loc: usize) -> u32 {
        self.seen.get(loc).copied().unwrap_or(0)
    }

    fn see(&mut self, loc: usize, id: u32) {
        if self.seen.len() <= loc {
            self.seen.resize(loc + 1, 0);
        }
        self.seen[loc] = id;
    }
}

#[derive(Debug)]
struct Store {
    id: u32,
    value: u64,
    /// What reading it with acquire shows.
    view: View,
    /// Made by a read-modify-write, of the store just before it: nothing may
    /// come between.
    rmw: bool,
}

/// An atomic location: its stores in modification order.
#[derive(Debug)]
struct Place {
    stores: Vec<Store>,
    next_id: u32,
}

impl Place {
    fn position(&self, id: u32) -> usize {
        self.stores
            .iter()
            .position(|s| s.id == id)
            .expect("a view names a store that exists")
    }
}

#[derive(Clone, Debug, Default)]
struct Thread {
    view: View,
    /// What an acquire fence would add: the views of what relaxed loads read.
    unacquired: View,
    /// The view at the last release fence, which relaxed stores carry.
    released: View,
}

/// All of a run's memory.
#[derive(Debug, Default)]
pub(crate) struct Memory {
    places: Vec<Place>,
    threads: [Thread; MAX_THREADS],
    /// The global view of sequentially consistent operations (`seen` only).
    sc: View,
}

fn acquires(order: Ordering) -> bool {
    matches!(
        order,
        Ordering::Acquire | Ordering::AcqRel | Ordering::SeqCst
    )
}

fn releases(order: Ordering) -> bool {
    matches!(
        order,
        Ordering::Release | Ordering::AcqRel | Ordering::SeqCst
    )
}

impl Memory {
    pub(crate) fn add_place(&mut self, initial: u64) -> usize {
        self.places.push(Place {
            stores: vec![Store {
                id: 0,
                value: initial,
                view: View::default(),
                rmw: false,
            }],
            next_id: 1,
        });
        self.places.len() - 1
    }

    /// Adds what `from` has seen to `to`.
    fn join_seen(places: &[Place], to: &mut View, from: &View) {
        for (loc, &id) in from.seen.iter().enumerate() {
            let place = &places[loc];
            if place.position(id) > place.position(to.seen(loc)) {
                to.see(loc, id);
            }
        }
    }

    fn join(places: &[Place], to: &mut View, from: &View) {
        Self::join_seen(places, to, from);
        for (a, b) in to.clock.iter_mut().zip(from.clock) {
            *a = (*a).max(b);
        }
    }

    pub(crate) fn clock(&self, t: usize) -> [u32; MAX_THREADS] {
        self.threads[t].view.clock
    }

    /// What `t` does from here on is after everything it has published.
    fn tick(&mut self, t: usize) {
        self.threads[t].view.clock[t] += 1;
    }

    /// `child` starts, after everything `parent` has done.
    pub(crate) fn start(&mut self, parent: usize, child: usize) {
        let view = self.threads[parent].view.clone();
        self.threads[child].view = view;
        self.tick(child);
        self.tick(parent);
    }

    /// `child` has finished, and `parent` knows it.
    pub(crate) fn finish(&mut self, parent: usize, child: usize) {
        let from = self.threads[child].view.clone();
        Self::join(&self.places, &mut self.threads[parent].view, &from);
    }

    /// `t` sees every store made so far, as it will in the end.
    pub(crate) fn see_all(&mut self, t: usize) {
        for (loc, place) in self.places.iter().enumerate() {
            let last = place.stores.last().expect("the initial store").id;
            self.threads[t].view.see(loc, last);
        }
    }

    /// The first position in `loc` that `t` may still read.
    fn floor(&self, t: usize, loc: usize, sc: bool) -> usize {
        let place = &self.places[loc];
        let own = place.position(self.threads[t].view.seen(loc));
        if sc {
            own.max(place.position(self.sc.seen(loc)))
        } else {
            own
        }
    }

    /// The stores a load may read, the newest first.
    pub(crate) fn readable(&self, t: usize, loc: usize, order: Ordering) -> Vec<usize> {
        let floor = self.floor(t, loc, order == Ordering::SeqCst);
        (floor..self.places[loc].stores.len()).rev().collect()
    }

    /// Whether a read-modify-write may read the store at `at`: it is the
    /// last, or what follows is no read-modify-write of it.
    pub(crate) fn modifiable(&self, loc: usize, at: usize) -> bool {
        self.places[loc].stores.get(at + 1).is_none_or(|s| !s.rmw)
    }

    pub(crate) fn value(&self, loc: usize, at: usize) -> u64 {
        self.places[loc].stores[at].value
    }

    /// How many stores are newer than the one at `at`.
    pub(crate) fn newer(&self, loc: usize, at: usize) -> usize {
        self.places[loc].stores.len() - 1 - at
    }

    /// Where a store may go in modification order, the end first.
    pub(crate) fn writable(&self, t: usize, loc: usize, order: Ordering) -> Vec<usize> {
        let floor = self.floor(t, loc, order == Ordering::SeqCst);
        let stores = &self.places[loc].stores;
        (floor + 1..=stores.len())
            .rev()
            .filter(|&at| stores.get(at).is_none_or(|s| !s.rmw))
            .collect()
    }

    pub(crate) fn load(&mut self, t: usize, loc: usize, at: usize, order: Ordering) -> u64 {
        let store = &self.places[loc].stores[at];
        let (id, value, from) = (store.id, store.value, store.view.clone());
        let thread = &mut self.threads[t];
        thread.view.see(loc, id);
        let to = if acquires(order) {
            &mut thread.view
        } else {
            &mut thread.unacquired
        };
        Self::join(&self.places, to, &from);
        if order == Ordering::SeqCst {
            self.sc.see(loc, id);
        }
        value
    }

    /// Puts a store at `at`. One by a read-modify-write goes just after the
    /// store it read, and carries that one's view on.
    pub(crate) fn store(
        &mut self,
        t: usize,
        loc: usize,
        at: usize,
        value: u64,
        order: Ordering,
        rmw: bool,
    ) {
        let thread = &self.threads[t];
        let mut view = if releases(order) {
            thread.view.clone()
        } else {
            thread.released.clone()
        };
        if rmw {
            Self::join(
                &self.places,
                &mut view,
                &self.places[loc].stores[at - 1].view,
            );
        }
        let place = &mut self.places[loc];
        let id = place.next_id;
        place.next_id += 1;
        view.see(loc, id);
        place.stores.insert(
            at,
            Store {
                id,
                value,
                view,
                rmw,
            },
        );
        self.threads[t].view.see(loc, id);
        if order == Ordering::SeqCst {
            self.sc.see(loc, id);
        }
        self.tick(t);
    }

    pub(crate) fn fence(&mut self, t: usize, order: Ordering) {
        let thread = &mut self.threads[t];
        if acquires(order) {
            Self::join(&self.places, &mut thread.view, &thread.unacquired);
        }
        if order == Ordering::SeqCst {
            Self::join_seen(&self.places, &mut thread.view, &self.sc);
            self.sc.seen.clone_from(&thread.view.seen);
        }
        if releases(order) {
            thread.released = thread.view.clone();
            self.tick(t);
        }
    }
}
