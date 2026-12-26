// SPDX-License-Identifier: BSD-2-Clause
use abi::signal::{SIGKILL, SIGSTOP, SIGTRAP, SIGTSTP};

use super::*;

const NONE: Debugged = Debugged {
    held: false,
    exiting: false,
};
const HELD: Debugged = Debugged {
    held: true,
    exiting: false,
};
const EXITING: Debugged = Debugged {
    held: false,
    exiting: true,
};

#[test]
fn a_stop_is_told_once_when_the_last_thread_parks() {
    let mut j = Job::default();
    j.begin_stop(SIGSTOP, false);
    j.park();
    assert_eq!(j.changed(2), Changed::default());
    j.park();
    assert_eq!(j.changed(2).tell.map(|s| s.sig), Some(SIGSTOP));
    assert_eq!(j.changed(2).tell, None);
}

#[test]
fn threads_asleep_are_held_for_a_signal_only() {
    let mut j = Job::default();
    assert!(!j.may_hold());
    j.begin_stop(SIGSTOP, false);
    assert!(j.may_hold());
    // One thread wants to be alone: the others have to move.
    assert_eq!(j.single(1, Mode::Boundary, 2), Alone::Wait);
    assert!(!j.may_hold());
    j.end_single(1);
    assert!(j.may_hold());
    j.begin_stop(SIGTRAP, true);
    assert!(!j.may_hold());
}

#[test]
fn a_thread_that_leaves_completes_a_stop() {
    let mut j = Job::default();
    j.begin_stop(SIGSTOP, false);
    j.park();
    assert_eq!(j.changed(2).tell, None);
    assert!(!j.is_all_stopped());
    assert!(j.changed(1).tell.is_some());
    assert!(j.is_all_stopped());
}

#[test]
fn a_stop_holds_every_thread_until_it_ends() {
    let mut j = Job::default();
    assert_eq!(j.suspension(1, NONE), Suspension::None);
    j.begin_stop(SIGTSTP, false);
    assert_eq!(j.suspension(1, NONE), Suspension::Stop);
    assert_eq!(j.suspension(2, NONE), Suspension::Stop);
    j.end_stop();
    assert_eq!(j.suspension(1, NONE), Suspension::None);
    assert!(j.is_idle());
}

#[test]
fn a_held_thread_stays_when_the_others_go_on() {
    let mut j = Job::default();
    j.begin_stop(SIGTRAP, true);
    j.end_stop();
    assert_eq!(j.suspension(1, HELD), Suspension::Stop);
    assert_eq!(j.suspension(2, NONE), Suspension::None);
}

#[test]
fn a_wait_hears_of_a_stop_once() {
    let mut j = Job::default();
    j.begin_stop(SIGSTOP, false);
    j.park();
    let _ = j.changed(1);
    assert_eq!(j.report(WCONTINUED, false), None);
    let look = j.report(WUNTRACED | WNOWAIT, false);
    assert_eq!(look, Some(Report::Stopped(SIGSTOP)));
    assert_eq!(j.report(WUNTRACED, false), look);
    assert_eq!(j.report(WUNTRACED, false), None);
    assert_eq!(look.map(Report::status), Some(0x117f));
}

#[test]
fn a_debugger_hears_once_every_thread_is_stopped() {
    let mut j = Job::default();
    j.begin_stop(SIGTRAP, true);
    j.park();
    let _ = j.changed(2);
    assert_eq!(j.report(WTRAPPED, true), None);
    j.park();
    let _ = j.changed(2);
    // Not a process without a debugger.
    assert_eq!(j.report(WTRAPPED, false), None);
    assert!(!j.is_debuggers());
    assert_eq!(j.report(WTRAPPED, true), Some(Report::Trapped(SIGTRAP)));
    assert!(j.is_debuggers());
}

#[test]
fn a_thread_that_ran_for_its_debugger_is_reported_again() {
    let mut j = Job::default();
    // Nothing to report without a stop.
    j.rearm();
    assert!(!j.is_stopped());
    j.begin_stop(SIGTRAP, true);
    j.park();
    let _ = j.changed(1);
    assert!(j.report(WTRAPPED, true).is_some());
    j.unpark();
    j.rearm();
    assert!(!j.is_debuggers());
    assert_eq!(j.report(WTRAPPED, true), None);
    j.park();
    assert!(j.changed(1).tell.is_some());
    assert!(j.report(WTRAPPED, true).is_some());
}

#[test]
fn without_its_debugger_a_stop_is_an_ordinary_one() {
    let mut j = Job::default();
    j.begin_stop(SIGTRAP, true);
    j.forget_debugger();
    assert!(j.is_stopped());
    assert!(!j.stop().unwrap().trace);
}

/// A process with one thread, stopped.
fn stopped() -> Job {
    let mut j = Job::default();
    j.begin_stop(SIGSTOP, false);
    j.park();
    assert!(j.changed(1).tell.is_some());
    j
}

#[test]
fn a_wait_does_not_hear_of_a_stop_in_progress() {
    let mut j = Job::default();
    j.begin_stop(SIGSTOP, false);
    j.park();
    let _ = j.changed(2);
    assert_eq!(j.report(WUNTRACED, false), None);
    // Nor does a debugger's wait, with either option.
    assert_eq!(j.report(WUNTRACED | WTRAPPED, true), None);
    j.park();
    let _ = j.changed(2);
    assert_eq!(j.report(WUNTRACED, false), Some(Report::Stopped(SIGSTOP)));
}

#[test]
fn a_continue_is_reported_once() {
    let mut j = Job::default();
    assert_eq!(j.resume(SIGCONT), Resumed::No);
    assert_eq!(j.report(WCONTINUED, false), None);
    let mut j = stopped();
    assert_eq!(j.resume(SIGCONT), Resumed::Told);
    assert_eq!(
        j.report(WCONTINUED | WNOWAIT, false),
        Some(Report::Continued)
    );
    assert_eq!(j.report(WCONTINUED, false), Some(Report::Continued));
    assert_eq!(j.report(WCONTINUED, false), None);
}

#[test]
fn sigkill_ends_a_stop_in_silence() {
    let mut j = stopped();
    assert_eq!(j.resume(SIGKILL), Resumed::Quietly);
    assert_eq!(j.report(WCONTINUED | WUNTRACED, false), None);
}

#[test]
fn a_stop_nobody_heard_of_ends_in_silence() {
    let mut j = Job::default();
    j.begin_stop(SIGSTOP, false);
    j.park();
    let _ = j.changed(2);
    assert_eq!(j.resume(SIGCONT), Resumed::Quietly);
    assert_eq!(j.report(WCONTINUED | WUNTRACED, false), None);
}

#[test]
fn a_stop_signal_withdraws_a_continue() {
    let mut j = stopped();
    assert_eq!(j.resume(SIGCONT), Resumed::Told);
    assert!(j.withdraw_continue());
    assert!(!j.withdraw_continue());
    assert_eq!(j.report(WCONTINUED, false), None);
}

#[test]
fn the_only_thread_is_alone_already() {
    let mut j = Job::default();
    assert_eq!(j.single(1, Mode::Exit, 1), Alone::Already);
    assert!(j.is_idle());
}

#[test]
fn a_boundary_waits_for_every_other_thread_to_park() {
    let mut j = Job::default();
    assert_eq!(j.single(1, Mode::Boundary, 3), Alone::Wait);
    assert_eq!(j.suspension(1, NONE), Suspension::None);
    assert_eq!(j.suspension(2, NONE), Suspension::Single(Mode::Boundary));
    j.park();
    j.park();
    assert!(!j.is_alone(3));
    assert!(j.changed(3).wake_single);
    j.park();
    assert!(j.is_alone(3));
    // Only the thread that asked ends it.
    j.end_single(2);
    assert_eq!(j.suspension(2, NONE), Suspension::Single(Mode::Boundary));
    j.end_single(1);
    assert_eq!(j.suspension(2, NONE), Suspension::None);
}

#[test]
fn an_exit_waits_for_the_others_to_leave() {
    let mut j = Job::default();
    assert_eq!(j.single(1, Mode::Boundary, 2), Alone::Wait);
    // `exec`, past the point of no return.
    assert_eq!(j.single(1, Mode::Exit, 2), Alone::Wait);
    assert!(j.is_exiting());
    j.park();
    j.park();
    assert!(!j.is_alone(2));
    assert!(j.is_alone(1));
}

#[test]
fn a_second_thread_that_wants_to_be_alone_goes_back() {
    let mut j = Job::default();
    assert_eq!(j.single(1, Mode::Boundary, 2), Alone::Wait);
    assert_eq!(j.single(2, Mode::Exit, 2), Alone::Another);
    assert!(!j.is_exiting());
}

#[test]
fn being_alone_comes_before_a_stop() {
    let mut j = Job::default();
    assert_eq!(j.single(1, Mode::Exit, 2), Alone::Wait);
    j.begin_stop(SIGTRAP, true);
    assert_eq!(j.suspension(2, NONE), Suspension::Single(Mode::Exit));
    // But one that reports its exit waits for its debugger.
    assert_eq!(j.suspension(2, EXITING), Suspension::Stop);
    assert_eq!(j.suspension(1, NONE), Suspension::Stop);
    j.begin_stop(SIGSTOP, false);
    assert_eq!(j.suspension(2, EXITING), Suspension::Single(Mode::Exit));
}
