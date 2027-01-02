// SPDX-License-Identifier: BSD-2-Clause
use alloc::vec;
use alloc::vec::Vec;

use super::{Bioq, batch_size};
use crate::bio::{Bio, BioOp};

fn bio(op: BioOp, offset: u64, len: usize) -> Bio {
    Bio::new(op, offset, vec![0u8; len].into(), |_, _| {})
}

fn read(offset: u64) -> Bio {
    bio(BioOp::Read, offset, 10)
}

fn write(offset: u64) -> Bio {
    bio(BioOp::Write, offset, 10)
}

fn flush() -> Bio {
    bio(BioOp::Flush, 0, 0)
}

fn order(q: &Bioq) -> Vec<u64> {
    q.iter().map(|b| b.offset).collect()
}

fn take(q: &mut Bioq) -> u64 {
    let b = q.pop_front().expect("a request");
    let at = b.offset;
    b.complete(Ok(()));
    at
}

fn finish(mut q: Bioq) {
    for b in q.drain() {
        b.complete(Ok(()));
    }
}

#[test]
fn sorts_ascending_from_the_head() {
    let mut q = Bioq::new();
    for at in [300, 100, 200, 100] {
        q.disksort(read(at));
    }
    assert_eq!(order(&q), [100, 100, 200, 300]);
    finish(q);
}

#[test]
fn equal_offsets_keep_arrival_order() {
    let mut q = Bioq::new();
    q.disksort(read(100));
    q.disksort(write(100));
    let ops: Vec<BioOp> = q.iter().map(|b| b.op).collect();
    assert_eq!(ops, [BioOp::Read, BioOp::Write]);
    finish(q);
}

#[test]
fn what_is_behind_the_head_waits_for_the_next_pass() {
    let mut q = Bioq::new();
    for at in [100, 200, 300] {
        q.disksort(read(at));
    }
    // The head is at 110 now.
    assert_eq!(take(&mut q), 100);
    q.disksort(read(50));
    q.disksort(read(110));
    q.disksort(read(109));
    q.disksort(read(20));
    assert_eq!(order(&q), [110, 200, 300, 20, 50, 109]);
    finish(q);
}

#[test]
fn the_head_moves_by_a_delete_s_length() {
    let mut q = Bioq::new();
    q.disksort(bio(BioOp::Delete(1000), 100, 0));
    q.disksort(read(5000));
    assert_eq!(take(&mut q), 100);
    q.disksort(read(1099));
    q.disksort(read(1100));
    assert_eq!(order(&q), [1100, 5000, 1099]);
    finish(q);
}

#[test]
fn a_flush_is_a_barrier() {
    let mut q = Bioq::new();
    q.disksort(read(300));
    q.disksort(flush());
    q.disksort(read(100));
    q.disksort(read(200));
    let ops: Vec<(BioOp, u64)> = q.iter().map(|b| (b.op, b.offset)).collect();
    assert_eq!(
        ops,
        [
            (BioOp::Read, 300),
            (BioOp::Flush, 0),
            (BioOp::Read, 100),
            (BioOp::Read, 200)
        ]
    );
    finish(q);
}

#[test]
fn a_barrier_sets_the_head_until_it_is_passed() {
    let mut q = Bioq::new();
    q.disksort(read(300));
    q.push_back(write(500));
    q.disksort(read(100));
    q.disksort(read(600));
    // Sorted from 500, the barrier's offset, and behind it.
    assert_eq!(order(&q), [300, 500, 600, 100]);
    // Taking up to the barrier leaves the head at 500.
    assert_eq!(take(&mut q), 300);
    q.disksort(read(400));
    assert_eq!(order(&q), [500, 600, 100, 400]);
    assert_eq!(take(&mut q), 500);
    q.disksort(read(550));
    assert_eq!(order(&q), [550, 600, 100, 400]);
    // Past the barrier the head follows what is taken: it is at 560.
    assert_eq!(take(&mut q), 550);
    q.disksort(read(555));
    assert_eq!(order(&q), [600, 100, 400, 555]);
    finish(q);
}

#[test]
fn a_full_batch_makes_a_barrier() {
    let mut q = Bioq::new();
    // One more than the batch is sorted in; each goes in front of the last.
    let sorted = u64::try_from(batch_size()).expect("a batch") + 1;
    for i in 0..sorted {
        q.disksort(read(10_000 - i));
    }
    assert_eq!(q.front().map(|b| b.offset), Some(10_000 - (sorted - 1)));
    // The next would sort to the front and goes to the end.
    q.disksort(read(1));
    assert_eq!(order(&q).last(), Some(&1));
    // It is a barrier, and the count starts again.
    q.disksort(read(5));
    q.disksort(read(3));
    let o = order(&q);
    assert_eq!(o[o.len() - 3..], [1, 3, 5]);
    finish(q);
}

#[test]
fn a_request_put_back_stays_in_front() {
    let mut q = Bioq::new();
    for at in [100, 200] {
        q.disksort(read(at));
    }
    let b = q.pop_front().expect("a request");
    q.push_front(b);
    // The head is back at 100, so 50 is behind it and 150 ahead.
    q.disksort(read(50));
    q.disksort(read(150));
    assert_eq!(order(&q), [100, 150, 200, 50]);
    finish(q);
}

#[test]
fn a_request_put_back_before_a_barrier_keeps_the_barrier() {
    let mut q = Bioq::new();
    q.disksort(read(300));
    q.disksort(flush());
    let b = q.pop_front().expect("a request");
    q.push_front(b);
    q.disksort(read(100));
    assert_eq!(order(&q), [300, 0, 100]);
    finish(q);
}

#[test]
fn unsorted_is_arrival_order() {
    let mut q = Bioq::new();
    for at in [300, 100, 200] {
        q.push(read(at), false);
    }
    assert_eq!(order(&q), [300, 100, 200]);
    assert_eq!(q.len(), 3);
    finish(q);
    let mut q = Bioq::new();
    for at in [300, 100, 200] {
        q.push(read(at), true);
    }
    assert_eq!(order(&q), [100, 200, 300]);
    finish(q);
}
