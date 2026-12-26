// SPDX-License-Identifier: BSD-2-Clause
//! What holds a process's threads back: a stop, by a signal or for a
//! debugger, and one thread's wish to be alone (`thread_single`); and what
//! the process's parent has yet to hear of it.
//!
//! A [`Job`] says what a thread must do ([`suspension`](Job::suspension))
//! and what follows from a change; the kernel, which keeps it locked,
//! interrupts, parks and wakes the threads. Those that wait count as
//! *parked* (`p_suspcount`), and a stop is complete, so that the parent
//! hears of it, once every thread is.
//!
//! Behavior reference: sys/kern/kern_thread.c, sys/kern/kern_sig.c,
//! sys/kern/kern_exit.c.

use abi::resource::{WCONTINUED, WNOWAIT, WTRAPPED, WUNTRACED};
use abi::signal::SIGCONT;

#[cfg(test)]
mod tests;

/// Job control and suspension of one process.
#[derive(Clone, Copy, Debug, Default)]
pub struct Job {
    stop: Option<Stop>,
    /// A continue `wait4(WCONTINUED)` has not reported (`P_CONTINUED`).
    continued: bool,
    /// Single-threading in progress (`P_STOPPED_SINGLE`).
    single: Option<Single>,
    /// Threads parked at the boundary or in a sleep (`p_suspcount`).
    parked: usize,
}

/// A stopped process (`P_STOPPED_SIG`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stop {
    /// The signal that stopped it (`p_xsig`).
    pub sig: u32,
    /// The stop is for the debugger (`P_STOPPED_TRACE`).
    pub trace: bool,
    /// Every thread parked, and the parent has been told.
    complete: bool,
    /// A wait has reported it (`P_WAITED`).
    waited: bool,
}

/// Single-threading (FreeBSD's `thread_single` modes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The other threads leave (`SINGLE_EXIT`).
    Exit,
    /// The other threads park at the user boundary (`SINGLE_BOUNDARY`).
    Boundary,
}

#[derive(Clone, Copy, Debug)]
struct Single {
    /// The thread that wants to be alone.
    by: i32,
    mode: Mode,
}

/// What holds a thread back at the boundary or in a sleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suspension {
    /// Nothing.
    None,
    /// The process is stopped: park, in place in a sleep.
    Stop,
    /// Another thread is single-threading: at the boundary, leave (`Exit`)
    /// or park (`Boundary`); a sleep ends with `EINTR` or `ERESTART` to get
    /// there.
    Single(Mode),
}

/// What a debugger wants of a thread, as its suspension depends on it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Debugged {
    /// It is held (`PT_SUSPEND`, `TDB_SUSPEND`).
    pub held: bool,
    /// It is reporting its exit (`TDB_EXIT`).
    pub exiting: bool,
}

/// What follows once a thread has parked or left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// The stop is complete: the parent is to be told, once.
    pub tell: Option<Stop>,
    /// The thread that wants to be alone is to look again.
    pub wake_single: bool,
}

/// What [`Job::single`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alone {
    /// The process has no other thread.
    Already,
    /// The others are to be woken and interrupted, and waited for
    /// ([`Job::is_alone`]).
    Wait,
    /// Another thread wants to be alone: the caller goes back to the
    /// boundary, where it parks or leaves.
    Another,
}

/// What a signal that ends stops did ([`Job::resume`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resumed {
    /// The process was not stopped.
    No,
    /// It goes on: its threads are to be woken.
    Quietly,
    /// It goes on, and its parent is to be told (`childproc_continued`).
    Told,
}

/// News of a live process for a wait (`report_alive_proc`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    /// Stopped by the signal, for a debugger that asked with `WTRAPPED`.
    Trapped(u32),
    Stopped(u32),
    Continued,
}

impl Report {
    /// The status `wait4` gives (`W_STOPCODE`, or `SIGCONT`'s number).
    pub fn status(self) -> i32 {
        match self {
            Self::Trapped(sig) | Self::Stopped(sig) => (sig.cast_signed() << 8) | 0o177,
            Self::Continued => SIGCONT.cast_signed(),
        }
    }
}

impl Job {
    /// The stop in progress.
    pub fn stop(&self) -> Option<Stop> {
        self.stop
    }

    /// Whether the process is stopped.
    pub fn is_stopped(&self) -> bool {
        self.stop.is_some()
    }

    /// Whether it is stopped by a signal, not for its debugger
    /// (`P_SHOULDSTOP(p) == P_STOPPED_SIG`).
    pub fn is_stopped_by_signal(&self) -> bool {
        self.stop.is_some_and(|s| !s.trace)
    }

    /// Whether it is stopped, and every thread of it.
    pub fn is_all_stopped(&self) -> bool {
        self.stop.is_some_and(|s| s.complete)
    }

    /// Whether nothing holds the process's threads.
    pub fn is_idle(&self) -> bool {
        self.stop.is_none() && self.single.is_none()
    }

    /// Whether single-threading to exit is under way (`P_SINGLE_EXIT`).
    pub fn is_exiting(&self) -> bool {
        self.single.is_some_and(|x| x.mode == Mode::Exit)
    }

    /// Whether it is stopped for its debugger, every thread, and the
    /// debugger has waited for the stop (`proc_can_ptrace`'s test).
    pub fn is_debuggers(&self) -> bool {
        self.stop.is_some_and(|s| s.trace && s.complete && s.waited)
    }

    /// What thread `tid` must do now (`thread_suspend_check`).
    pub fn suspension(&self, tid: i32, dbg: Debugged) -> Suspension {
        match self.single {
            // A thread reporting its exit to its debugger waits for it
            // (`TDB_EXIT` stops even then).
            Some(x)
                if x.by != tid
                    && x.mode == Mode::Exit
                    && dbg.exiting
                    && self.stop.is_some_and(|s| s.trace) =>
            {
                Suspension::Stop
            }
            Some(x) if x.by != tid => Suspension::Single(x.mode),
            _ if self.is_stopped() || dbg.held => Suspension::Stop,
            _ => Suspension::None,
        }
    }

    /// Whether a thread asleep may be counted as parked where it is
    /// (`sig_suspend_threads`): not while another wants to be alone, as it
    /// has to come to the boundary.
    pub fn may_hold(&self) -> bool {
        self.is_stopped_by_signal() && self.single.is_none()
    }

    /// Starts a stop by `sig`, for the debugger if `trace`: the threads
    /// are then to be held in their sleeps ([`may_hold`](Self::may_hold)),
    /// each [parked](Self::park), or interrupted. One before it is
    /// forgotten.
    pub fn begin_stop(&mut self, sig: u32, trace: bool) {
        self.stop = Some(Stop {
            sig,
            trace,
            complete: false,
            waited: false,
        });
    }

    /// A stopped thread ran for its debugger and stops again: the stop is
    /// reported again once every thread is stopped (`thread_stopped`).
    pub fn rearm(&mut self) {
        if let Some(s) = &mut self.stop {
            s.complete = false;
            s.waited = false;
        }
    }

    /// The debugger is gone: the stop, if any, is an ordinary one.
    pub fn forget_debugger(&mut self) {
        if let Some(s) = &mut self.stop {
            s.trace = false;
        }
    }

    /// Ends any stop (`ptrace_unsuspend`): the threads are to be woken.
    pub fn end_stop(&mut self) {
        self.stop = None;
    }

    /// Ends a stop for `sig`, `SIGCONT` or `SIGKILL` (`tdsendsignal`).
    /// Only a `SIGCONT` is news, and only if the stop was complete: the
    /// parent heard of no other.
    pub fn resume(&mut self, sig: u32) -> Resumed {
        match self.stop.take() {
            None => Resumed::No,
            Some(s) if s.complete && sig == SIGCONT => {
                self.continued = true;
                Resumed::Told
            }
            Some(_) => Resumed::Quietly,
        }
    }

    /// A stop signal was sent: a continue nobody has waited for is no news
    /// any more. Whether there was one; its `SIGCHLD` is then to be taken
    /// back from the parent.
    pub fn withdraw_continue(&mut self) -> bool {
        core::mem::take(&mut self.continued)
    }

    /// The process goes on, for a wait to hear (`childproc_continued`).
    pub fn set_continued(&mut self) {
        self.continued = true;
    }

    /// One of the process's threads parks; [`changed`](Self::changed)
    /// follows.
    pub fn park(&mut self) {
        self.parked += 1;
    }

    /// A parked thread goes on.
    pub fn unpark(&mut self) {
        self.parked -= 1;
    }

    /// After a thread parked, or left the process, which now has
    /// `threads`: a stop that all have reached is complete
    /// (`thread_stopped`), and whoever wants to be alone may be.
    pub fn changed(&mut self, threads: usize) -> Changed {
        let all = self.parked >= threads;
        let tell = self.stop.as_mut().filter(|s| all && !s.complete);
        Changed {
            tell: tell.map(|s| {
                s.complete = true;
                *s
            }),
            wake_single: self.single.is_some(),
        }
    }

    /// Thread `tid` of a process with `threads` wants to be the only one
    /// running (`thread_single`). One already alone in `Boundary` may go
    /// on to `Exit`.
    pub fn single(&mut self, tid: i32, mode: Mode, threads: usize) -> Alone {
        match &mut self.single {
            Some(x) if x.by != tid => return Alone::Another,
            Some(x) => x.mode = mode,
            None if threads == 1 => return Alone::Already,
            None => self.single = Some(Single { by: tid, mode }),
        }
        Alone::Wait
    }

    /// Whether whoever asked for it, itself parked, is alone among
    /// `threads` (`calc_remaining`).
    pub fn is_alone(&self, threads: usize) -> bool {
        match self.single {
            Some(Single {
                mode: Mode::Exit, ..
            }) => threads == 1,
            Some(_) => self.parked >= threads,
            None => true,
        }
    }

    /// Ends thread `tid`'s single-threading, if it is: the parked threads
    /// are to be woken.
    pub fn end_single(&mut self, tid: i32) {
        if self.single.is_some_and(|x| x.by == tid) {
            self.single = None;
        }
    }

    /// News for a wait with `options` (`wait6_check_alive`), of a process
    /// with a debugger if `traced`; reported once, unless `WNOWAIT`.
    pub fn report(&mut self, options: u32, traced: bool) -> Option<Report> {
        let keep = options & WNOWAIT != 0;
        // A stop is news once every thread has.
        if let Some(s) = &mut self.stop
            && s.complete
            && !s.waited
        {
            let trapped = options & WTRAPPED != 0 && traced;
            if trapped || options & WUNTRACED != 0 {
                s.waited = !keep;
                return Some(if trapped {
                    Report::Trapped(s.sig)
                } else {
                    Report::Stopped(s.sig)
                });
            }
        }
        if options & WCONTINUED != 0 && self.continued {
            self.continued = keep;
            return Some(Report::Continued);
        }
        None
    }
}
