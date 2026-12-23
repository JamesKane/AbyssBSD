// SPDX-License-Identifier: BSD-2-Clause
//! What `pfctl` asks: the netlink family `pfctl`, and the requests it
//! still makes of `/dev/pf`.
//!
//! Behavior reference: sys/netpfil/pf/pf_nl.c, pf_ioctl.c (`pfioctl`,
//! `pf_ioctl_*`), pf_syncookies.c.

use alloc::vec::Vec;

use abi::errno::Errno;
use net::genl::{Command, Family, Request, cap};
use net::netlink::Msg;
use nv::{NvList, Value};

use crate::{Pf, Stacks, Syncookies, Timeout};

/// `FWRITE`: a file opened for writing.
pub const WRITE: u32 = 0x2;

/// `IFNAMSIZ`.
const NAME: usize = 16;

/// The commands (`PFNL_CMD_*`).
mod cmd {
    pub(super) const START: u8 = 3;
    pub(super) const STOP: u8 = 4;
    pub(super) const SET_STATUSIF: u8 = 10;
    pub(super) const GET_STATUS: u8 = 11;
    pub(super) const CLEAR_STATUS: u8 = 12;
    pub(super) const SET_DEBUG: u8 = 14;
    pub(super) const SET_TIMEOUT: u8 = 15;
    pub(super) const GET_TIMEOUT: u8 = 16;
    pub(super) const SET_LIMIT: u8 = 17;
    pub(super) const GET_LIMIT: u8 = 18;
}

/// A status reply's attributes (`PF_GS_*`), and a counter's in it
/// (`PF_C_*`).
mod gs {
    pub(super) const IFNAME: u16 = 1;
    pub(super) const RUNNING: u16 = 2;
    pub(super) const SINCE: u16 = 3;
    pub(super) const DEBUG: u16 = 4;
    pub(super) const HOSTID: u16 = 5;
    pub(super) const STATES: u16 = 6;
    pub(super) const SRC_NODES: u16 = 7;
    pub(super) const REASSEMBLE: u16 = 8;
    pub(super) const SYNCOOKIES_ACTIVE: u16 = 9;
    pub(super) const COUNTERS: u16 = 10;
    pub(super) const LCOUNTERS: u16 = 11;
    pub(super) const FCOUNTERS: u16 = 12;
    pub(super) const SCOUNTERS: u16 = 13;
    pub(super) const CHKSUM: u16 = 14;
    pub(super) const PCOUNTERS: u16 = 15;
    pub(super) const BCOUNTERS: u16 = 16;

    pub(super) const COUNTER: u16 = 1;
    pub(super) const NAME: u16 = 2;
    pub(super) const ID: u16 = 3;
}

/// The one or two numbers of the small requests: `PF_SS_IFNAME`,
/// `PF_SD_LEVEL`, `PF_TO_TIMEOUT` and `PF_LI_INDEX` are 1, `PF_TO_SECONDS`
/// and `PF_LI_LIMIT` 2.
const FIRST: u16 = 1;
const SECOND: u16 = 2;

const COMMANDS: &[Command] = &{
    const DO: u32 = cap::DO | cap::HASPOL;
    const DUMP: u32 = cap::DUMP | cap::HASPOL;
    const fn c(number: u8, caps: u32) -> Command {
        Command { number, caps }
    }
    [
        c(cmd::START, DO),
        c(cmd::STOP, DO),
        c(cmd::SET_STATUSIF, DO),
        c(cmd::GET_STATUS, DUMP),
        c(cmd::CLEAR_STATUS, DO),
        c(cmd::SET_DEBUG, DO),
        c(cmd::SET_TIMEOUT, DO),
        c(cmd::GET_TIMEOUT, DUMP),
        c(cmd::SET_LIMIT, DO),
        c(cmd::GET_LIMIT, DUMP),
    ]
};

impl Family for Stacks {
    fn name(&self) -> &'static str {
        "pfctl"
    }

    fn version(&self) -> u32 {
        2
    }

    fn commands(&self) -> &'static [Command] {
        COMMANDS
    }

    fn request(&self, r: &Request<'_>, out: &mut Vec<u8>) -> Result<(), Errno> {
        let pf = self.of(r.vnet);
        match r.command {
            cmd::START => pf.start(r.vnet)?,
            cmd::STOP => pf.stop(r.vnet)?,
            cmd::SET_STATUSIF => {
                let name = r.name(FIRST, NAME)?.to_vec();
                pf.settings.lock().interface = name;
            }
            cmd::GET_STATUS => {
                let mut m = r.reply();
                pf.status(&mut m);
                out.extend(m.finish());
            }
            cmd::CLEAR_STATUS => pf.clear_status(),
            cmd::SET_DEBUG => pf.settings.lock().debug = r.number(FIRST)?,
            cmd::SET_TIMEOUT => {
                pf.set_timeout(r.number(FIRST)?, r.number(SECOND)?)?;
            }
            cmd::GET_TIMEOUT => {
                let v = pf.timeout(r.number(FIRST)?)?;
                let mut m = r.reply();
                m.u32(SECOND, v);
                out.extend(m.finish());
            }
            cmd::SET_LIMIT => {
                pf.set_limit(r.number(FIRST)?, r.number(SECOND)?)?;
            }
            cmd::GET_LIMIT => {
                let v = pf.limit(r.number(FIRST)?)?;
                let mut m = r.reply();
                m.u32(SECOND, v);
                out.extend(m.finish());
            }
            _ => return Err(Errno::EOPNOTSUPP),
        }
        Ok(())
    }
}

impl Pf {
    /// `pf_handle_get_status`'s reply.
    fn status(&self, m: &mut Msg) {
        // A copy, so that nothing is allocated under the lock but it.
        let s = self.settings.lock().clone();
        m.string(gs::IFNAME, &s.interface);
        m.u8(gs::RUNNING, u8::from(s.running));
        // The time of day it was then.
        let ago = i64::try_from(net::uptime().saturating_sub(s.since)).unwrap_or(0);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "32 bits on the wire"
        )]
        m.u32(gs::SINCE, (net::realtime() - ago) as u32);
        m.u32(gs::DEBUG, s.debug);
        m.u32(gs::HOSTID, u32::from_be(s.hostid));
        m.u32(gs::STATES, 0);
        m.u32(gs::SRC_NODES, 0);
        m.u32(gs::REASSEMBLE, s.reassemble);
        // In the adaptive mode, once there are half-open states to count.
        let active = s.syncookies == Syncookies::Always;
        m.u32(gs::SYNCOOKIES_ACTIVE, u32::from(active));
        let mut counters = |ty, values: &mut dyn Iterator<Item = (&'static str, u64)>| {
            for (i, (name, value)) in (0u32..).zip(values) {
                let at = m.nest(ty);
                m.u32(gs::ID, i);
                m.string(gs::NAME, name.as_bytes());
                m.attr(gs::COUNTER, &value.to_ne_bytes());
                m.end_nest(at);
            }
        };
        counters(gs::COUNTERS, &mut self.reasons.values());
        counters(gs::LCOUNTERS, &mut self.limit_counters.values());
        counters(gs::FCOUNTERS, &mut self.state_counters.values());
        counters(gs::SCOUNTERS, &mut self.node_counters.values());
        // The interface of `set loginterface`: bytes by family and way,
        // packets by family, way and whether they passed.
        for (ty, n) in [(gs::BCOUNTERS, 4), (gs::PCOUNTERS, 8)] {
            let at = m.nest(ty);
            for _ in 0..n {
                m.attr(0, &0u64.to_ne_bytes());
            }
            m.end_nest(at);
        }
        m.attr(gs::CHKSUM, &[0; 16]);
    }

    fn clear_status(&self) {
        self.reasons.clear();
        self.limit_counters.clear();
        self.state_counters.clear();
        self.node_counters.clear();
        self.settings.lock().since = net::uptime();
    }

    /// `pf_ioctl_set_timeout`: the one before.
    fn set_timeout(&self, which: u32, seconds: u32) -> Result<u32, Errno> {
        if i32::try_from(seconds).is_err() {
            return Err(Errno::EINVAL);
        }
        let mut s = self.settings.lock();
        let t = index(&mut s.timeouts, which)?;
        let seconds = if which as usize == Timeout::Interval as usize {
            seconds.max(1)
        } else {
            seconds
        };
        Ok(core::mem::replace(t, seconds))
    }

    fn timeout(&self, which: u32) -> Result<u32, Errno> {
        index(&mut self.settings.lock().timeouts, which).map(|t| *t)
    }

    /// `pf_ioctl_set_limit`: the one before; 0 for none.
    fn set_limit(&self, which: u32, limit: u32) -> Result<u32, Errno> {
        let mut s = self.settings.lock();
        Ok(core::mem::replace(index(&mut s.limits, which)?, limit))
    }

    fn limit(&self, which: u32) -> Result<u32, Errno> {
        index(&mut self.settings.lock().limits, which).map(|l| *l)
    }

    /// `pf_get_syncookies`.
    pub(crate) fn syncookies(&self) -> NvList {
        let s = self.settings.lock().clone();
        let mut l = NvList::new();
        l.add("enabled", Value::Bool(s.syncookies != Syncookies::Never));
        l.add(
            "adaptive",
            Value::Bool(s.syncookies == Syncookies::Adaptive),
        );
        l.add("highwater", Value::Number(u64::from(s.cookies_high)));
        l.add("lowwater", Value::Number(u64::from(s.cookies_low)));
        l.add("halfopen_states", Value::Number(0));
        l
    }

    /// `pf_set_syncookies`.
    fn set_syncookies(&self, l: &NvList) -> Result<(), Errno> {
        let flag = |name| l.get_bool(name).ok_or(Errno::EBADMSG);
        let (enabled, adaptive) = (flag("enabled")?, flag("adaptive")?);
        let mut s = self.settings.lock();
        let water = |name, old| match l.get_number(name) {
            None => Ok(old),
            Some(v) => u32::try_from(v).map_err(|_| Errno::EINVAL),
        };
        let high = water("highwater", s.cookies_high)?;
        let low = water("lowwater", s.cookies_low)?;
        if low >= high {
            return Err(Errno::EINVAL);
        }
        (s.cookies_high, s.cookies_low) = (high, low);
        s.syncookies = match (enabled, adaptive) {
            (false, _) => Syncookies::Never,
            (true, false) => Syncookies::Always,
            (true, true) => Syncookies::Adaptive,
        };
        Ok(())
    }
}

/// `a[i]`, for a number from outside.
fn index(a: &mut [u32], i: u32) -> Result<&mut u32, Errno> {
    usize::try_from(i)
        .ok()
        .and_then(|i| a.get_mut(i))
        .ok_or(Errno::EINVAL)
}

/// The caller's memory.
pub trait User {
    /// # Errors
    ///
    /// `EFAULT`.
    fn copy_in(&self, from: u64, to: &mut [u8]) -> Result<(), Errno>;
    /// # Errors
    ///
    /// `EFAULT`.
    fn copy_out(&self, from: &[u8], to: u64) -> Result<(), Errno>;
}

/// `_IOWR('D', number, size)`.
const fn iowr(number: u32, size: u32) -> u32 {
    0xc000_0000 | (size << 16) | (0x44 << 8) | number
}

const CLRSTATUS: u32 = 0x2000_0000 | (0x44 << 8) | 22;
const SETDEBUG: u32 = iowr(24, 4);
const SETTIMEOUT: u32 = iowr(29, 8);
const GETTIMEOUT: u32 = iowr(30, 8);
const GETLIMIT: u32 = iowr(39, 8);
const SETLIMIT: u32 = iowr(40, 8);
const SETHOSTID: u32 = iowr(86, 4);
const GETSYNCOOKIES: u32 = iowr(94, 24);
const SETSYNCOOKIES: u32 = iowr(95, 24);
const KEEPCOUNTERS: u32 = iowr(96, 24);
const SETREASS: u32 = iowr(102, 4);

/// `pf_ioctl_maxcount`: the most bytes a list may have.
const MAX_LIST: usize = 65535;

impl Stacks {
    /// `pfioctl`: request `req` of `/dev/pf`, opened with `flags`, from a
    /// process in `vnet`; `secure` above securelevel 2.
    ///
    /// # Errors
    ///
    /// `EPERM` for a change when `secure`, `EACCES` for one on a file not
    /// open for writing, `ENODEV` for a request there is not, and each
    /// request's own.
    pub fn ioctl(
        &self,
        vnet: &alloc::sync::Arc<net::Vnet>,
        req: u32,
        arg: &mut [u8],
        (flags, secure): (u32, bool),
        user: &dyn User,
    ) -> Result<(), Errno> {
        let reads = matches!(req, GETTIMEOUT | GETLIMIT | GETSYNCOOKIES);
        if secure && !reads && !matches!(req, SETDEBUG | CLRSTATUS) {
            return Err(Errno::EPERM);
        }
        if flags & WRITE == 0 && !reads {
            // `pfctl` asks at its start, reading, whether there is ALTQ:
            // there is not, as in FreeBSD's GENERIC.
            return Err(if altq_question(req) {
                Errno::ENODEV
            } else {
                Errno::EACCES
            });
        }
        let word = |arg: &[u8], i: usize| {
            arg.get(4 * i..4 * i + 4)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_ne_bytes)
                .ok_or(Errno::EINVAL)
        };
        let pf = self.of(vnet);
        // The answer to the requests of an index and a value.
        let mut answer = None;
        match req {
            CLRSTATUS => pf.clear_status(),
            SETDEBUG => pf.settings.lock().debug = word(arg, 0)?,
            SETTIMEOUT => answer = Some(pf.set_timeout(word(arg, 0)?, word(arg, 1)?)?),
            GETTIMEOUT => answer = Some(pf.timeout(word(arg, 0)?)?),
            GETLIMIT => answer = Some(pf.limit(word(arg, 0)?)?),
            SETLIMIT => answer = Some(pf.set_limit(word(arg, 0)?, word(arg, 1)?)?),
            SETHOSTID => {
                let id = match word(arg, 0)? {
                    0 => (self.random)(),
                    id => id,
                };
                pf.settings.lock().hostid = id;
            }
            SETREASS => {
                // `PF_REASS_ENABLED | PF_REASS_NODF`; the second only with
                // the first.
                let v = word(arg, 0)? & 0x3;
                pf.settings.lock().reassemble = if v & 1 == 0 { 0 } else { v };
            }
            GETSYNCOOKIES => list_out(arg, &pf.syncookies(), user)?,
            SETSYNCOOKIES => pf.set_syncookies(&list_in(arg, user)?)?,
            KEEPCOUNTERS => {
                let keep = list_in(arg, user)?
                    .get_bool("keep_counters")
                    .ok_or(Errno::EBADMSG)?;
                pf.settings.lock().keep_counters = keep;
            }
            _ => return Err(Errno::ENODEV),
        }
        if let (Some(v), Some(to)) = (answer, arg.get_mut(4..8)) {
            to.copy_from_slice(&v.to_ne_bytes());
        }
        Ok(())
    }
}

/// Whether `req` is one of the `DIOCGETALTQS`, `DIOCGETALTQ` and
/// `DIOCGETQSTATS` forms, which a file open for reading may make.
fn altq_question(req: u32) -> bool {
    req >> 8 & 0xff == 0x44 && matches!(req & 0xff, 47 | 48 | 50)
}

/// `struct pfioc_nv`: where the list is, its length, and the room there.
fn list_place(arg: &[u8]) -> Result<[u64; 3], Errno> {
    let mut w = [0u64; 3];
    let (words, _) = arg.as_chunks::<8>();
    if words.len() != w.len() {
        return Err(Errno::EINVAL);
    }
    for (w, b) in w.iter_mut().zip(words) {
        *w = u64::from_ne_bytes(*b);
    }
    Ok(w)
}

/// The caller's name-value list.
fn list_in(arg: &[u8], user: &dyn User) -> Result<NvList, Errno> {
    let [data, len, _] = list_place(arg)?;
    let len = usize::try_from(len).map_err(|_| Errno::ENOMEM)?;
    if len > MAX_LIST {
        return Err(Errno::ENOMEM);
    }
    let mut b = alloc::vec![0u8; len];
    user.copy_in(data, &mut b)?;
    NvList::unpack(&b).map_err(|_| Errno::EBADMSG)
}

/// Gives the caller list `l`: its length always, the list if there is room
/// (a caller with no room at all only asks how much).
fn list_out(arg: &mut [u8], l: &NvList, user: &dyn User) -> Result<(), Errno> {
    let [data, _, room] = list_place(arg)?;
    let b = l.pack();
    if let Some(len) = arg.get_mut(8..16) {
        len.copy_from_slice(&(b.len() as u64).to_ne_bytes());
    }
    if room == 0 {
        return Ok(());
    }
    if room < b.len() as u64 {
        return Err(Errno::ENOSPC);
    }
    user.copy_out(&b, data)
}
