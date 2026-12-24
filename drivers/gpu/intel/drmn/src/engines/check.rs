// SPDX-License-Identifier: BSD-2-Clause
//! Checks of the engines on the hardware, for `dev.drmn.N.check_engines`:
//! copies and fills compared word by word, contexts that take turns, and
//! hangs.

use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::Ordering;

use abi::errno::Errno;
use drm::Fence;
use i915::commands::{self, Commands, END, Work};
use i915::context::Words;
use i915::engine::Engine;
use i915::space::Access;
use sched::Sleepable;

use super::context::{Handle, JobFence};
use super::memory::{AddressSpace, PAGE_WORDS, Pages};
use super::{Gt, JOB_MS, LEAVE_MS, MS, PULSE_MS, TRIES};

/// Where the buffers are in the space: above 4 GiB, across a table's end.
const FROM: u64 = 0x12_3fff_e000;
const TO: u64 = 0x7f00_0000_0000;
const BATCH: u64 = 0x1000;
const NOBODYS: u64 = 0x55_0000_0000;
const PAGES: u16 = 64;
/// Words the small copies are of; a ring holds the commands.
const WORDS: u32 = 300;
/// Enough for anything that does not hang.
const SOON: u64 = 2000 * MS;

const fn pattern(n: usize, seed: u32) -> u32 {
    #[allow(clippy::cast_possible_truncation, reason = "a pattern")]
    let n = n as u32;
    (n ^ seed).wrapping_mul(0x9e37_79b9).rotate_left(seed % 31)
}

/// Buffers in a space of their own.
struct Bench {
    space: Arc<AddressSpace>,
    from: Arc<Pages>,
    to: Arc<Pages>,
    batch: Arc<Pages>,
}

impl Bench {
    fn new(gt: &Gt, s: &Sleepable) -> Result<Self, Errno> {
        let space = AddressSpace::new(&gt.tag, &gt.void)?;
        let pages = |address, count: u16, cached| {
            let p = Arc::new(Pages::new(&gt.tag, usize::from(count))?);
            let access = Access {
                writable: true,
                cached,
            };
            space.map(s, address, &p, access)?;
            Ok::<_, Errno>(p)
        };
        Ok(Self {
            from: pages(FROM, PAGES, true)?,
            to: pages(TO, PAGES, true)?,
            batch: pages(BATCH, 2, true)?,
            space,
        })
    }

    /// Fills `from` with a pattern, and `to` with another.
    fn fresh(&self, seed: u32) {
        for n in 0..self.from.words() {
            self.from.put(n, pattern(n, seed));
            self.to.put(n, !pattern(n, seed));
        }
    }

    /// Whether `to` holds `want` in its first `words` words, and what it held
    /// before in all others.
    fn holds(&self, words: usize, seed: u32, want: impl Fn(usize) -> u32) -> Result<(), String> {
        for n in 0..self.to.words() {
            let want = if n < words {
                want(n)
            } else {
                !pattern(n, seed)
            };
            let got = self.to.get(n);
            if got != want {
                return Err(alloc::format!("word {n} is {got:#010x}, not {want:#010x}"));
            }
        }
        Ok(())
    }

    fn write_batch(&self, c: &Commands) {
        for (n, w) in c.0.iter().chain(&[END, 0]).enumerate() {
            self.batch.put(n, *w);
        }
    }

    fn work(&self, c: Commands, as_batch: bool) -> Work {
        if as_batch {
            self.write_batch(&c);
            Work::Batch { address: BATCH }
        } else {
            Work::Commands(c)
        }
    }
}

fn why(e: Errno) -> String {
    alloc::format!("{e:?}")
}

fn finish(s: &Sleepable, f: &JobFence) -> Result<(), String> {
    let from = sched::now_ns();
    if !f.wait(s, SOON) {
        return Err("a job does not end".into());
    }
    if sched::now_ns() - from >= SOON {
        return Err("a job ended, and no interrupt told of it".into());
    }
    f.outcome().unwrap_or(Ok(())).map_err(why)
}

/// Copies and fills with `e`, by the driver's right and by a program's.
fn copies(gt: &Arc<Gt>, s: &Sleepable, e: Engine) -> Result<(), String> {
    let b = Bench::new(gt, s).map_err(why)?;
    let c = gt.context(e, Arc::clone(&b.space), 0).map_err(why)?;
    let run = |w: &Work| finish(s, &*c.submit(s, w).map_err(why)?);
    let words = WORDS as usize;
    for (seed, as_batch) in [(1, false), (2, true)] {
        b.fresh(seed);
        run(&b.work(commands::copy_words(TO, FROM, WORDS), as_batch))?;
        b.holds(words, seed, |n| pattern(n, seed))?;
        b.fresh(seed);
        run(&b.work(commands::fill_words(TO, WORDS, 0x1234_5678), as_batch))?;
        b.holds(words, seed, |_| 0x1234_5678)?;
        if e == Engine::Copy {
            // All but the last page, to see that it ends where it should.
            let pages = PAGES - 1;
            let words = usize::from(pages) * PAGE_WORDS;
            b.fresh(seed);
            run(&b.work(commands::copy_pages(TO, FROM, pages), as_batch))?;
            b.holds(words, seed, |n| pattern(n, seed))?;
            b.fresh(seed);
            run(&b.work(commands::fill_pages(TO, pages, 0x8765_4321), as_batch))?;
            b.holds(words, seed, |_| 0x8765_4321)?;
        }
    }
    // Nobody's memory reads as zero, and what is written there is lost.
    b.fresh(3);
    run(&b.work(commands::fill_words(NOBODYS, 8, 0xffff_ffff), true))?;
    run(&b.work(commands::copy_words(TO, NOBODYS, 8), true))?;
    b.holds(8, 3, |_| 0)?;
    if !gt.void.is_clean() {
        return Err("the page behind nobody's memory was written".into());
    }
    // Many, so that the ring goes round and its end is met everywhere.
    for n in 0..500 {
        b.to.put(0, 0);
        let count = 1 + n % 97;
        run(&Work::Commands(commands::fill_words(TO, count, n)))?;
        if b.to.get(0) != n {
            return Err(alloc::format!("job {n} of many was not done"));
        }
    }
    Ok(())
}

/// One context never ends, and others get their work done beside it.
fn turns(gt: &Arc<Gt>, s: &Sleepable, e: Engine) -> Result<(), String> {
    let b = Bench::new(gt, s).map_err(why)?;
    let other = Bench::new(gt, s).map_err(why)?;
    b.write_batch(&commands::endless(BATCH, true));
    let context = |b: &Bench| gt.context(e, Arc::clone(&b.space), 0).map_err(why);
    let (busy, quick) = (context(&b)?, context(&other)?);
    let endless = busy
        .submit(s, &Work::Batch { address: BATCH })
        .map_err(why)?;
    let mut longest = 0;
    let result = (0..100).try_for_each(|n| {
        let from = gt.io.0.now_ns();
        let fill = Work::Commands(commands::fill_words(TO, 1, n));
        finish(s, &*quick.submit(s, &fill).map_err(why)?)?;
        longest = longest.max(gt.io.0.now_ns() - from);
        (other.to.get(0) == n)
            .then_some(())
            .ok_or_else(|| "a job beside another was not done".into())
    });
    let ended = endless.signaled();
    // Its end, for it reads its first word again and again.
    b.batch.put(0, END);
    finish(s, &endless)?;
    if ended {
        return Err("what never ends did".into());
    }
    gt.log(format_args!(
        "{}: the longest wait beside an endless job: {} microseconds",
        e.name(),
        longest / 1000
    ));
    result
}

/// Waits until a job that never ends was ended.
fn gave_up(s: &Sleepable, f: &JobFence) -> Result<(), String> {
    if !f.wait(s, 5 * SOON) {
        return Err("a hang was not noticed".into());
    }
    match f.outcome() {
        Some(Err(Errno::EIO)) => Ok(()),
        o => Err(alloc::format!("a hang ended with {o:?}")),
    }
}

/// A job the engine can leave, but that takes too long.
fn too_long(gt: &Arc<Gt>, s: &Sleepable) -> Result<(), String> {
    let b = Bench::new(gt, s).map_err(why)?;
    b.write_batch(&commands::endless(BATCH, true));
    let c = gt
        .context(Engine::Render, Arc::clone(&b.space), 0)
        .map_err(why)?;
    let batch = Work::Batch { address: BATCH };
    let f = c.submit(s, &batch).map_err(why)?;
    gave_up(s, &f)
}

/// Hangs `e`; whoever waits beside it is not to be harmed.
fn hang(gt: &Arc<Gt>, s: &Sleepable, b: &Bench, by: &Handle, n: u32) -> Result<(), String> {
    let e = by.context.engine;
    let own = Bench::new(gt, s).map_err(why)?;
    // A batch the engine cannot leave, or one with a command that is none.
    if n % 5 == 4 {
        own.write_batch(&Commands(alloc::vec![0xffff_ffff; 4]));
    } else {
        own.write_batch(&commands::endless(BATCH, false));
    }
    let hangs = gt.context(e, Arc::clone(&own.space), 0).map_err(why)?;
    // Now and then the engine's own reset is taken for useless.
    if n % 25 == 24 {
        gt.unit(e).in_vain.store(TRIES, Ordering::Relaxed);
    }
    let first = hangs
        .submit(s, &Work::Batch { address: BATCH })
        .map_err(why)?;
    // With nobody to make room for, only the driver's pulse finds it.
    if n % 3 == 2 {
        gave_up(s, &first)?;
    }
    // It is told of its own job only, and may go on.
    let after = hangs
        .submit(s, &Work::Commands(commands::fill_words(TO, 1, n)))
        .map_err(why)?;
    let fill = Work::Commands(commands::fill_words(TO, WORDS, n));
    let beside = by.submit(s, &fill).map_err(why)?;
    gave_up(s, &first)?;
    finish(s, &after)?;
    finish(s, &beside)?;
    if own.to.get(0) != n || hangs.is_banned() {
        return Err("a context did not go on after its hang".into());
    }
    let all = (0..WORDS as usize).all(|w| b.to.get(w) == n);
    all.then_some(())
        .ok_or_else(|| "a job beside a hang was not done".into())
}

/// A context that hangs again and again is shut out.
fn shut_out(gt: &Arc<Gt>, s: &Sleepable) -> Result<(), String> {
    let b = Bench::new(gt, s).map_err(why)?;
    b.write_batch(&commands::endless(BATCH, false));
    let c = gt
        .context(Engine::Copy, Arc::clone(&b.space), 0)
        .map_err(why)?;
    for _ in 0..3 {
        let f = c.submit(s, &Work::Batch { address: BATCH }).map_err(why)?;
        gave_up(s, &f)?;
    }
    match c.submit(s, &Work::Nothing) {
        Err(Errno::EIO) if c.is_banned() => Ok(()),
        r => Err(alloc::format!("three hangs, and still {:?}", r.map(|_| ()))),
    }
}

pub(super) fn run(gt: &Arc<Gt>, s: &Sleepable, hangs: u32) -> Result<(), String> {
    for e in Engine::ALL {
        copies(gt, s, e).map_err(|w| alloc::format!("{}: copies: {w}", e.name()))?;
        turns(gt, s, e).map_err(|w| alloc::format!("{}: turns: {w}", e.name()))?;
    }
    gt.log(format_args!(
        "copies, fills and turns are good on all engines"
    ));
    if hangs == 0 {
        return Ok(());
    }
    let before = gt.full_resets.load(Ordering::Relaxed);
    let from = gt.io.0.now_ns();
    // Sooner, or a thousand take an hour.
    gt.limits.leave.store(20, Ordering::Relaxed);
    gt.limits.pulse.store(50, Ordering::Relaxed);
    let result = many_hangs(gt, s, hangs)
        .and_then(|()| shut_out(gt, s))
        .and_then(|()| {
            gt.limits.job.store(300, Ordering::Relaxed);
            too_long(gt, s).map_err(|w| alloc::format!("a job that takes too long: {w}"))
        });
    gt.limits.job.store(JOB_MS, Ordering::Relaxed);
    gt.limits.leave.store(LEAVE_MS, Ordering::Relaxed);
    gt.limits.pulse.store(PULSE_MS, Ordering::Relaxed);
    gt.log(format_args!(
        "hangs: {} milliseconds, {} resets of everything",
        (gt.io.0.now_ns() - from) / MS,
        gt.full_resets.load(Ordering::Relaxed) - before
    ));
    result
}

fn many_hangs(gt: &Arc<Gt>, s: &Sleepable, hangs: u32) -> Result<(), String> {
    for (round, e) in (0..hangs).zip(Engine::ALL.into_iter().cycle()) {
        let failed = |w| alloc::format!("{}: hang {round}: {w}", e.name());
        let b = Bench::new(gt, s).map_err(|e| failed(why(e)))?;
        let by = gt
            .context(e, Arc::clone(&b.space), 0)
            .map_err(|e| failed(why(e)))?;
        hang(gt, s, &b, &by, round).map_err(failed)?;
    }
    Ok(())
}
