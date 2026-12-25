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

fn action(handler: u64) -> Sigaction {
    Sigaction {
        sa_handler: handler,
        ..Sigaction::default()
    }
}

struct Proc {
    st: Signals,
    ts: ThreadSignals,
    l: Limits,
}

/// One process with one thread, which may queue `max` signals.
fn process(max: usize) -> Proc {
    let l = Limits::new();
    l.max.store(max, Relaxed);
    Proc {
        st: Signals::new(),
        ts: ThreadSignals::new(),
        l,
    }
}

impl Proc {
    fn add_as(&mut self, i: Siginfo, how: How) -> Result<(), Errno> {
        self.st.add(None, i, how, &self.l)
    }

    fn send(&mut self, i: Siginfo) -> Result<(), Errno> {
        self.add_as(i, How::Sent)
    }

    fn send_thread(&mut self, i: Siginfo) -> Result<(), Errno> {
        self.st.add(Some(&mut self.ts), i, How::Sent, &self.l)
    }

    fn take(&mut self, sig: u32) -> Option<(Siginfo, bool)> {
        self.st.take(&mut self.ts, sig)
    }

    fn pending(&self) -> Sigset {
        self.st.pending().union(self.ts.pending())
    }
}

const HANDED_ON: How = How::PutBack { handed_on: true };

/// `sigqueue_get`: each signal sent with information queues, a standard
/// one too, and they come oldest first; the signal is pending until the
/// last is taken.
#[test]
fn each_queues_and_the_oldest_comes_first() {
    let mut p = process(128);
    for v in 1..=3 {
        p.send(info(SIGUSR1, SI_QUEUE, v)).unwrap();
    }
    p.send(info(SIGUSR2, SI_QUEUE, 9)).unwrap();
    for v in 1..=3 {
        assert!(p.pending().has(SIGUSR1));
        assert_eq!(p.take(SIGUSR1), Some((info(SIGUSR1, SI_QUEUE, v), false)));
    }
    assert!(!p.pending().has(SIGUSR1));
    assert_eq!(p.take(SIGUSR1), None);
    assert!(p.pending().has(SIGUSR2));
}

/// `sigqueue_add`: `SIGKILL` and `SIGSTOP` wait once, without
/// information.
#[test]
fn kill_and_stop_wait_once() {
    let mut p = process(128);
    for sig in [SIGKILL, SIGSTOP] {
        p.send(info(sig, SI_USER, 1)).unwrap();
        p.send(info(sig, SI_USER, 2)).unwrap();
        assert_eq!(p.take(sig), Some((info(sig, 0, 0), false)));
        assert!(!p.pending().has(sig));
    }
}

/// Past the limit only `sigqueue` fails (`KSI_SIGQ`); another signal
/// waits without information, once, and comes before those with.
#[test]
fn past_the_limit() {
    let mut p = process(1);
    p.send(info(SIGUSR1, SI_QUEUE, 1)).unwrap();
    assert_eq!(p.send(info(SIGUSR1, SI_QUEUE, 2)), Err(Errno::EAGAIN));
    p.send(info(SIGUSR1, SI_USER, 3)).unwrap();
    p.send(info(SIGUSR1, SI_USER, 4)).unwrap();
    assert_eq!(p.l.overflows.load(Relaxed), 3);
    assert_eq!(p.take(SIGUSR1), Some((info(SIGUSR1, 0, 0), false)));
    assert_eq!(p.take(SIGUSR1), Some((info(SIGUSR1, SI_QUEUE, 1), false)));
    assert!(p.pending().is_empty());
}

/// One refused (`EAGAIN`) is not pending.
#[test]
fn a_refused_signal_is_not_pending() {
    let mut p = process(0);
    assert_eq!(p.send(info(SIGUSR1, SI_QUEUE, 1)), Err(Errno::EAGAIN));
    assert!(p.pending().is_empty());
}

/// The limit is over what the process and its threads have
/// (`p_pendingcnt`); one taken or dropped makes room.
#[test]
fn the_limit_is_the_processs() {
    let mut p = process(2);
    let i = info(SIGUSR1, SI_QUEUE, 1);
    p.send(i).unwrap();
    p.send_thread(i).unwrap();
    assert_eq!(p.send(i), Err(Errno::EAGAIN));
    assert_eq!(p.send_thread(i), Err(Errno::EAGAIN));
    p.take(SIGUSR1).unwrap();
    p.send(i).unwrap();
    assert_eq!(p.send(i), Err(Errno::EAGAIN));
    p.st.discard(None, only(SIGUSR1));
    p.send_thread(i).unwrap();
    p.send_thread(i).unwrap();
    // A thread that leaves gives its places back.
    p.st.discard(Some(&mut p.ts), only(SIGUSR1));
    assert_eq!(p.st.queued, 0);
}

/// A child, a timer and AIO have a place of their own (`KSI_EXT`): they
/// take nobody's, and say who they are with none left.
#[test]
fn some_have_their_own_place() {
    let mut p = process(0);
    let own = [
        child(10, CLD_EXITED),
        info(SIGALRM, SI_TIMER, 1),
        info(SIGIO, SI_ASYNCIO, 2),
    ];
    for i in own {
        p.send(i).unwrap();
        assert_eq!(p.take(i.si_signo.cast_unsigned()), Some((i, false)));
    }
    // A program's `SIGCHLD` has none, nor has a copy a debugger saw.
    p.send(child(10, SI_USER)).unwrap();
    assert_eq!(p.take(SIGCHLD), Some((info(SIGCHLD, 0, 0), false)));
    p.add_as(child(10, CLD_EXITED), HANDED_ON).unwrap();
    assert_eq!(p.take(SIGCHLD), Some((info(SIGCHLD, 0, 0), true)));
}

/// A child has one `SIGCHLD` (`p_ksi`), brought up to date where it
/// waits (`sigparent`).
#[test]
fn a_childs_signal_waits_once() {
    let mut p = process(128);
    p.send(child(10, CLD_STOPPED)).unwrap();
    p.send(child(11, CLD_EXITED)).unwrap();
    p.send(child(10, CLD_EXITED)).unwrap();
    assert_eq!(p.take(SIGCHLD).unwrap().0, child(10, CLD_EXITED));
    assert_eq!(p.take(SIGCHLD).unwrap().0, child(11, CLD_EXITED));
    assert!(p.pending().is_empty());
}

/// `sigqueue_take`: collecting a child takes its `SIGCHLD` and nobody
/// else's, one a program sent with that child's pid included.
#[test]
fn collecting_a_child_takes_its_signal() {
    let mut p = process(128);
    let sent = child(10, SI_USER);
    p.send(child(10, CLD_EXITED)).unwrap();
    p.send(sent).unwrap();
    p.st.take_child(10);
    assert!(p.pending().has(SIGCHLD));
    p.st.take_child(10);
    assert_eq!(p.take(SIGCHLD), Some((sent, false)));

    p.send(child(11, CLD_EXITED)).unwrap();
    p.st.take_child(12);
    assert!(p.pending().has(SIGCHLD));
    p.st.take_child(11);
    assert!(p.pending().is_empty());
}

/// One the debugger handed on goes back to the head, marked, so that it
/// does not stop for it again (`KSI_HEAD`, `KSI_PTRACE`). One put back
/// unmarked is at the head too.
#[test]
fn one_handed_on_is_next_and_marked() {
    for handed_on in [true, false] {
        let mut p = process(128);
        for v in 1..=2 {
            p.send(info(SIGUSR1, SI_QUEUE, v)).unwrap();
        }
        let (first, marked) = p.take(SIGUSR1).unwrap();
        assert!(!marked);
        p.add_as(first, How::PutBack { handed_on }).unwrap();
        assert_eq!(p.st.next_handed_on(&p.ts, SIGUSR1), handed_on);
        assert_eq!(p.take(SIGUSR1), Some((first, handed_on)));
        assert!(!p.st.next_handed_on(&p.ts, SIGUSR1));
    }
}

/// A `SIGSTOP` the debugger saw and hands on does not come back to it;
/// one it sends in place of another does, once.
#[test]
fn a_stop_the_debugger_hands_on() {
    let mut p = process(128);
    for (how, marked) in [(HANDED_ON, true), (How::FromDebugger, false)] {
        p.add_as(info(SIGSTOP, SI_USER, 1), how).unwrap();
        assert_eq!(p.take(SIGSTOP), Some((info(SIGSTOP, 0, 0), marked)));
        assert!(p.pending().is_empty());
    }
}

/// Handed on past the limit, it is still marked (`sq_ptrace`).
#[test]
fn one_handed_on_past_the_limit_is_marked() {
    let mut p = process(0);
    let i = info(SIGUSR1, SI_QUEUE, 1);
    p.add_as(i, How::FromDebugger).unwrap();
    assert!(p.st.next_handed_on(&p.ts, SIGUSR1));
    assert_eq!(p.take(SIGUSR1), Some((info(SIGUSR1, 0, 0), true)));
    assert!(p.pending().is_empty());
}

/// `sigqueue_delete`: every one of the signal goes, of all three kinds.
#[test]
fn discard_leaves_the_others() {
    let mut p = process(2);
    p.send(info(SIGUSR1, SI_USER, 1)).unwrap();
    p.send(info(SIGUSR2, SI_USER, 2)).unwrap();
    p.send(info(SIGUSR1, SI_USER, 3)).unwrap();
    p.add_as(info(SIGUSR1, SI_USER, 4), How::FromDebugger)
        .unwrap();
    p.st.discard(None, only(SIGUSR1));
    assert_eq!(p.take(SIGUSR1), None);
    assert_eq!(p.take(SIGUSR2), Some((info(SIGUSR2, SI_USER, 2), false)));
}

/// Whatever is added and taken, a signal is pending exactly while one can
/// be taken, and the places taken are those of what waits.
#[test]
fn pending_says_whether_one_waits() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |n: u8| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % u64::from(n)).to_le_bytes()[0]
    };
    let hows = [
        How::Sent,
        How::FromDebugger,
        HANDED_ON,
        How::PutBack { handed_on: false },
    ];
    let sigs = [SIGUSR1, SIGSTOP, SIGCHLD];
    for _ in 0..500 {
        let mut p = process(3);
        for _ in 0..40 {
            let sig = sigs[usize::from(random(3))];
            let to = (random(2) == 0).then_some(&mut p.ts);
            match random(7) {
                0 => {
                    let _ = p.st.add(to, info(sig, SI_QUEUE, 1), How::Sent, &p.l);
                }
                1 | 2 => {
                    let how = hows[usize::from(random(4))];
                    let _ = p.st.add(to, info(sig, SI_USER, 2), how, &p.l);
                }
                3 => p.send(child(i32::from(random(3)), CLD_EXITED)).unwrap(),
                4 => p.st.take_child(i32::from(random(3))),
                5 if random(4) == 0 => p.st.discard(to, only(sig)),
                _ => {
                    let _ = p.take(sig);
                }
            }
            let mut counted = 0;
            for q in [&p.st.queue, &p.ts.queue] {
                counted += q.info.iter().filter(|q| !q.own).count();
                for sig in sigs {
                    let waits = q.bare.has(sig)
                        || q.ptrace.has(sig)
                        || q.info.iter().any(|i| i.info.si_signo == sig.cast_signed());
                    assert_eq!(q.pending.has(sig), waits);
                }
            }
            assert_eq!(p.st.queued, counted);
            assert!(counted <= 3);
        }
    }
}

/// `sigprocess` looks at the thread's queue before the process's, and
/// `cursig` at the lowest number first.
#[test]
fn the_threads_come_first() {
    let mut p = process(128);
    p.send(info(SIGUSR1, SI_USER, 1)).unwrap();
    p.send(info(SIGHUP, SI_USER, 2)).unwrap();
    p.send_thread(info(SIGUSR1, SI_LWP, 3)).unwrap();
    let set = set_of(&[SIGUSR1, SIGHUP]);
    let got: Vec<u64> = core::iter::from_fn(|| p.st.take_in(&mut p.ts, set, true))
        .map(|i| i.si_value)
        .collect();
    assert_eq!(got, [2, 3, 1]);
}

/// A blocked signal is not ready, and can still be waited for.
#[test]
fn a_blocked_signal_is_not_ready() {
    let mut p = process(128);
    p.send(info(SIGUSR1, SI_USER, 1)).unwrap();
    assert!(p.st.ready(&p.ts).has(SIGUSR1));
    p.ts.mask.add(SIGUSR1);
    assert!(p.st.ready(&p.ts).is_empty());
    assert!(p.st.take_in(&mut p.ts, only(SIGUSR1), true).is_some());
}

/// `sigwait` does not get what its delivery would drop, unless signals
/// ignored are kept for it (`TDF_SIGWAIT`).
#[test]
fn waiting_for_an_ignored_signal() {
    let mut p = process(128);
    let set = set_of(&[SIGCONT, SIGUSR1]);
    p.send(info(SIGCONT, SI_USER, 1)).unwrap();
    assert!(p.st.take_in(&mut p.ts, set, false).is_some());
    p.send(info(SIGCONT, SI_USER, 1)).unwrap();
    p.send(info(SIGUSR1, SI_USER, 2)).unwrap();
    assert_eq!(p.st.take_in(&mut p.ts, set, true).unwrap().si_value, 2);
    assert!(p.pending().is_empty());
}

/// `kern_sigaction`: what the default action ignores is ignored, but for
/// `SIGCONT`, and no handler's mask blocks `SIGKILL` or `SIGSTOP`.
#[test]
fn dispositions() {
    let mut st = Signals::new();
    assert!(st.ignored(SIGCHLD) && !st.ignored(SIGUSR1) && !st.caught(SIGUSR1));
    let mut a = action(HANDLER);
    a.sa_mask.bits = [u32::MAX; SIG_WORDS];
    st.set_action(SIGCHLD, &a).unwrap();
    st.set_action(SIGUSR1, &action(SIG_IGN)).unwrap();
    assert!(st.caught(SIGCHLD) && !st.ignored(SIGCHLD) && st.ignored(SIGUSR1));
    let mask = st.action(SIGCHLD).sa_mask;
    assert!(mask.has(SIGTERM) && !mask.has(SIGKILL) && !mask.has(SIGSTOP));
    st.set_action(SIGCONT, &action(SIG_IGN)).unwrap();
    assert!(st.discards(SIGCONT) && !st.ignored(SIGCONT));
    let (ignored, caught) = st.dispositions();
    assert!(caught.has(SIGCHLD) && ignored.has(SIGUSR1) && ignored.has(SIGWINCH));
    assert!(!ignored.has(SIGCONT));
    for sig in [SIGKILL, SIGSTOP] {
        assert_eq!(st.set_action(sig, &action(SIG_IGN)), Err(Errno::EINVAL));
        assert_eq!(st.set_action(sig, &action(SIG_DFL)), Ok(()));
    }
}

/// The flags `sigaction` takes and gives back (`sigact_flag_test`).
#[test]
fn flags() {
    let mut st = Signals::new();
    let with = |handler, sa_flags| Sigaction {
        sa_flags,
        ..action(handler)
    };
    assert_eq!(st.action(SIGUSR1).sa_flags, SA_RESTART);
    assert_eq!(
        st.set_action(SIGUSR1, &with(HANDLER, 0x100)),
        Err(Errno::EINVAL)
    );
    let all = SA_SIGINFO | SA_NOCLDSTOP | SA_NOCLDWAIT | SA_NODEFER;
    for (sig, handler, flags, got) in [
        (SIGUSR1, SIG_DFL, 0x100, 0),
        (SIGUSR1, SIG_IGN, all, SA_NODEFER),
        (SIGUSR1, HANDLER, all, SA_NODEFER | SA_SIGINFO),
        (SIGCHLD, HANDLER, all, all),
    ] {
        st.set_action(sig, &with(handler, flags)).unwrap();
        assert_eq!(st.action(sig).sa_flags, got);
    }
    // `sigdflt` leaves them.
    st.reset(SIGUSR1);
    let a = st.action(SIGUSR1);
    assert_eq!((a.sa_handler, a.sa_flags), (SIG_DFL, SA_NODEFER));
}

/// A forked child has the dispositions, the mask and the alternate stack,
/// and nothing pending.
#[test]
fn fork() {
    let mut p = process(128);
    p.st.set_action(SIGUSR1, &action(HANDLER)).unwrap();
    p.send(info(SIGTERM, SI_USER, 1)).unwrap();
    p.send_thread(info(SIGTERM, SI_USER, 1)).unwrap();
    p.ts.mask.add(SIGTERM);
    p.ts.fastblock = 8;
    p.ts.altstack.ss_sp = 0x2000;
    let (cst, cts) = (p.st.forked(), p.ts.forked());
    assert!(cst.pending().is_empty() && cts.pending().is_empty());
    assert_eq!(cst.queued, 0);
    assert!(cst.caught(SIGUSR1));
    assert!(cts.mask.has(SIGTERM) && cts.fastblock == 8);
    assert_eq!(cts.altstack, p.ts.altstack);

    // `thr_new`'s: the mask alone.
    let new = p.ts.created();
    assert!(new.mask.has(SIGTERM) && new.fastblock == 0);
    assert_eq!(new.altstack.ss_flags, SS_DISABLE);
}

/// `execsigs`: caught signals go back to their defaults, and are not
/// pending if that ignores them; an ignored `SIGCHLD` does too. What was
/// ignored stays so.
#[test]
fn exec() {
    let mut p = process(128);
    for sig in [SIGUSR1, SIGURG] {
        p.st.set_action(sig, &action(HANDLER)).unwrap();
        p.send(info(sig, SI_USER, 1)).unwrap();
        p.send_thread(info(sig, SI_USER, 1)).unwrap();
    }
    p.st.set_action(SIGUSR2, &action(SIG_IGN)).unwrap();
    let chld = Sigaction {
        sa_flags: SA_NOCLDWAIT | SA_NOCLDSTOP,
        ..action(SIG_IGN)
    };
    p.st.set_action(SIGCHLD, &chld).unwrap();
    p.ts.mask.add(SIGTERM);
    p.ts.fastblock = 8;
    p.ts.altstack = StackT::default();

    p.st.exec(&mut p.ts);
    assert!(!p.st.caught(SIGUSR1) && p.st.ignored(SIGUSR2));
    assert!(p.pending().has(SIGUSR1) && !p.pending().has(SIGURG));
    assert_eq!(p.st.queued, 2);
    let chld = p.st.action(SIGCHLD);
    assert_eq!((chld.sa_handler, chld.sa_flags), (SIG_DFL, SA_NOCLDSTOP));
    assert!(p.ts.mask.has(SIGTERM));
    assert_eq!((p.ts.fastblock, p.ts.altstack.ss_flags), (0, SS_DISABLE));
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
