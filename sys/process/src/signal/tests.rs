// SPDX-License-Identifier: BSD-2-Clause
//! The queues' and dispositions' rules, as `kern_sig.c` has them.

use alloc::vec::Vec;

use abi::signal::code::*;

use super::*;

const HANDLER: u64 = 0x1000;

fn info(sig: u32, code: i32, value: u64) -> Siginfo {
    Siginfo {
        si_signo: sig.cast_signed(),
        si_code: code,
        si_value: value,
        ..Siginfo::default()
    }
}

fn child(pid: i32, code: i32) -> Siginfo {
    Siginfo {
        si_signo: SIGCHLD.cast_signed(),
        si_code: code,
        si_pid: pid,
        ..Siginfo::default()
    }
}

fn limits(max: usize) -> Limits {
    let l = Limits::new();
    l.max.store(max, Relaxed);
    l
}

fn action(handler: u64) -> Sigaction {
    Sigaction {
        sa_handler: handler,
        ..Sigaction::default()
    }
}

/// `sigqueue_get`: each signal sent with information queues, a standard
/// one too, and they come oldest first; the signal is pending until the
/// last is taken.
#[test]
fn each_queues_and_the_oldest_comes_first() {
    let (mut q, l) = (Queue::default(), Limits::new());
    for v in 1..=3 {
        q.add(info(SIGUSR1, SI_QUEUE, v), &l).unwrap();
    }
    q.add(info(SIGUSR2, SI_QUEUE, 9), &l).unwrap();
    for v in 1..=3 {
        assert!(q.pending().has(SIGUSR1));
        assert_eq!(
            q.take_marked(SIGUSR1),
            Some((info(SIGUSR1, SI_QUEUE, v), false))
        );
    }
    assert!(!q.pending().has(SIGUSR1));
    assert_eq!(q.take_marked(SIGUSR1), None);
    assert!(q.pending().has(SIGUSR2));
}

/// `sigqueue_add`: `SIGKILL` and `SIGSTOP` wait once, without
/// information.
#[test]
fn kill_and_stop_wait_once() {
    let (mut q, l) = (Queue::default(), Limits::new());
    for sig in [SIGKILL, SIGSTOP] {
        q.add(info(sig, SI_USER, 1), &l).unwrap();
        q.add(info(sig, SI_USER, 2), &l).unwrap();
        assert_eq!(q.take_marked(sig), Some((info(sig, 0, 0), false)));
        assert!(!q.pending().has(sig));
    }
}

/// Past the limit only `sigqueue` fails (`KSI_SIGQ`); another signal
/// waits without information, once, and comes before those with.
#[test]
fn past_the_limit() {
    let (mut q, l) = (Queue::default(), limits(1));
    q.add(info(SIGUSR1, SI_QUEUE, 1), &l).unwrap();
    assert_eq!(q.add(info(SIGUSR1, SI_QUEUE, 2), &l), Err(Errno::EAGAIN));
    q.add(info(SIGUSR1, SI_USER, 3), &l).unwrap();
    q.add(info(SIGUSR1, SI_USER, 4), &l).unwrap();
    assert_eq!(l.overflows.load(Relaxed), 3);
    assert_eq!(q.take_marked(SIGUSR1), Some((info(SIGUSR1, 0, 0), false)));
    assert_eq!(
        q.take_marked(SIGUSR1),
        Some((info(SIGUSR1, SI_QUEUE, 1), false))
    );
    assert!(q.pending().is_empty());
}

/// One refused (`EAGAIN`) is not pending.
#[test]
fn a_refused_signal_is_not_pending() {
    let mut q = Queue::default();
    let e = q.add(info(SIGUSR1, SI_QUEUE, 1), &limits(0));
    assert_eq!(e, Err(Errno::EAGAIN));
    assert!(q.pending().is_empty());
}

/// A child has one `SIGCHLD` (`p_ksi`), brought up to date where it
/// waits (`sigparent`).
#[test]
fn a_childs_signal_waits_once() {
    let (mut q, l) = (Queue::default(), Limits::new());
    q.add(child(10, CLD_STOPPED), &l).unwrap();
    q.add(child(11, CLD_EXITED), &l).unwrap();
    q.add(child(10, CLD_EXITED), &l).unwrap();
    assert_eq!(q.take_marked(SIGCHLD).unwrap().0, child(10, CLD_EXITED));
    assert_eq!(q.take_marked(SIGCHLD).unwrap().0, child(11, CLD_EXITED));
    assert!(q.pending().is_empty());
}

/// `sigqueue_take`: collecting a child takes its `SIGCHLD` and nobody
/// else's, one a program sent with that child's pid included.
#[test]
fn collecting_a_child_takes_its_signal() {
    let (mut q, l) = (Queue::default(), Limits::new());
    let sent = child(10, SI_USER);
    q.add(child(10, CLD_EXITED), &l).unwrap();
    q.add(sent, &l).unwrap();
    q.take_child(10);
    assert!(q.pending().has(SIGCHLD));
    q.take_child(10);
    assert_eq!(q.take_marked(SIGCHLD), Some((sent, false)));

    q.add(child(11, CLD_EXITED), &l).unwrap();
    q.take_child(12);
    assert!(q.pending().has(SIGCHLD));
    q.take_child(11);
    assert!(q.pending().is_empty());
}

/// One the debugger handed on goes back to the head, marked, so that it
/// does not stop for it again (`KSI_HEAD`, `KSI_PTRACE`).
#[test]
fn one_handed_on_is_next_and_marked() {
    let (mut st, l) = (Signals::new(), Limits::new());
    let mut ts = ThreadSignals::new();
    for v in 1..=2 {
        ts.queue.add(info(SIGUSR1, SI_QUEUE, v), &l).unwrap();
    }
    let (first, handed_on) = st.take(&mut ts, SIGUSR1).unwrap();
    assert!(!handed_on);
    ts.queue.put_back(first);
    assert!(st.next_handed_on(&ts, SIGUSR1));
    assert_eq!(st.take(&mut ts, SIGUSR1), Some((first, true)));
    assert!(!st.next_handed_on(&ts, SIGUSR1));
}

/// Handed on past the limit, it is still marked (`sq_ptrace`).
#[test]
fn one_handed_on_past_the_limit_is_marked() {
    let mut q = Queue::default();
    q.add_as(info(SIGUSR1, SI_QUEUE, 1), true, &limits(0))
        .unwrap();
    assert!(q.next_handed_on(SIGUSR1));
    assert_eq!(q.take_marked(SIGUSR1), Some((info(SIGUSR1, 0, 0), true)));
    assert!(q.pending().is_empty());
}

/// `sigqueue_delete`: every one of the signal goes, of all three kinds.
#[test]
fn discard_leaves_the_others() {
    let (mut q, l) = (Queue::default(), limits(2));
    q.add(info(SIGUSR1, SI_USER, 1), &l).unwrap();
    q.add(info(SIGUSR2, SI_USER, 2), &l).unwrap();
    q.add(info(SIGUSR1, SI_USER, 3), &l).unwrap();
    q.add_as(info(SIGUSR1, SI_USER, 4), true, &l).unwrap();
    q.discard(SIGUSR1);
    assert_eq!(q.take_marked(SIGUSR1), None);
    assert_eq!(
        q.take_marked(SIGUSR2),
        Some((info(SIGUSR2, SI_USER, 2), false))
    );
}

/// Whatever is added and taken, a signal is pending exactly while one can
/// be taken.
#[test]
fn pending_says_whether_one_waits() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |n: u8| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % u64::from(n)).to_le_bytes()[0]
    };
    let sigs = [SIGUSR1, SIGUSR2, SIGCHLD];
    for _ in 0..500 {
        let (mut q, l) = (Queue::default(), limits(3));
        for _ in 0..40 {
            let sig = sigs[usize::from(random(3))];
            match random(6) {
                0 => drop(q.add(info(sig, SI_QUEUE, 1), &l)),
                1 => drop(q.add_as(info(sig, SI_USER, 2), random(2) == 0, &l)),
                2 => drop(q.add(child(i32::from(random(3)), CLD_EXITED), &l)),
                3 => q.take_child(i32::from(random(3))),
                4 => {
                    if let Some((i, _)) = q.take_marked(sig)
                        && random(2) == 0
                    {
                        q.put_back(i);
                    }
                }
                _ => {
                    if random(4) == 0 {
                        q.discard(sig);
                    }
                }
            }
            for sig in sigs {
                let can = q.clone().take_marked(sig).is_some();
                let waits = q.bare.has(sig)
                    || q.ptrace.has(sig)
                    || q.any(|i| i.si_signo == sig.cast_signed());
                assert_eq!((q.pending().has(sig), can), (waits, waits));
            }
        }
    }
}

/// `sigprocess` looks at the thread's queue before the process's, and
/// `cursig` at the lowest number first.
#[test]
fn the_threads_come_first() {
    let (mut st, mut ts, l) = (Signals::new(), ThreadSignals::new(), Limits::new());
    st.queue.add(info(SIGUSR1, SI_USER, 1), &l).unwrap();
    st.queue.add(info(SIGHUP, SI_USER, 2), &l).unwrap();
    ts.queue.add(info(SIGUSR1, SI_LWP, 3), &l).unwrap();
    let mut set = Sigset::default();
    set.add(SIGUSR1);
    set.add(SIGHUP);
    let got: Vec<u64> = core::iter::from_fn(|| st.take_in(&mut ts, set))
        .map(|i| i.si_value)
        .collect();
    assert_eq!(got, [2, 3, 1]);
}

/// A blocked signal is not ready, and can still be waited for.
#[test]
fn a_blocked_signal_is_not_ready() {
    let (mut st, mut ts, l) = (Signals::new(), ThreadSignals::new(), Limits::new());
    st.queue.add(info(SIGUSR1, SI_USER, 1), &l).unwrap();
    assert!(st.ready(&ts).has(SIGUSR1));
    ts.mask.add(SIGUSR1);
    assert!(st.ready(&ts).is_empty());
    let mask = ts.mask;
    assert!(st.take_in(&mut ts, mask).is_some());
}

/// `kern_sigaction`: what the default action ignores is ignored, and no
/// handler's mask blocks `SIGKILL` or `SIGSTOP`.
#[test]
fn dispositions() {
    let mut st = Signals::new();
    assert!(st.ignored(SIGCHLD) && !st.ignored(SIGUSR1) && !st.caught(SIGUSR1));
    let mut a = action(HANDLER);
    a.sa_mask.bits = [u32::MAX; SIG_WORDS];
    st.set_action(SIGCHLD, a);
    st.set_action(SIGUSR1, action(SIG_IGN));
    assert!(st.caught(SIGCHLD) && !st.ignored(SIGCHLD) && st.ignored(SIGUSR1));
    let mask = st.action(SIGCHLD).sa_mask;
    assert!(mask.has(SIGTERM) && !mask.has(SIGKILL) && !mask.has(SIGSTOP));
    let (ignored, caught) = st.dispositions();
    assert!(caught.has(SIGCHLD) && ignored.has(SIGUSR1) && ignored.has(SIGWINCH));
    // At its default, `SIGCONT` is not in `ps_sigignore` (`siginit`).
    assert!(!ignored.has(SIGCONT));
    st.reset(SIGCHLD);
    assert!(st.ignored(SIGCHLD));
}

/// A forked child has the dispositions, the mask and the alternate stack,
/// and nothing pending; exec keeps what was ignored and what is pending.
#[test]
fn fork_and_exec() {
    let (mut st, mut ts, l) = (Signals::new(), ThreadSignals::new(), Limits::new());
    st.set_action(SIGUSR1, action(HANDLER));
    st.set_action(SIGUSR2, action(SIG_IGN));
    st.queue.add(info(SIGTERM, SI_USER, 1), &l).unwrap();
    ts.queue.add(info(SIGTERM, SI_USER, 1), &l).unwrap();
    ts.mask.add(SIGTERM);
    ts.fastblock = 8;
    ts.altstack = StackT {
        ss_sp: 0x2000,
        ..StackT::default()
    };

    let (cst, cts) = (st.forked(), ts.forked());
    assert!(cst.pending().is_empty() && cts.queue.pending().is_empty());
    assert!(cst.caught(SIGUSR1) && cst.ignored(SIGUSR2));
    assert!(cts.mask.has(SIGTERM) && cts.fastblock == 8);
    assert_eq!(cts.altstack, ts.altstack);

    // `thr_new`'s: the mask alone.
    let new = ts.created();
    assert!(new.mask.has(SIGTERM) && new.fastblock == 0);
    assert_eq!(new.altstack.ss_flags, SS_DISABLE);

    st.exec();
    ts.exec();
    assert!(!st.caught(SIGUSR1) && st.ignored(SIGUSR2));
    assert!(st.pending().has(SIGTERM) && ts.mask.has(SIGTERM));
    assert_eq!((ts.fastblock, ts.altstack.ss_flags), (0, SS_DISABLE));
}

/// `sigproptbl`, and nothing for the numbers past it.
#[test]
fn default_actions() {
    assert_eq!(prop(SIGSEGV), KILL | CORE);
    assert_eq!(prop(SIGSTOP), STOP);
    assert_eq!(prop(SIGTTIN), STOP | TTYSTOP);
    assert_eq!(prop(SIGCONT), IGNORE | CONT);
    assert_eq!(prop(SIGRTMIN), 0);
    assert!(!valid(0) && valid(1) && valid(SIG_MAXSIG) && !valid(SIG_MAXSIG + 1));
}
