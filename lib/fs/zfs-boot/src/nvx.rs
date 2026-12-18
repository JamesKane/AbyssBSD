// SPDX-License-Identifier: BSD-2-Clause
//! ZFS's name/value lists as the vdev labels hold them (`NV_ENCODE_XDR`): just enough to read
//! integers, strings and nested lists.

use crate::Error;
use alloc::string::String;
use alloc::vec::Vec;

/// A value.
#[derive(Debug, Clone)]
pub(crate) enum Value {
    U64(u64),
    Str(String),
    List(List),
    Lists,
    /// A type this reader does not use.
    Other,
}

/// A list of named values.
#[derive(Debug, Clone, Default)]
pub(crate) struct List(pub Vec<(String, Value)>);

impl List {
    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    pub(crate) fn u64(&self, name: &str) -> Option<u64> {
        match self.get(name)? {
            Value::U64(v) => Some(*v),
            _ => None,
        }
    }

    pub(crate) fn str(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn list(&self, name: &str) -> Option<&List> {
        match self.get(name)? {
            Value::List(l) => Some(l),
            _ => None,
        }
    }
}

struct R<'a> {
    b: &'a [u8],
    pos: usize,
}

impl R<'_> {
    fn u32(&mut self) -> Result<u32, Error> {
        let s = self
            .b
            .get(self.pos..self.pos + 4)
            .ok_or(Error::Corrupt("nvlist"))?;
        self.pos += 4;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn u64(&mut self) -> Result<u64, Error> {
        let hi = self.u32()? as u64;
        let lo = self.u32()? as u64;
        Ok(hi << 32 | lo)
    }

    fn bytes(&mut self, n: usize) -> Result<&[u8], Error> {
        let s = self
            .b
            .get(self.pos..self.pos.checked_add(n).ok_or(Error::Corrupt("nvlist"))?);
        let s = s.ok_or(Error::Corrupt("nvlist"))?;
        self.pos += n;
        Ok(s)
    }

    fn list(&mut self, depth: u32) -> Result<List, Error> {
        if depth > 8 {
            return Err(Error::Corrupt("nvlist depth"));
        }
        let _version = self.u32()?;
        let _flags = self.u32()?;
        let mut out = List::default();
        loop {
            let start = self.pos;
            let esize = self.u32()? as usize;
            let dsize = self.u32()?;
            if esize == 0 && dsize == 0 {
                return Ok(out);
            }
            let end = start.checked_add(esize).ok_or(Error::Corrupt("nvlist"))?;
            if esize < 16 || end > self.b.len() {
                return Err(Error::Corrupt("nvpair size"));
            }
            let nlen = self.u32()? as usize;
            let name = self.bytes((nlen + 3) & !3)?;
            let name = core::str::from_utf8(&name[..nlen.min(name.len())])
                .map_err(|_| Error::Corrupt("nvpair name"))?;
            let name = String::from(name);
            let ty = self.u32()?;
            let nelem = self.u32()? as usize;
            let v = match ty {
                // uint32 and int32, widened.
                5 | 6 => Value::U64(self.u32()? as u64),
                // int64, uint64.
                7 | 8 => Value::U64(self.u64()?),
                9 => {
                    let n = self.u32()? as usize;
                    let s = self.bytes((n + 3) & !3)?;
                    let s = core::str::from_utf8(&s[..n.min(s.len())])
                        .map_err(|_| Error::Corrupt("nvpair string"))?;
                    Value::Str(String::from(s))
                }
                19 => Value::List(self.list(depth + 1)?),
                20 => {
                    for _ in 0..nelem.min(256) {
                        self.list(depth + 1)?;
                    }
                    Value::Lists
                }
                _ => Value::Other,
            };
            self.pos = end;
            out.0.push((name, v));
        }
    }
}

/// Parses a label's packed list (a 4-byte header, then the XDR list).
pub(crate) fn unpack(b: &[u8]) -> Result<List, Error> {
    if b.len() < 4 || b[0] != 1 {
        return Err(Error::Corrupt("nvlist encoding"));
    }
    let mut r = R { b, pos: 4 };
    r.list(0)
}
