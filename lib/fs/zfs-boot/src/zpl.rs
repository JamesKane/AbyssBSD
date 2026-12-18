// SPDX-License-Identifier: BSD-2-Clause
//! The ZFS POSIX layer: a file system's objects, directories and files.

use crate::dmu::Dnode;
use crate::pool::Pool;
use crate::zap;
use crate::{Error, le16, le32, le64};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

const BONUS_ZNODE: u8 = 17;
const BONUS_SA: u8 = 44;
const SA_MAGIC: u32 = 0x2F505A;
/// Files read whole stay below this.
const MAX_FILE: u64 = 1 << 30;
const MAX_LINKS: u32 = 8;

/// A file's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A regular file.
    File,
    /// A directory.
    Dir,
    /// A symbolic link.
    Symlink,
    /// Anything else.
    Other,
}

/// A found object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    /// The object number.
    pub obj: u64,
    /// Its kind.
    pub kind: Kind,
    /// Its size in bytes (a directory's is its entry count).
    pub size: u64,
}

/// One system attribute of a layout: its number, and its length (0 for variable).
#[derive(Debug, Clone, Copy)]
struct SaAttr {
    num: u16,
    len: u16,
}

struct Sa {
    /// `(layout number, attribute numbers)`.
    layouts: Vec<(u32, Vec<u16>)>,
    /// `(name, number, length)` of the registered attributes.
    registry: Vec<(String, SaAttr)>,
}

/// A file system: one object set of the ZPL kind.
pub struct Fs<'p, 'd> {
    pool: &'p Pool<'d>,
    meta: Dnode,
    root: u64,
    sa: Option<Sa>,
}

fn kind_of_mode(mode: u64) -> Kind {
    match mode & 0o170000 {
        0o100000 => Kind::File,
        0o040000 => Kind::Dir,
        0o120000 => Kind::Symlink,
        _ => Kind::Other,
    }
}

impl core::fmt::Debug for Fs<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Fs")
            .field("pool", &self.pool)
            .field("root", &self.root)
            .finish()
    }
}

impl<'p, 'd> Fs<'p, 'd> {
    pub(crate) fn open(pool: &'p Pool<'d>, meta: Dnode) -> Result<Self, Error> {
        let master = pool.object(&meta, 1)?;
        let root = zap::lookup(pool, &master, "ROOT")?
            .and_then(|v| v.ints.first().copied())
            .ok_or(Error::Corrupt("no ROOT in the master node"))?;
        let sa = match zap::lookup(pool, &master, "SA_ATTRS")? {
            Some(v) => {
                let obj = *v.ints.first().ok_or(Error::Corrupt("SA_ATTRS"))?;
                Some(load_sa(pool, &meta, obj)?)
            }
            None => None,
        };
        Ok(Fs {
            pool,
            meta,
            root: root & 0x0000_ffff_ffff_ffff,
            sa,
        })
    }

    fn dnode(&self, obj: u64) -> Result<Dnode, Error> {
        self.pool.object(&self.meta, obj)
    }

    /// `(mode, size, symlink target if the attributes hold it)`.
    fn attributes(&self, dn: &Dnode) -> Result<(u64, u64, Option<Vec<u8>>), Error> {
        match dn.bonustype {
            BONUS_ZNODE => {
                let mode = le64(&dn.bonus, 72);
                let size = le64(&dn.bonus, 80);
                let target = dn
                    .bonus
                    .get(264..)
                    .filter(|t| !t.is_empty() && size as usize <= t.len());
                Ok((mode, size, target.map(|t| t[..size as usize].to_vec())))
            }
            BONUS_SA => {
                let sa = self
                    .sa
                    .as_ref()
                    .ok_or(Error::Corrupt("system attributes without a table"))?;
                let b = &dn.bonus;
                if le32(b, 0) != SA_MAGIC {
                    return Err(Error::Corrupt("system attribute magic"));
                }
                let info = le16(b, 4) as u32;
                let layout = info & 0x3ff;
                let hdr = (((info >> 10) & 7) << 3) as usize;
                let attrs = &sa
                    .layouts
                    .iter()
                    .find(|(n, _)| *n == layout)
                    .ok_or(Error::Corrupt("system attribute layout"))?
                    .1;
                let (mut pos, mut var) = (hdr, 0usize);
                let (mut mode, mut size, mut target) = (None, None, None);
                for &num in attrs {
                    let reg = sa
                        .registry
                        .iter()
                        .find(|(_, a)| a.num == num)
                        .ok_or(Error::Corrupt("unregistered system attribute"))?;
                    let len = if reg.1.len == 0 {
                        let l = le16(b, 6 + 2 * var) as usize;
                        var += 1;
                        l
                    } else {
                        reg.1.len as usize
                    };
                    match reg.0.as_str() {
                        "ZPL_MODE" => mode = Some(le64(b, pos)),
                        "ZPL_SIZE" => size = Some(le64(b, pos)),
                        "ZPL_SYMLINK" => target = b.get(pos..pos + len).map(|t| t.to_vec()),
                        _ => {}
                    }
                    pos += len;
                }
                Ok((
                    mode.ok_or(Error::Corrupt("no mode attribute"))?,
                    size.ok_or(Error::Corrupt("no size attribute"))?,
                    target,
                ))
            }
            _ => Err(Error::Unsupported("object bonus type")),
        }
    }

    fn node(&self, obj: u64) -> Result<(Node, Dnode, Option<Vec<u8>>), Error> {
        let dn = self.dnode(obj)?;
        if !dn.in_use() {
            return Err(Error::NotFound);
        }
        let (mode, size, target) = self.attributes(&dn)?;
        Ok((
            Node {
                obj,
                kind: kind_of_mode(mode),
                size,
            },
            dn,
            target,
        ))
    }

    /// The root directory.
    pub fn root(&self) -> Result<Node, Error> {
        Ok(self.node(self.root)?.0)
    }

    /// `name` in the directory `dir`.
    pub fn lookup_in(&self, dir: &Node, name: &str) -> Result<Node, Error> {
        if dir.kind != Kind::Dir {
            return Err(Error::NotDir);
        }
        let dn = self.dnode(dir.obj)?;
        let v = zap::lookup(self.pool, &dn, name)?.ok_or(Error::NotFound)?;
        let ent = *v.ints.first().ok_or(Error::Corrupt("directory entry"))?;
        Ok(self.node(ent & 0x0000_ffff_ffff_ffff)?.0)
    }

    /// The entries of a directory.
    pub fn readdir(&self, dir: &Node) -> Result<Vec<(String, Node)>, Error> {
        if dir.kind != Kind::Dir {
            return Err(Error::NotDir);
        }
        let dn = self.dnode(dir.obj)?;
        let mut out = Vec::new();
        for (name, v) in zap::list(self.pool, &dn)? {
            let ent = v.ints.first().copied().unwrap_or(0);
            out.push((name, self.node(ent & 0x0000_ffff_ffff_ffff)?.0));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    /// The target of the symbolic link `n`.
    pub fn readlink(&self, n: &Node) -> Result<Vec<u8>, Error> {
        let (_, dn, target) = self.node(n.obj)?;
        if let Some(t) = target {
            return Ok(t);
        }
        if n.size > 4096 {
            return Err(Error::Corrupt("symbolic link length"));
        }
        let mut buf = vec![0u8; n.size as usize];
        dn.read(self.pool, 0, &mut buf)?;
        Ok(buf)
    }

    /// Resolves `path` from the root, following symbolic links (also a final one).
    pub fn lookup(&self, path: &str) -> Result<Node, Error> {
        let mut links = 0;
        let mut stack: Vec<Node> = vec![self.root()?];
        let mut todo: Vec<String> = path.split('/').rev().map(String::from).collect();
        while let Some(comp) = todo.pop() {
            match comp.as_str() {
                "" | "." => continue,
                ".." => {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                    continue;
                }
                _ => {}
            }
            let cur = *stack.last().ok_or(Error::NotFound)?;
            let n = self.lookup_in(&cur, &comp)?;
            if n.kind == Kind::Symlink {
                links += 1;
                if links > MAX_LINKS {
                    return Err(Error::Loop);
                }
                let t = self.readlink(&n)?;
                let t = core::str::from_utf8(&t).map_err(|_| Error::Corrupt("link target"))?;
                if t.starts_with('/') {
                    stack.truncate(1);
                }
                for part in t.split('/').rev() {
                    todo.push(String::from(part));
                }
                continue;
            }
            stack.push(n);
        }
        stack.last().copied().ok_or(Error::NotFound)
    }

    /// Reads from the file `n` at `offset`; returns the number of bytes (fewer at the end).
    pub fn read(&self, n: &Node, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        if n.kind == Kind::Dir {
            return Err(Error::IsDir);
        }
        if offset >= n.size {
            return Ok(0);
        }
        let len = ((n.size - offset) as usize).min(buf.len());
        let dn = self.dnode(n.obj)?;
        dn.read(self.pool, offset, &mut buf[..len])?;
        Ok(len)
    }

    /// The whole file at `path`.
    pub fn read_file(&self, path: &str) -> Result<Vec<u8>, Error> {
        let n = self.lookup(path)?;
        if n.kind == Kind::Dir {
            return Err(Error::IsDir);
        }
        if n.size > MAX_FILE {
            return Err(Error::TooBig);
        }
        let mut v: Vec<u8> = Vec::new();
        v.try_reserve_exact(n.size as usize)
            .map_err(|_| Error::TooBig)?;
        v.resize(n.size as usize, 0);
        let got = self.read(&n, 0, &mut v)?;
        v.truncate(got);
        Ok(v)
    }
}

/// The system attribute registry and layouts of the master node's `SA_ATTRS`.
fn load_sa(pool: &Pool<'_>, meta: &Dnode, obj: u64) -> Result<Sa, Error> {
    let master = pool.object(meta, obj)?;
    let reg_obj = zap::lookup(pool, &master, "REGISTRY")?
        .and_then(|v| v.ints.first().copied())
        .ok_or(Error::Corrupt("SA registry"))?;
    let lay_obj = zap::lookup(pool, &master, "LAYOUTS")?
        .and_then(|v| v.ints.first().copied())
        .ok_or(Error::Corrupt("SA layouts"))?;
    let mut registry = Vec::new();
    for (name, v) in zap::list(pool, &pool.object(meta, reg_obj)?)? {
        let x = v.ints.first().copied().unwrap_or(0);
        registry.push((
            name,
            SaAttr {
                num: (x & 0xffff) as u16,
                len: (x >> 24 & 0xffff) as u16,
            },
        ));
    }
    let mut layouts = Vec::new();
    for (name, v) in zap::list(pool, &pool.object(meta, lay_obj)?)? {
        let n: u32 = name.parse().map_err(|_| Error::Corrupt("SA layout name"))?;
        layouts.push((n, v.ints.iter().map(|&i| i as u16).collect()));
    }
    Ok(Sa { layouts, registry })
}
