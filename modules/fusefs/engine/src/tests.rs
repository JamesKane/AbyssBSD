// SPDX-License-Identifier: BSD-2-Clause
//! Host tests of the protocol and the queues.

use alloc::vec::Vec;

use abi::errno::Errno;

use crate::agree::{self, Agreed, BLOCK, CacheMode};
use crate::errnos::from_linux;
use crate::options::{Options, number};
use crate::session::{Claim, Claimed, Interrupted, Queue};
use crate::wire::{Fields, Op, REQUEST_HEADER, ReplyHeader, Request, VERSION, Version, Who};

const WHO: Who = Who {
    uid: 1001,
    gid: 20,
    pid: 77,
};

fn lookup(name: &[u8]) -> Request {
    Request::new(Op::Lookup, 1, WHO, name.len() + 1)
        .unwrap()
        .name(name)
}

fn reply(unique: u64, error: i32, body: usize) -> ReplyHeader {
    ReplyHeader {
        len: u32::try_from(16 + body).unwrap(),
        error,
        unique,
    }
}

fn answer(c: Result<Claim<u32>, Errno>) -> Claimed<u32> {
    match c {
        Ok(Claim::Answer(a)) => a,
        other => panic!("not an answer: {other:?}"),
    }
}

#[test]
fn a_request_is_laid_out_as_the_daemon_reads_it() {
    let mut q = Queue::new();
    assert_eq!(q.send(lookup(b"file"), Some(1u32)), Ok(1));
    let m = q.take_next().unwrap();
    assert_eq!(m.len(), REQUEST_HEADER + 5);
    let mut f = Fields::new(&m);
    assert_eq!((f.u32(), f.u32()), (45, 1));
    assert_eq!((f.u64(), f.u64()), (1, 1));
    assert_eq!((f.u32(), f.u32(), f.u32(), f.u32()), (1001, 20, 77, 0));
    assert_eq!(f.rest(), b"file\0");
}

#[test]
fn an_answer_reaches_its_waiter_once() {
    let mut q = Queue::new();
    let a = q.send(lookup(b"a"), Some(1u32)).unwrap();
    let b = q.send(lookup(b"b"), Some(2u32)).unwrap();
    assert_eq!(q.pending(), 2);
    let _ = (q.take_next(), q.take_next());
    let c = answer(q.claim(&reply(b, 0, 128), 128, false));
    assert_eq!((c.waiter, c.error), (Some(2), None));
    assert!(c.accepts(128, VERSION));
    assert!(!c.accepts(127, VERSION));
    assert_eq!(
        q.claim(&reply(b, 0, 128), 128, false).unwrap_err(),
        Errno::EINVAL
    );
    let c = answer(q.claim(&reply(a, -2, 0), 0, false));
    assert_eq!((c.waiter, c.error), (Some(1), Some(Errno::ENOENT)));
    assert!(!q.is_dead());
}

#[test]
fn a_message_that_contradicts_itself_ends_the_session() {
    // A length that is not the write's.
    let mut q = Queue::new();
    let a = q.send(lookup(b"a"), Some(1u32)).unwrap();
    assert_eq!(
        q.claim(&reply(a, 0, 100), 128, false).unwrap_err(),
        Errno::EINVAL
    );
    assert!(q.is_dead());
    assert_eq!(q.close(), [1]);
    assert_eq!(q.send(lookup(b"a"), Some(1)), Err(Errno::ENOTCONN));
    // An error with a body. A proper answer after it still counts (FreeBSD's
    // `bad_server:ErrorWithPayload`).
    let mut q = Queue::new();
    let a = q.send(lookup(b"a"), Some(1u32)).unwrap();
    assert!(q.claim(&reply(a, -5, 8), 8, false).is_err());
    assert!(q.is_dead());
    let c = answer(q.claim(&reply(a, -5, 0), 0, false));
    assert_eq!((c.waiter, c.error), (Some(1), Some(Errno::EIO)));
    // A notification's code is not an error.
    let mut q = Queue::<u32>::new();
    assert!(matches!(
        q.claim(&reply(0, 3, 8), 8, true),
        Ok(Claim::Notice(3))
    ));
    assert!(!q.is_dead());
}

#[test]
fn an_error_out_of_range_is_eio_and_refused() {
    for error in [5, -98, i32::MIN, i32::MAX] {
        let mut q = Queue::new();
        let a = q.send(lookup(b"a"), Some(1u32)).unwrap();
        let c = answer(q.claim(&reply(a, error, 0), 0, false));
        assert_eq!(
            (c.error, c.refuse),
            (Some(Errno::EIO), Some(Errno::EINVAL)),
            "{error}"
        );
    }
}

#[test]
fn linux_numbers_are_translated() {
    assert_eq!(from_linux(38), Some(Errno::ENOSYS));
    assert_eq!(from_linux(61), Some(Errno::ENOATTR));
    assert_eq!(from_linux(107), Some(Errno::ENOTCONN));
    assert_eq!(from_linux(110), Some(Errno::ETIMEDOUT));
    assert_eq!(from_linux(122), Some(Errno::EDQUOT));
    assert_eq!(from_linux(133), Some(Errno::EINVAL));
    for n in [0, -1, 134, i32::MIN] {
        assert_eq!(from_linux(n), None);
    }
    let mut q = Queue::new();
    let a = q.send(lookup(b"a"), Some(1u32)).unwrap();
    // One Linux does not have leaves the request as it was.
    assert_eq!(
        q.claim(&reply(a, -500, 0), 0, true).unwrap_err(),
        Errno::EINVAL
    );
    assert!(!q.is_dead());
    let c = answer(q.claim(&reply(a, -39, 0), 0, true));
    assert_eq!(c.error, Some(Errno::ENOTEMPTY));
}

#[test]
fn an_unread_request_is_withdrawn() {
    let mut q = Queue::new();
    let a = q.send(lookup(b"a"), Some(1u32)).unwrap();
    let b = q.send(lookup(b"b"), Some(2)).unwrap();
    assert_eq!(q.interrupt(b, true), Interrupted::Withdrawn);
    assert_eq!(q.pending(), 1);
    assert!(q.claim(&reply(b, 0, 0), 0, false).is_err());
    let _ = q.take_next();
    assert_eq!(q.interrupt(a, false), Interrupted::Nothing);
    assert_eq!(q.pending(), 0);
}

#[test]
fn a_read_request_is_interrupted_by_a_message() {
    let mut q = Queue::new();
    let a = q.send(lookup(b"a"), Some(1u32)).unwrap();
    let _ = q.take_next();
    q.send(lookup(b"later"), Some(2)).unwrap();
    assert_eq!(q.interrupt(a, true), Interrupted::Asked);
    assert_eq!(q.interrupt(a, true), Interrupted::Nothing);
    // It goes before what was queued.
    let m = q.take_next().unwrap();
    let mut f = Fields::new(&m);
    assert_eq!((f.u32(), f.u32()), (48, Op::Interrupt as u32));
    let i = f.u64();
    assert_eq!(f.u64(), 1);
    assert_eq!((f.u32(), f.u32(), f.u32(), f.u32()), (1001, 20, 77, 0));
    assert_eq!(f.u64(), a);
    // "Not seen yet": asked again.
    let again = -Errno::EAGAIN.get();
    assert!(matches!(
        q.claim(&reply(i, again, 0), 0, false),
        Ok(Claim::Done)
    ));
    let m = q.take_next().unwrap();
    let i2 = Fields::new(&m[8..]).u64();
    assert_ne!(i, i2);
    // The request's own answer settles both, and a late word on the second is no error.
    let c = answer(q.claim(&reply(a, -4, 0), 0, false));
    assert_eq!((c.waiter, c.error), (Some(1), Some(Errno::EINTR)));
    assert!(matches!(
        q.claim(&reply(i2, again, 0), 0, false),
        Ok(Claim::Done)
    ));
    assert!(q.claim(&reply(i2, 0, 0), 0, false).is_err());
}

#[test]
fn a_daemon_may_know_no_interrupt() {
    let mut q = Queue::new();
    let a = q.send(lookup(b"a"), Some(1u32)).unwrap();
    let _ = q.take_next();
    assert_eq!(q.interrupt(a, true), Interrupted::Asked);
    let m = q.take_next().unwrap();
    let i = Fields::new(&m[8..]).u64();
    let r = q.claim(&reply(i, -Errno::ENOSYS.get(), 0), 0, false);
    assert!(matches!(r, Ok(Claim::NoInterrupt)));
    assert_eq!(answer(q.claim(&reply(a, 0, 0), 0, false)).waiter, Some(1));
}

#[test]
fn an_abandoned_answer_is_taken_and_dropped() {
    let mut q = Queue::new();
    let a = q.send(lookup(b"a"), Some(1u32)).unwrap();
    let _ = q.take_next();
    q.abandon(a);
    assert_eq!(answer(q.claim(&reply(a, 0, 128), 128, false)).waiter, None);
    q.tell(Request::new(Op::Forget, 5, WHO, 8).unwrap().u64(1))
        .unwrap();
    assert_eq!(q.pending(), 1);
    q.send(lookup(b"b"), Some(2)).unwrap();
    assert_eq!(q.close(), [2]);
    assert_eq!(q.pending(), 0);
}

fn init(major: u32, minor: u32, len: usize, flags: u32) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [major, minor, 3 * BLOCK, flags, 0, 131_072, 100] {
        b.extend_from_slice(&u32::to_ne_bytes(v));
    }
    b.resize(len, 0);
    b
}

#[test]
fn init_offers_what_freebsd_does() {
    let mut q = Queue::<u32>::new();
    q.send(agree::request(WHO).unwrap(), None).unwrap();
    let m = q.take_next().unwrap();
    assert_eq!(m.len(), 56);
    let mut f = Fields::new(&m[40..]);
    assert_eq!((f.u32(), f.u32(), f.u32()), (7, 35, 65536));
    assert_eq!(f.u32(), 0x2103_0033);
}

#[test]
fn init_settles_by_version() {
    let wt = CacheMode::WriteThrough;
    let a = Agreed::parse(&init(7, 35, 64, 1 << 16 | 1 << 29 | 2), wt).unwrap();
    assert_eq!(
        (a.max_write, a.readahead, a.time_gran, a.unknown),
        (131_072, 3, 100, 0)
    );
    assert_eq!(a.cache, CacheMode::WriteBack);
    assert!(a.setxattr_ext && a.posix_locks && !a.async_read && !a.lookup_dot);
    // An old one gets the default mode, and is spared what it cannot know.
    let a = Agreed::parse(&init(7, 6, 24, 1 << 16), CacheMode::Uncached).unwrap();
    assert_eq!((a.cache, a.time_gran), (CacheMode::Uncached, 1));
    assert_ne!(a.unknown & Op::Interrupt.bit(), 0);
    assert_ne!(a.unknown & Op::Destroy.bit(), 0);
    let a = Agreed::parse(&init(7, 4, 8, 0), wt).unwrap();
    assert_eq!((a.max_write, a.readahead), (4096, 0));
    assert_eq!(
        Agreed::parse(&init(7, 3, 8, 0), wt),
        Err(Errno::EPROTONOSUPPORT)
    );
    assert_eq!(Agreed::parse(&init(7, 35, 8, 0), wt), Err(Errno::EINVAL));
    assert_eq!(Agreed::parse(&[], wt), Err(Errno::EPROTONOSUPPORT));
}

#[test]
fn sizes_follow_the_daemons_version() {
    let old = Version { major: 7, minor: 8 };
    for (op, new_len, old_len) in [
        (Op::Lookup, 128, 120),
        (Op::Create, 144, 136),
        (Op::Getattr, 104, 96),
    ] {
        assert!(op.accepts(new_len, 0, VERSION) && !op.accepts(old_len, 0, VERSION));
        assert!(op.accepts(old_len, 0, old) && !op.accepts(new_len, 0, old));
    }
    assert!(Op::Read.accepts(0, 10, VERSION) && Op::Read.accepts(10, 10, VERSION));
    assert!(!Op::Read.accepts(11, 10, VERSION));
    assert!(Op::Readlink.accepts(4096, 0, VERSION) && !Op::Readlink.accepts(4097, 0, VERSION));
}

#[test]
fn options_are_read_as_sscanf_would() {
    for (text, n) in [
        (&b"12"[..], Some(12)),
        (b" 7x", Some(7)),
        (b"-1", Some(u32::MAX)),
        (b"", None),
        (b"x", None),
    ] {
        assert_eq!(number(text), n, "{text:?}");
    }
    let get = |given: &'static [(&'static [u8], &'static [u8])]| {
        Options::parse(move |n| given.iter().find(|(g, _)| *g == n).map(|(_, v)| *v))
    };
    let plain = get(&[]);
    assert_eq!((plain.max_read, plain.timeout), (u32::MAX, 60));
    assert!(!plain.allow_other && !plain.linux_errnos);
    let o = get(&[
        (b"allow_other", b""),
        (b"timeout=", b"5000"),
        (b"linux_errnos", b"1"),
    ]);
    assert!(o.allow_other && o.linux_errnos);
    assert_eq!(o.timeout, 600);
    assert_eq!(get(&[(b"timeout=", b"4000000000")]).timeout, 0);
    assert!(!plain.unchanged_by(&o));
    assert!(plain.unchanged_by(&get(&[(b"linux_errnos", b"1")])));
}

mod files {
    use std::vec::Vec;

    use abi::errno::Errno;

    use crate::names::{Named, Names};
    use crate::node::*;
    use crate::wire::{VERSION, Version};

    fn attr(size: u64) -> Attr {
        Attr {
            ino: 9,
            size,
            mode: 0o100_644,
            nlink: 1,
            ..Attr::default()
        }
    }

    const SECOND: Time = Time { sec: 1, nsec: 0 };

    #[test]
    fn an_entry_reads_as_the_header_lays_it_out() {
        let mut b = Vec::new();
        for v in [5u64, 6, 7, 8] {
            b.extend(v.to_ne_bytes());
        }
        for v in [70u32, 80] {
            b.extend(v.to_ne_bytes());
        }
        for v in [9u64, 1000, 2, 11, 12, 13] {
            b.extend(v.to_ne_bytes());
        }
        for v in [110u32, 120, 130, 0o100_600, 3, 14, 15, 16, 512, 0] {
            b.extend(v.to_ne_bytes());
        }
        assert_eq!(b.len(), 128);
        let (e, rest) = Entry::parse(&b, VERSION);
        assert_eq!((e.node, e.generation), (5, 6));
        assert_eq!(e.valid, Time { sec: 7, nsec: 70 });
        assert_eq!(e.attr_valid, Time { sec: 8, nsec: 80 });
        assert_eq!((e.attr.ino, e.attr.size, e.attr.blocks), (9, 1000, 2));
        assert_eq!(e.attr.ctime, Time { sec: 13, nsec: 130 });
        assert_eq!((e.attr.uid, e.attr.gid, e.attr.rdev), (14, 15, 16));
        assert_eq!(e.attr.blksize, 512);
        assert!(rest.rest().is_empty());
        // Before 7.9 an open file followed 8 bytes earlier.
        let old = Version { major: 7, minor: 8 };
        assert_eq!(Entry::parse(&b, old).1.rest().len(), 8);
        assert_eq!(e.check_new(0o100_000), Ok(()));
        assert_eq!(e.check_new(0o040_000), Err(Errno::EINVAL));
        assert_eq!(Entry { node: 1, ..e }.check_new(0o100_000), Err(Errno::EIO));
        assert_eq!(Entry { node: 0, ..e }.check_new(0o100_000), Err(Errno::EIO));
    }

    #[test]
    fn a_validity_is_bounded() {
        assert_eq!(
            Time {
                sec: u64::MAX,
                nsec: 0
            }
            .after(5),
            u64::MAX
        );
        assert_eq!(
            Time {
                sec: 0,
                nsec: u32::MAX
            }
            .after(1),
            1_000_000_000
        );
        assert_eq!(SECOND.after(5), 1_000_000_005);
    }

    #[test]
    fn attributes_hold_as_long_as_the_daemon_says() {
        let mut k = Known::default();
        assert!(k.current(0).is_none());
        assert_eq!(k.size(0), None);
        k.take(attr(10), SECOND, 100, false);
        assert_eq!(k.current(100).map(|a| a.size), Some(10));
        assert!(k.current(1_000_000_100).is_none());
        // Without a validity only the size is remembered.
        let (_, t) = k.take(attr(20), Time::default(), 200, false);
        assert_eq!(t.resized_from, Some(10));
        assert!(!t.under_writes);
        assert!(k.current(200).is_none());
        assert_eq!(k.last().size, 20);
    }

    #[test]
    fn a_getattr_does_not_undo_what_the_kernel_changed() {
        let mut k = Known::default();
        k.take(attr(10), SECOND, 0, false);
        k.resize(50);
        let t = Time { sec: 77, nsec: 7 };
        k.touch(
            t,
            Dirty {
                size: true,
                mtime: true,
                ..Dirty::default()
            },
        );
        let (seen, what) = k.take(attr(10), SECOND, 10, true);
        assert_eq!((seen.size, seen.mtime), (50, t));
        assert_eq!(seen.atime, Time::default());
        assert_eq!(what.resized_from, None);
        // A lookup's attributes do, and that is the daemon's mistake.
        let (_, what) = k.take(attr(10), SECOND, 10, false);
        assert_eq!(what.resized_from, Some(50));
        assert!(what.under_writes && what.too_early);
        k.told(true);
        assert!(!k.dirty.mtime && k.dirty.size);
    }

    #[test]
    fn a_handle_is_found_by_use_and_user() {
        let me = User {
            uid: 1,
            rgid: 1,
            pid: 10,
        };
        let you = User {
            uid: 2,
            rgid: 2,
            pid: 20,
        };
        let mut hs = Handles::default();
        let add = |hs: &mut Handles, id, usage, user| {
            hs.add(Handle {
                id,
                usage,
                user,
                flags: 0,
            });
        };
        add(&mut hs, 1, Use::Read, you);
        add(&mut hs, 2, Use::Both, me);
        // An open may share only its own user's.
        assert_eq!(hs.owned(Use::Read, me).map(|h| h.id), Some(2));
        assert_eq!(hs.owned(Use::Execute, me), None);
        assert_eq!(hs.owned(Use::Write, you), None);
        // A read takes any that reads, the same use first.
        assert_eq!(hs.serving(Use::Read, Some(me)).map(|h| h.id), Some(1));
        assert_eq!(hs.serving(Use::Write, Some(you)).map(|h| h.id), Some(2));
        add(&mut hs, 3, Use::Read, me);
        assert_eq!(hs.serving(Use::Read, Some(you)).map(|h| h.id), Some(1));
        assert_eq!(hs.serving(Use::Read, None).map(|h| h.id), Some(3));
        assert_eq!(hs.take().len(), 3);
        assert!(hs.is_empty());
    }

    #[test]
    fn names_run_out_and_go_with_their_node() {
        let mut n = Names::new();
        n.put(1, b"a", Named::Node(5), 100);
        n.put(1, b"b", Named::Node(5), 200);
        n.put(5, b"in", Named::Node(6), 200);
        n.put(1, b"none", Named::Absent, 100);
        assert_eq!(n.get(1, b"a", 99), Some(Named::Node(5)));
        assert_eq!(n.get(1, b"none", 99), Some(Named::Absent));
        assert_eq!(n.get(1, b"none", 100), None);
        // One name of a node ran out, and with it the others and those below.
        assert_eq!(n.get(1, b"a", 100), None);
        assert_eq!(n.get(1, b"b", 100), None);
        assert!(n.is_empty());
        n.put(1, b"x", Named::Node(7), 9);
        n.put(1, b"x", Named::Node(8), 9);
        n.forget(7);
        assert_eq!(n.get(1, b"x", 0), Some(Named::Node(8)));
        n.put(u64::MAX, b"y", Named::Node(u64::MAX), 9);
        n.forget(u64::MAX);
        assert_eq!(n.len(), 1);
    }

    #[test]
    fn a_listing_ends_where_its_bytes_do() {
        let mut b = Vec::new();
        for (ino, off, name) in [(5u64, 1u64, &b"abc"[..]), (6, 2, b"12345678")] {
            b.extend(ino.to_ne_bytes());
            b.extend(off.to_ne_bytes());
            b.extend(u32::try_from(name.len()).unwrap().to_ne_bytes());
            b.extend(8u32.to_ne_bytes());
            b.extend(name);
            b.resize(b.len().next_multiple_of(8), 0);
        }
        let mut rest = &b[..];
        let a = Listed::next(&mut rest).unwrap().unwrap();
        assert_eq!((a.ino, a.next, a.kind, a.name), (5, 1, 8, &b"abc"[..]));
        let mut cut = &rest[..rest.len() - 1];
        assert_eq!(Listed::next(&mut cut), Ok(None));
        assert_eq!(Listed::next(&mut rest).unwrap().unwrap().name, b"12345678");
        assert_eq!(Listed::next(&mut rest), Ok(None));
        for len in [0u32, 256, u32::MAX] {
            let mut bad = std::vec![0; 1000];
            bad[16..20].copy_from_slice(&len.to_ne_bytes());
            let r = Listed::next(&mut &bad[..]);
            assert_eq!(
                r,
                if len == u32::MAX {
                    Ok(None)
                } else {
                    Err(Errno::EINVAL)
                }
            );
        }
    }
}

#[test]
fn only_the_notifications_freebsd_does_are_known() {
    use crate::session::Notice;
    let known: Vec<_> = (0..8).map(Notice::of).collect();
    assert_eq!(known[2], Some(Notice::Inode));
    assert_eq!(known[3], Some(Notice::Entry));
    assert_eq!(known.iter().flatten().count(), 2);
}

#[test]
fn a_list_of_attributes_is_split_by_prefix() {
    use crate::xattr::names;
    let list = b"user.a\0system.b\0user.cd\0";
    assert_eq!(
        names(list, b"user.").unwrap(),
        [b"a".to_vec(), b"cd".to_vec()]
    );
    assert_eq!(names(b"user.a\0\0user.b\0", b"user.").unwrap().len(), 1);
    assert!(names(b"", b"user.").unwrap().is_empty());
    assert_eq!(names(b"user.a", b"user."), Err(Errno::EIO));
    let mut long = b"user.".to_vec();
    long.extend([b'x'; 255]);
    long.push(0);
    assert_eq!(names(&long, b"user."), Err(Errno::ENAMETOOLONG));
}
