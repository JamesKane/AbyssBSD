// SPDX-License-Identifier: BSD-2-Clause
//! The engines for programs (docs/graphics/intel-uhd630.md, U4): the requests of
//! `drm-kmod`'s `i915`, by whose name Mesa finds its drivers. Each file has its
//! own buffers, contexts and address spaces.

mod about;
pub(crate) mod bound;
mod buffers;
mod contexts;
mod submit;
mod uapi;

use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use abi::errno::Errno;
use drm::IoctlCx;
use drm::gem::Gem;
use i915::engine::Engine;
use sync::SpinLock;

pub(crate) use self::buffers::Buffer;
use self::contexts::Entry;
use self::uapi::{put_u32, put_u64, u32_at, u64_at};
use crate::engines::{AddressSpace, Gt, Handle};

/// The interface's number for an engine's kind.
fn class(e: Engine) -> u16 {
    match e {
        Engine::Render => 0,
        Engine::Copy => 1,
        Engine::Video => 2,
        Engine::Enhance => 3,
    }
}

fn engine_of(kind: u16, instance: u16) -> Option<Engine> {
    let mut all = Engine::ALL.into_iter().filter(|_| instance == 0);
    all.find(|e| class(*e) == kind)
}

/// Where the engine's kind is in the owner of a fence; the context's number,
/// of 20 bits, is below.
const OWNER_CLASS: u32 = 24;

impl Handle {
    /// What tells its jobs from others on a buffer.
    fn owner(&self) -> u32 {
        u32::from(class(self.engine())) << OWNER_CLASS | self.number()
    }
}

fn class_of_owner(owner: u32) -> Option<u16> {
    (owner != drm::resv::EXTERNAL).then_some((owner >> OWNER_CLASS) as u16)
}

/// The lowest number from 1 on that is not taken.
fn free<T>(all: &BTreeMap<u32, T>) -> Option<u32> {
    let mut next = 1;
    for id in all.keys() {
        if *id == next {
            next = next.checked_add(1)?;
        } else if *id > next {
            break;
        }
    }
    Some(next)
}

/// What a program has on its open file.
struct File {
    contexts: SpinLock<BTreeMap<u32, Entry>>,
    /// Those that have a number.
    spaces: SpinLock<BTreeMap<u32, Arc<AddressSpace>>>,
    /// All, for the buffers it closes.
    all_spaces: SpinLock<Vec<Weak<AddressSpace>>>,
}

impl File {
    fn new() -> Self {
        let mut contexts = BTreeMap::new();
        contexts.insert(0, Entry::default());
        Self {
            contexts: SpinLock::new(contexts),
            spaces: SpinLock::new(BTreeMap::new()),
            all_spaces: SpinLock::new(Vec::new()),
        }
    }

    fn new_space(&self, gt: &Gt) -> Result<Arc<AddressSpace>, Errno> {
        let new = gt.space()?;
        let mut all = self.all_spaces.lock();
        all.retain(|w| w.strong_count() != 0);
        all.push(Arc::downgrade(&new));
        Ok(new)
    }
}

pub(crate) struct Render {
    gt: Arc<Gt>,
    device: u16,
    revision: u8,
    global_bytes: u64,
    files: SpinLock<BTreeMap<u64, Arc<File>>>,
}

impl Render {
    pub(crate) fn new(gt: Arc<Gt>, device: u16, revision: u8, global_bytes: u64) -> Self {
        Self {
            gt,
            device,
            revision,
            global_bytes,
            files: SpinLock::new(BTreeMap::new()),
        }
    }

    fn file(&self, id: u64) -> Arc<File> {
        if let Some(f) = self.files.lock().get(&id) {
            return Arc::clone(f);
        }
        let new = Arc::new(File::new());
        let mut all = self.files.lock();
        let kept = Arc::clone(all.entry(id).or_insert_with(|| Arc::clone(&new)));
        drop(all);
        kept
    }

    pub(crate) fn file_closed(&self, id: u64) {
        let gone = self.files.lock().remove(&id);
        // Its contexts go once their jobs are done.
        drop(gone);
    }

    /// The file let go of a buffer: it leaves the file's address spaces.
    pub(crate) fn handle_closed(&self, id: u64, gem: &Arc<Gem>) {
        let file = self.files.lock().get(&id).cloned();
        let Some(file) = file else { return };
        let spaces = file.all_spaces.lock().clone();
        for space in spaces.iter().filter_map(Weak::upgrade) {
            space.throw_away(gem);
            self.gt.clean_up(&space);
        }
    }

    pub(crate) fn ioctl(&self, cx: &IoctlCx<'_>, nr: u8, arg: &mut [u8]) -> Result<usize, Errno> {
        let file = &*self.file(cx.file_id());
        match nr {
            uapi::EXECBUFFER2 => self.execute(cx, file, arg),
            uapi::GETPARAM => self.getparam(cx, arg),
            uapi::QUERY => self.query(cx, arg),
            uapi::GET_APERTURE => self.aperture(arg),
            uapi::REG_READ => self.reg_read(arg),
            uapi::CREATE => buffers::create(cx, arg),
            uapi::CREATE_EXT => buffers::create_ext(cx, arg),
            uapi::MMAP_OFFSET => buffers::mmap_offset(cx, arg),
            uapi::SET_DOMAIN => buffers::set_domain(cx, arg),
            uapi::SW_FINISH => buffers::exists(cx, arg),
            uapi::MADVISE => buffers::madvise(cx, arg),
            uapi::PIPE_OF_CRTC => {
                let pipe = cx.crtc_place(u32_at(arg, 0)).ok_or(Errno::ENOENT)?;
                put_u32(arg, 4, pipe);
                Ok(0)
            }
            uapi::BUSY => buffers::busy(cx, arg),
            uapi::WAIT => buffers::wait_for(cx, arg),
            uapi::SET_TILING => buffers::set_tiling(cx, arg),
            uapi::GET_TILING => buffers::get_tiling(cx, arg),
            uapi::SET_CACHING => buffers::set_caching(cx, arg),
            uapi::GET_CACHING => buffers::get_caching(cx, arg),
            uapi::PREAD => buffers::copy(cx, arg, false),
            uapi::PWRITE => buffers::copy(cx, arg, true),
            uapi::CONTEXT_CREATE => self.context_create(cx, file, arg),
            uapi::CONTEXT_DESTROY => Self::context_destroy(file, arg),
            uapi::CONTEXT_GETPARAM => self.context_getparam(file, arg),
            uapi::CONTEXT_SETPARAM => Self::context_setparam(cx, file, arg),
            uapi::GET_RESET_STATS => self.reset_stats(cx, file, arg),
            uapi::VM_CREATE => self.vm_create(cx, file, arg),
            uapi::VM_DESTROY => Self::vm_destroy(file, arg),
            // For programs that let the driver hold them back; the rings do.
            uapi::THROTTLE if self.gt.is_lost() => Err(Errno::EIO),
            uapi::THROTTLE => Ok(0),
            uapi::MMAP => buffers::mmap(cx, arg),
            // A program's own memory as a buffer.
            uapi::USERPTR => Err(Errno::ENODEV),
            uapi::PERF_OPEN => Err(Errno::EOPNOTSUPP),
            _ => Err(Errno::ENOTTY),
        }
    }

    /// The render engine's clock is the one register programs may read.
    fn reg_read(&self, arg: &mut [u8]) -> Result<usize, Errno> {
        const CLOCK: u64 = 0x2358;
        /// Read it by halves: so it is always read here.
        const BY_HALVES: u64 = 1;
        if u64_at(arg, 0) & !BY_HALVES != CLOCK {
            return Err(Errno::EINVAL);
        }
        put_u64(arg, 8, self.gt.timestamp().ok_or(Errno::EIO)?);
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lowest_free_number() {
        let mut all = BTreeMap::new();
        assert_eq!(free(&all), Some(1));
        for id in [0, 1, 2, 4] {
            all.insert(id, ());
        }
        assert_eq!(free(&all), Some(3));
        all.insert(3, ());
        assert_eq!(free(&all), Some(5));
    }

    #[test]
    fn engines_by_their_numbers() {
        assert_eq!(engine_of(0, 0), Some(Engine::Render));
        assert_eq!(engine_of(1, 0), Some(Engine::Copy));
        assert_eq!(engine_of(2, 0), Some(Engine::Video));
        assert_eq!(engine_of(2, 1), None);
        assert_eq!(engine_of(4, 0), None);
        assert_eq!(class_of_owner(3 << OWNER_CLASS | 77), Some(3));
        assert_eq!(class_of_owner(drm::resv::EXTERNAL), None);
    }
}
