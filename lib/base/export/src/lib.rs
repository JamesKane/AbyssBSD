// SPDX-License-Identifier: BSD-2-Clause
//! What the kernel exports to modules (docs/drivers/modules.md §5.3, docs/drivers/modules.md §4).
//!
//! A module calls kernel functions by symbol. The kernel's whole-program optimizer would delete
//! or inline most of them, so each kernel crate names those a module may import with [`keep!`],
//! and a [`witness!`] stands for each generic instantiation the compiler folds into an identical
//! one. `cargo xtask` then writes the export table ([`encode`]) into the kernel image, where the
//! loader reads it ([`Table`]).

#![no_std]

#[cfg(test)]
mod tests;

/// The addresses a `#[used]` static keeps. They are never dereferenced: what matters is that the
/// compiler sees each address taken, so that it keeps the function and how it is called.
#[derive(Debug)]
pub struct Keep<const N: usize>(pub [*const (); N]);

// SAFETY: the pointers are never written, and dereferencing one needs `unsafe` of its own.
unsafe impl<const N: usize> Sync for Keep<N> {}

/// Keeps the named functions in the image as functions, at their own names. For use in a function
/// the kernel calls: a table nothing reaches is discarded by the linker.
///
/// A static is named as `&raw const NAME`. A `Drop` implementation cannot be named: one a module
/// calls is `#[inline]` and calls a method of its own, which is named here.
///
/// The tables are in a section of their own, and only what they hold is exported as local to the
/// kernel (`cargo xtask`): an address the kernel merely uses may belong to a variable the
/// optimizer has reshaped.
#[macro_export]
macro_rules! keep {
    ($($item:expr),+ $(,)?) => {{
        #[used]
        #[unsafe(link_section = "abyss_keep")]
        static KEEP: $crate::Keep<{ [$(stringify!($item)),+].len() }> =
            $crate::Keep([$($item as *const ()),+]);
        ::core::hint::black_box(&KEEP);
    }};
}

/// The prefix of a witness's symbol; what follows is the import it stands for, demangled.
pub const WITNESS: &str = "abyss_witness ";
/// Likewise of a stand-in's.
pub const STANDIN: &str = "abyss_standin ";

/// A stand-in for the import `$wanted`: a kernel function with the same signature and the same
/// effect as one that cannot be named in a table (a private method of the standard library). A
/// module that imports `$wanted` is given this instead. It must be listed in a [`keep!`]. That
/// the signature and the effect are those of `$wanted` is the writer's to ensure: nothing checks
/// it.
#[macro_export]
macro_rules! standin {
    ($wanted:literal, $(#[$meta:meta])* unsafe fn $name:ident($($arg:ident: $t:ty),*) $(-> $ret:tt)? $body:block) => {
        $(#[$meta])*
        #[unsafe(export_name = concat!("abyss_standin ", $wanted))]
        unsafe fn $name($($arg: $t),*) $(-> $ret)? $body
    };
}

/// A witness for the import `$wanted`, a generic instantiation that function merging may fold
/// into an identical function, losing its name. The witness calls it, and `cargo xtask` exports
/// whatever that call reaches under the wanted name. `$n` differs between witnesses, so that two
/// of them are never themselves folded together.
///
/// `$body` uses `$p`, a `*mut $t`, so that it reaches the instantiation. It is compiled inside an
/// `unsafe` block and is never run, which is all that makes it sound: a witness's address may
/// only be kept.
#[macro_export]
macro_rules! witness {
    ($name:ident, $wanted:literal, $n:literal, $t:ty, $p:ident => $body:expr) => {
        /// # Safety
        /// Never called: it is read, not run.
        #[unsafe(export_name = concat!("abyss_witness ", $wanted))]
        pub unsafe fn $name($p: *mut $t) {
            ::core::hint::black_box($n as u32);
            // SAFETY: never run.
            unsafe { $body };
        }
    };
}

/// The export table's first eight bytes, once written.
pub const MAGIC: [u8; 8] = *b"ABYSSEXP";
/// Magic, count, and padding.
const HEAD: usize = 16;
/// Name offset and length, and the address.
const ENTRY: usize = 16;

/// Why a table could not be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// The space holds `have` bytes, and the table needs `need`.
    TooSmall {
        /// Bytes the table takes.
        need: usize,
        /// Bytes there are.
        have: usize,
    },
    /// The names are not in increasing order.
    Unsorted,
}

/// Writes a table of `entries` (name and link-time address, sorted by name) into `out`.
pub fn encode(entries: &[(&[u8], u64)], out: &mut [u8]) -> Result<(), EncodeError> {
    if !entries.windows(2).all(|w| w[0].0 < w[1].0) {
        return Err(EncodeError::Unsorted);
    }
    let names: usize = entries.iter().map(|(n, _)| n.len()).sum();
    let need = HEAD + ENTRY * entries.len() + names;
    let have = out.len();
    if need > have || u32::try_from(need).is_err() {
        return Err(EncodeError::TooSmall { need, have });
    }
    let word = |v: usize| (v as u64).to_le_bytes();
    out.fill(0);
    out[..8].copy_from_slice(&MAGIC);
    out[8..12].copy_from_slice(&word(entries.len())[..4]);
    let mut at = HEAD + ENTRY * entries.len();
    for (i, (name, addr)) in entries.iter().enumerate() {
        let e = &mut out[HEAD + ENTRY * i..][..ENTRY];
        e[..4].copy_from_slice(&word(at)[..4]);
        e[4..8].copy_from_slice(&word(name.len())[..4]);
        e[8..].copy_from_slice(&addr.to_le_bytes());
        out[at..at + name.len()].copy_from_slice(name);
        at += name.len();
    }
    Ok(())
}

/// An export table as written by [`encode`].
#[derive(Clone, Copy, Debug)]
pub struct Table<'a>(&'a [u8]);

impl<'a> Table<'a> {
    /// The table in `bytes`, if one has been written there.
    pub fn new(bytes: &'a [u8]) -> Option<Self> {
        (bytes.get(..8)? == MAGIC).then_some(Self(bytes))
    }

    /// How many names it holds.
    pub fn len(&self) -> usize {
        let n = self.u32_at(8).unwrap_or(0);
        n.min(self.0.len().saturating_sub(HEAD) / ENTRY)
    }

    /// Whether it holds no name.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn u32_at(&self, at: usize) -> Option<usize> {
        let b: [u8; 4] = self.0.get(at..at + 4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(b)).ok()
    }

    /// The `i`th name and its link-time address.
    pub fn entry(&self, i: usize) -> Option<(&'a [u8], u64)> {
        if i >= self.len() {
            return None;
        }
        let e = HEAD + ENTRY * i;
        let (at, len) = (self.u32_at(e)?, self.u32_at(e + 4)?);
        let addr: [u8; 8] = self.0.get(e + 8..e + 16)?.try_into().ok()?;
        Some((
            self.0.get(at..at.checked_add(len)?)?,
            u64::from_le_bytes(addr),
        ))
    }

    /// The link-time address exported under `name`.
    pub fn lookup(&self, name: &[u8]) -> Option<u64> {
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let mid = low + (high - low) / 2;
            let (n, addr) = self.entry(mid)?;
            match n.cmp(name) {
                core::cmp::Ordering::Less => low = mid + 1,
                core::cmp::Ordering::Greater => high = mid,
                core::cmp::Ordering::Equal => return Some(addr),
            }
        }
        None
    }
}
