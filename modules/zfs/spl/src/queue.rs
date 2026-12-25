// SPDX-License-Identifier: BSD-2-Clause
//! The list of a task queue's tasks (docs/storage/zfs.md §4.2), threaded through the tasks themselves,
//! so that a task the caller owns (`taskq_dispatch_ent`) is queued with no allocation.
//!
//! Behavior reference: sys/kern/subr_taskqueue.c, for the order; `taskq(9F)` as OpenZFS calls
//! it.

use core::ffi::{c_int, c_void};
use core::ptr;

/// What a task runs.
pub type TaskFn = unsafe extern "C" fn(*mut c_void);

/// A queued or idle task, C's `taskq_ent_t`.
#[derive(Debug)]
#[repr(C)]
pub struct Entry {
    next: *mut Entry,
    prev: *mut Entry,
    /// What to run.
    pub func: Option<TaskFn>,
    /// And with what.
    pub arg: *mut c_void,
    /// The id it was dispatched under (`tqent_opaque[0]`).
    pub id: u64,
    /// Whether it is on a list.
    queued: u64,
    /// Whether the queue allocated it, and frees it.
    pub owned: u64,
    /// When a delayed task is due, in nanoseconds of uptime.
    pub due: u64,
}

impl Entry {
    /// An idle task.
    pub const fn new() -> Self {
        Self {
            next: ptr::null_mut(),
            prev: ptr::null_mut(),
            func: None,
            arg: ptr::null_mut(),
            id: 0,
            queued: 0,
            owned: 0,
            due: 0,
        }
    }

    /// A task of the queue's own that runs `func(arg)`.
    pub fn owned(func: TaskFn, arg: *mut c_void) -> Self {
        Self {
            func: Some(func),
            arg,
            owned: 1,
            ..Self::new()
        }
    }

    /// [`is_idle`](Entry::is_idle) of an entry another thread may be queueing.
    ///
    /// # Safety
    /// `e` points to an entry that lives for the call.
    pub unsafe fn is_idle_at(e: *const Entry) -> bool {
        // SAFETY: the caller's contract.
        unsafe { (&raw const (*e).queued).read_volatile() == 0 }
    }

    /// Whether it is on no list.
    pub fn is_idle(&self) -> bool {
        self.queued == 0
    }
}

impl Default for Entry {
    fn default() -> Self {
        Self::new()
    }
}

// C's `taskq_ent_t` is four words and `uint64_t[4]` (sys/taskq.h).
const _: () = assert!(size_of::<Entry>() == 64 && align_of::<Entry>() <= 8);

/// A list of tasks, in the order they are to run.
#[derive(Debug)]
pub struct List {
    head: *mut Entry,
    tail: *mut Entry,
}

impl List {
    /// An empty list.
    pub const fn new() -> Self {
        Self {
            head: ptr::null_mut(),
            tail: ptr::null_mut(),
        }
    }

    /// Whether nothing is on it.
    pub fn is_empty(&self) -> bool {
        self.head.is_null()
    }

    /// The first task, or null.
    pub fn first(&self) -> *mut Entry {
        self.head
    }

    /// Puts `e` before `at`, or last when `at` is null.
    ///
    /// # Safety
    /// `e` is valid, idle, and stays put until it is taken off; `at` is null or on this list;
    /// every task on the list is valid.
    unsafe fn insert(&mut self, e: *mut Entry, at: *mut Entry) {
        // SAFETY: per the contract.
        unsafe {
            let prev = if at.is_null() { self.tail } else { (*at).prev };
            (*e).next = at;
            (*e).prev = prev;
            (*e).queued = 1;
            if prev.is_null() {
                self.head = e;
            } else {
                (*prev).next = e;
            }
            if at.is_null() {
                self.tail = e;
            } else {
                (*at).prev = e;
            }
        }
    }

    /// Adds `e` to the back.
    ///
    /// # Safety
    /// As [`List::insert`].
    pub unsafe fn push_back(&mut self, e: *mut Entry) {
        // SAFETY: the caller's contract.
        unsafe { self.insert(e, ptr::null_mut()) };
    }

    /// Adds `e` to the front (`TQ_FRONT`).
    ///
    /// # Safety
    /// As [`List::insert`].
    pub unsafe fn push_front(&mut self, e: *mut Entry) {
        // SAFETY: the caller's contract; the head is on the list or null.
        unsafe { self.insert(e, self.head) };
    }

    /// Adds `e` to a list kept in order of when tasks are due, after those due no later.
    ///
    /// # Safety
    /// As [`List::insert`].
    pub unsafe fn push_due(&mut self, e: *mut Entry) {
        let mut at = self.head;
        // SAFETY: the tasks on the list and `e` are valid.
        unsafe {
            while !at.is_null() && (*at).due <= (*e).due {
                at = (*at).next;
            }
            self.insert(e, at);
        }
    }

    /// Takes `e` off.
    ///
    /// # Safety
    /// `e` is on this list, whose tasks are valid.
    pub unsafe fn remove(&mut self, e: *mut Entry) {
        // SAFETY: per the contract.
        unsafe {
            let (prev, next) = ((*e).prev, (*e).next);
            if prev.is_null() {
                self.head = next;
            } else {
                (*prev).next = next;
            }
            if next.is_null() {
                self.tail = prev;
            } else {
                (*next).prev = prev;
            }
            (*e).next = ptr::null_mut();
            (*e).prev = ptr::null_mut();
            (*e).queued = 0;
        }
    }

    /// The task with id `id`, or null.
    ///
    /// # Safety
    /// The tasks on the list are valid.
    pub unsafe fn find(&self, id: u64) -> *mut Entry {
        let mut at = self.head;
        // SAFETY: the tasks on the list are valid.
        unsafe {
            while !at.is_null() && (*at).id != id {
                at = (*at).next;
            }
        }
        at
    }

    /// Whether any task's id is `id` or less.
    ///
    /// # Safety
    /// As [`List::find`].
    pub unsafe fn has_up_to(&self, id: u64) -> bool {
        let mut at = self.head;
        // SAFETY: the tasks on the list are valid.
        unsafe {
            while !at.is_null() {
                if (*at).id <= id {
                    return true;
                }
                at = (*at).next;
            }
        }
        false
    }
}

impl Default for List {
    fn default() -> Self {
        Self::new()
    }
}

/// What C's `cv_timedwait` returns: -1 when the time passed, 0 when a signal interrupted it,
/// and 1 when it was woken.
#[must_use]
pub fn timed_wait_result(timed_out: bool, interrupted: bool) -> c_int {
    if interrupted {
        0
    } else if timed_out {
        -1
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::{Entry, List, timed_wait_result};
    use std::vec::Vec;

    fn entries(n: u64) -> Vec<Entry> {
        (1..=n).map(|id| Entry { id, ..Entry::new() }).collect()
    }

    fn drain(list: &mut List) -> Vec<u64> {
        let mut ids = Vec::new();
        while !list.is_empty() {
            let e = list.first();
            // SAFETY: the first task of a list whose tasks the test owns.
            unsafe {
                ids.push((*e).id);
                list.remove(e);
                assert!((*e).is_idle());
            }
        }
        ids
    }

    #[test]
    fn tasks_run_first_in_first_out_but_those_put_in_front() {
        let mut e = entries(4);
        let p = e.as_mut_ptr();
        let mut list = List::new();
        // SAFETY: the array outlives the list, and each task is put on it once.
        unsafe {
            list.push_back(p);
            list.push_back(p.add(1));
            list.push_front(p.add(2));
            list.push_back(p.add(3));
        }
        assert_eq!(drain(&mut list), [3, 1, 2, 4]);
    }

    #[test]
    fn a_task_is_taken_from_anywhere_and_put_back() {
        let mut e = entries(4);
        let p = e.as_mut_ptr();
        let mut list = List::new();
        // SAFETY: as above.
        unsafe {
            for i in 0..4 {
                list.push_back(p.add(i));
            }
            let second = list.find(2);
            list.remove(second);
            assert!(list.find(2).is_null());
            assert!(list.has_up_to(1));
            list.remove(list.find(1));
            assert!(!list.has_up_to(2));
            assert!(list.has_up_to(3));
            list.remove(list.find(4));
            list.push_back(second);
        }
        assert_eq!(drain(&mut list), [3, 2]);
    }

    #[test]
    fn delayed_tasks_are_kept_by_when_they_are_due() {
        let mut e = entries(4);
        for (e, due) in e.iter_mut().zip([30, 10, 20, 10]) {
            e.due = due;
        }
        let p = e.as_mut_ptr();
        let mut list = List::new();
        // SAFETY: as above.
        unsafe {
            for i in 0..4 {
                list.push_due(p.add(i));
            }
        }
        assert_eq!(drain(&mut list), [2, 4, 3, 1]);
    }

    #[test]
    fn a_timed_wait_says_how_it_ended() {
        assert_eq!(timed_wait_result(true, false), -1);
        assert_eq!(timed_wait_result(false, false), 1);
        assert_eq!(timed_wait_result(false, true), 0);
        assert_eq!(timed_wait_result(true, true), 0);
    }
}
