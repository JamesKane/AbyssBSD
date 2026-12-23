// SPDX-License-Identifier: BSD-2-Clause
//! What `pfctl` asks: the netlink family `pfctl`, and the requests it
//! still makes of `/dev/pf`.
//!
//! Behavior reference: sys/netpfil/pf/pf_nl.c, pf_ioctl.c (`pfioctl`,
//! `pf_ioctl_*`), pf_syncookies.c.

use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use abi::errno::Errno;
use net::genl::{Command, Family, Request, cap};
use net::netlink::Msg;
use nv::{NvList, Value};

use crate::ifaces::{self, RECORD};
use crate::rule::Settings as RuleSettings;
use crate::rulesets::{AnchorLimits, Element, PATH, Part, Which};
use crate::{Limit, Pf, Stacks, Syncookies, Timeout, osfp};

/// `FWRITE`: a file opened for writing.
pub const WRITE: u32 = 0x2;

/// `IFNAMSIZ`.
const NAME: usize = 16;

/// The commands (`PFNL_CMD_*`).
mod cmd {
    pub(super) const START: u8 = 3;
    pub(super) const STOP: u8 = 4;
    pub(super) const ADDRULE: u8 = 5;
    pub(super) const GETRULES: u8 = 6;
    pub(super) const GETRULE: u8 = 7;
    pub(super) const CLRSTATES: u8 = 8;
    pub(super) const SET_STATUSIF: u8 = 10;
    pub(super) const GET_STATUS: u8 = 11;
    pub(super) const CLEAR_STATUS: u8 = 12;
    pub(super) const SET_DEBUG: u8 = 14;
    pub(super) const SET_TIMEOUT: u8 = 15;
    pub(super) const GET_TIMEOUT: u8 = 16;
    pub(super) const SET_LIMIT: u8 = 17;
    pub(super) const GET_LIMIT: u8 = 18;
    pub(super) const BEGIN_ADDRS: u8 = 19;
    pub(super) const ADD_ADDR: u8 = 20;
    pub(super) const GET_ADDRS: u8 = 21;
    pub(super) const GET_ADDR: u8 = 22;
    pub(super) const GET_RULESETS: u8 = 23;
    pub(super) const GET_RULESET: u8 = 24;
    pub(super) const CLEAR_TABLES: u8 = 26;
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
        c(cmd::ADDRULE, DO | cap::DUMP),
        c(cmd::GETRULES, DUMP),
        c(cmd::GETRULE, DUMP),
        c(cmd::CLRSTATES, DO | cap::DUMP),
        c(cmd::SET_STATUSIF, DO),
        c(cmd::GET_STATUS, DUMP),
        c(cmd::CLEAR_STATUS, DO),
        c(cmd::SET_DEBUG, DO),
        c(cmd::SET_TIMEOUT, DO),
        c(cmd::GET_TIMEOUT, DUMP),
        c(cmd::SET_LIMIT, DO),
        c(cmd::GET_LIMIT, DUMP),
        c(cmd::BEGIN_ADDRS, DO | cap::DUMP),
        c(cmd::ADD_ADDR, DO),
        c(cmd::GET_ADDRS, DUMP),
        c(cmd::GET_ADDR, DUMP),
        c(cmd::GET_RULESETS, DUMP),
        c(cmd::GET_RULESET, DUMP),
        c(cmd::CLEAR_TABLES, DO),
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
            cmd::GETRULES => {
                // `PF_GR_ANCHOR` and `PF_GR_ACTION`; `PF_GR_NR` and
                // `PF_GR_TICKET`.
                let (anchor, action) = (r.name(1, PATH)?, r.byte(2)?);
                let (nr, ticket) = pf.rulesets.lock().info(anchor, action)?;
                let mut m = r.reply();
                m.u32(3, nr);
                m.u32(4, ticket);
                out.extend(m.finish());
            }
            cmd::ADDRULE => pf.add_rule(r)?,
            cmd::GETRULE => {
                // `PF_GR_*`: the anchor, the action, the number, the ticket,
                // and whether to clear its counters.
                let anchor = r.name(1, PATH)?;
                let which = Which {
                    anchor,
                    action: r.byte(2)?,
                    ticket: r.number(4)?,
                };
                let nr = r.number(3)?;
                let rule = pf.rulesets.lock().rule(which, nr)?;
                let from = &anchor[anchor.iter().take_while(|c| **c == b'/').count()..];
                let mut m = r.reply();
                rule.tell(&mut m, from);
                out.extend(m.finish());
                if r.byte(5)? != 0 {
                    rule.clear();
                }
            }
            cmd::BEGIN_ADDRS => {
                let ticket = pf.rulesets.lock().begin_pools();
                let mut m = r.reply();
                m.u32(1, ticket);
                out.extend(m.finish());
            }
            cmd::ADD_ADDR => {
                net::log(
                    4,
                    "pf: an address to translate or route to is not supported yet",
                );
                return Err(Errno::EOPNOTSUPP);
            }
            cmd::GET_ADDRS => {
                // `PF_AA_*`: of the rule of a number, an action and an
                // anchor, how many addresses there are to translate to.
                let which = Which {
                    anchor: r.name(8, PATH)?,
                    action: r.byte(5)?,
                    ticket: r.number(2)?,
                };
                let rule = pf.rulesets.lock().rule(which, r.number(4)?);
                rule.map_err(|_| Errno::EBUSY)?;
                let mut m = r.reply();
                m.u32(3, 0);
                out.extend(m.finish());
            }
            cmd::GET_ADDR => return Err(Errno::EBUSY),
            cmd::CLRSTATES => {
                // No states yet: `PF_CS_KILLED`.
                let mut m = r.reply();
                m.u32(13, 0);
                out.extend(m.finish());
            }
            cmd::GET_RULESETS => {
                // `PF_RS_PATH`; `PF_RS_NR`.
                let nr = pf.rulesets.lock().count(r.name(1, PATH)?)?;
                let mut m = r.reply();
                m.u32(2, nr);
                out.extend(m.finish());
            }
            cmd::GET_RULESET => {
                // `PF_RS_PATH` and `PF_RS_NR`; `PF_RS_NAME`.
                let (path, nr) = (r.name(1, PATH)?, r.number(2)?);
                let name = pf.rulesets.lock().name(path, nr)?;
                let mut m = r.reply();
                m.string(3, &name);
                out.extend(m.finish());
            }
            cmd::CLEAR_TABLES => {
                // `PF_T_ANCHOR`; `PF_T_NBR_DELETED`. No tables yet.
                if !pf.rulesets.lock().has(r.name(1, PATH)?) {
                    return Err(Errno::ENOENT);
                }
                let mut m = r.reply();
                m.u32(5, 0);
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
        m.attr(gs::CHKSUM, &s.checksum);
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
        if enabled {
            net::log(4, "pf: set syncookies is not supported yet");
            return Err(Errno::EOPNOTSUPP);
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
const OSFPFLUSH: u32 = 0x2000_0000 | (0x44 << 8) | 78;
const OSFPADD: u32 = iowr(79, 136);
const OSFPGET: u32 = iowr(80, 136);
const XBEGIN: u32 = iowr(81, 16);
const XCOMMIT: u32 = iowr(82, 16);
const XROLLBACK: u32 = iowr(83, 16);
const CLRSRCNODES: u32 = 0x2000_0000 | (0x44 << 8) | 85;
const SETHOSTID: u32 = iowr(86, 4);
const IGETIFACES: u32 = iowr(87, 40);
const SETIFFLAG: u32 = iowr(89, 40);
const CLRIFFLAG: u32 = iowr(90, 40);
const GETSYNCOOKIES: u32 = iowr(94, 24);
const SETSYNCOOKIES: u32 = iowr(95, 24);
const KEEPCOUNTERS: u32 = iowr(96, 24);
const GETETHRULES: u32 = iowr(99, 24);
const GETETHRULESETS: u32 = iowr(100, 24);
const GETETHRULESET: u32 = iowr(101, 24);
const SETREASS: u32 = iowr(102, 4);

/// `pf_ioctl_maxcount`: the most bytes a list may have, or elements an
/// array.
const MAX_LIST: usize = 65535;

/// `struct pfioc_trans_e`: the part, the anchor's path, the ticket.
const ELEMENT: usize = 4 + PATH + 4;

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
        let reads = matches!(
            req,
            GETTIMEOUT
                | GETLIMIT
                | GETSYNCOOKIES
                | OSFPGET
                | IGETIFACES
                | GETETHRULES
                | GETETHRULESETS
                | GETETHRULESET
        );
        if secure && !reads && !matches!(req, SETDEBUG | CLRSTATUS | CLRSRCNODES) {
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
            SETREASS if word(arg, 0)? & 1 != 0 => {
                net::log(4, "pf: set reassemble is not supported yet");
                return Err(Errno::EOPNOTSUPP);
            }
            SETREASS => {
                // `PF_REASS_ENABLED | PF_REASS_NODF`; the second only with
                // the first.
                let v = word(arg, 0)? & 0x3;
                pf.settings.lock().reassemble = if v & 1 == 0 { 0 } else { v };
            }
            OSFPFLUSH => pf.fingerprints.lock().clear(),
            OSFPADD => {
                let b: &[u8; osfp::REQUEST] = (&*arg).try_into().map_err(|_| Errno::EINVAL)?;
                pf.fingerprints.lock().add(b)?;
            }
            OSFPGET => {
                let b: &mut [u8; osfp::REQUEST] = arg.try_into().map_err(|_| Errno::EINVAL)?;
                pf.fingerprints.lock().get(b)?;
                return Ok(());
            }
            XBEGIN | XCOMMIT | XROLLBACK => pf.transaction(req, arg, user)?,
            // No source nodes yet.
            CLRSRCNODES => {}
            IGETIFACES => pf.list_interfaces(vnet, arg, user)?,
            SETIFFLAG | CLRIFFLAG => {
                let (name, flags) = (iface_name(arg)?, word(arg, 9)?);
                let n = ifaces::Names::of(vnet);
                let mut i = pf.interfaces.lock();
                if req == SETIFFLAG {
                    i.set(&n, name, flags);
                } else {
                    i.clear(&n, name, flags);
                }
                // Relaxed: see `Pf::skips`.
                pf.skipping.store(i.any_skipped(), Ordering::Relaxed);
            }
            GETSYNCOOKIES => list_out(arg, &pf.syncookies(), user)?,
            GETETHRULES | GETETHRULESETS | GETETHRULESET => {
                let l = pf.ethernet(req, &list_in(arg, user)?)?;
                list_out(arg, &l, user)?;
            }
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

/// The name at the start of a `struct pfioc_iface`.
fn iface_name(arg: &[u8]) -> Result<&[u8], Errno> {
    let b = arg.get(..ifaces::NAME - 1).ok_or(Errno::EINVAL)?;
    Ok(b.split(|&c| c == 0).next().unwrap_or(&[]))
}

/// The number at `arg[4 * i]`.
fn number(arg: &[u8], i: usize) -> Result<i32, Errno> {
    arg.get(4 * i..4 * i + 4)
        .and_then(|b| b.try_into().ok())
        .map(i32::from_ne_bytes)
        .ok_or(Errno::EINVAL)
}

/// How many elements of `size` bytes a caller's array is said to have, its
/// count and element size being numbers `count` and `each` of `arg`.
fn elements(arg: &[u8], (count, each): (usize, usize), size: usize) -> Result<usize, Errno> {
    if usize::try_from(number(arg, each)?) != Ok(size) {
        return Err(Errno::ENODEV);
    }
    usize::try_from(number(arg, count)?)
        .ok()
        .filter(|n| *n <= MAX_LIST)
        .ok_or(Errno::EINVAL)
}

impl Pf {
    fn anchor_limits(&self) -> AnchorLimits {
        let l = &self.settings.lock().limits;
        AnchorLimits {
            rules: l[Limit::Anchors as usize],
            ethernet: l[Limit::EthAnchors as usize],
        }
    }

    /// `PFNL_CMD_ADDRULE`: `PF_ART_*` are the set's ticket, the pools', the
    /// anchor, the one the rule calls, and the rule.
    fn add_rule(&self, r: &Request<'_>) -> Result<(), Errno> {
        let rule = RuleSettings::read(r.attribute(5).unwrap_or(&[]))?;
        rule.check()?;
        let which = Which {
            anchor: r.name(3, PATH)?,
            action: rule.action,
            ticket: r.number(1)?,
        };
        let limits = self.anchor_limits();
        self.rulesets.lock().add(
            which,
            r.number(2)?,
            r.name(4, PATH)?,
            rule,
            (r.user, r.port),
            limits,
        )
    }

    /// `DIOCXBEGIN`, `DIOCXCOMMIT` and `DIOCXROLLBACK`.
    fn transaction(&self, req: u32, arg: &[u8], user: &dyn User) -> Result<(), Errno> {
        // `struct pfioc_trans`: the count, the element's size, the array.
        let count = elements(arg, (0, 1), ELEMENT)?;
        let array = list_place(arg.get(8..16).ok_or(Errno::EINVAL)?, 1)?[0];
        let place = |i: usize| array.wrapping_add((i * ELEMENT) as u64);
        let mut all = Vec::new();
        for i in 0..count {
            let mut b = [0u8; ELEMENT];
            user.copy_in(place(i), &mut b)?;
            let path = &b[4..4 + PATH - 1];
            all.push(Element {
                part: Part::of_number(number(&b, 0)?)?,
                anchor: path.split(|&c| c == 0).next().unwrap_or(&[]).to_vec(),
                ticket: number(&b, 1 + PATH / 4)?.cast_unsigned(),
            });
        }
        match req {
            XBEGIN => {
                let limits = self.anchor_limits();
                self.rulesets.lock().begin(&mut all, limits)?;
                for (i, e) in all.iter().enumerate() {
                    let at = place(i).wrapping_add(4 + PATH as u64);
                    user.copy_out(&e.ticket.to_ne_bytes(), at)?;
                }
                Ok(())
            }
            XCOMMIT => {
                let keep = self.settings.lock().keep_counters;
                let mut r = self.rulesets.lock();
                let sum = r.commit(&all, keep)?;
                self.program.replace(r.program());
                drop(r);
                if let Some(sum) = sum {
                    self.settings.lock().checksum = sum;
                }
                Ok(())
            }
            _ => self.rulesets.lock().roll_back(&all),
        }
    }

    /// `DIOCGETETHRULES`, `DIOCGETETHRULESETS` and `DIOCGETETHRULESET`: about
    /// the Ethernet rules of an anchor, and the anchors in one.
    fn ethernet(&self, req: u32, l: &NvList) -> Result<NvList, Errno> {
        let text = |name| l.get_string(name).ok_or(Errno::EBADMSG);
        let mut r = self.rulesets.lock();
        let mut out = NvList::new();
        match req {
            GETETHRULES => {
                let ticket = r.ethernet_ticket(text("anchor")?.as_bytes())?;
                out.add("ticket", Value::Number(u64::from(ticket)));
                out.add("nr", Value::Number(0));
            }
            GETETHRULESETS => {
                let nr = r.ethernet_count(text("path")?.as_bytes())?;
                out.add("nr", Value::Number(nr as u64));
            }
            _ => {
                let path = text("path")?;
                let nr = l.get_number("nr").ok_or(Errno::EBADMSG)?;
                let name = r.ethernet_name(path.as_bytes(), nr)?;
                let name = alloc::string::String::from_utf8_lossy(&name).into_owned();
                // Counted on past the one found.
                out.add("nr", Value::Number(nr + 1));
                out.add("name", Value::String(name));
                out.add("path", Value::String(path.trim_start_matches('/').into()));
            }
        }
        Ok(out)
    }

    /// `DIOCIGETIFACES`.
    fn list_interfaces(
        &self,
        vnet: &alloc::sync::Arc<net::Vnet>,
        arg: &mut [u8],
        user: &dyn User,
    ) -> Result<(), Errno> {
        // `struct pfioc_iface`: the name, the array, the element's size, the
        // count.
        let room = elements(arg, (7, 6), RECORD)?;
        let array = list_place(arg.get(16..24).ok_or(Errno::EINVAL)?, 1)?[0];
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "32 bits in the structure"
        )]
        let now = net::realtime() as u32;
        let n = ifaces::Names::of(vnet);
        let (records, found) = self.interfaces.lock().list(&n, iface_name(arg)?, room, now);
        for (i, b) in records.iter().enumerate() {
            user.copy_out(b, array.wrapping_add((i * RECORD) as u64))?;
        }
        if let Some(count) = arg.get_mut(28..32) {
            count.copy_from_slice(&i32::try_from(found).unwrap_or(i32::MAX).to_ne_bytes());
        }
        Ok(())
    }
}

/// Whether `req` is one of the `DIOCGETALTQS`, `DIOCGETALTQ` and
/// `DIOCGETQSTATS` forms, which a file open for reading may make.
fn altq_question(req: u32) -> bool {
    req >> 8 & 0xff == 0x44 && matches!(req & 0xff, 47 | 48 | 50)
}

/// The `n` addresses and sizes that are all of `arg`. `struct pfioc_nv` is
/// three: where a list is, its length, and the room there.
fn list_place(arg: &[u8], n: usize) -> Result<[u64; 3], Errno> {
    let mut w = [0u64; 3];
    let (words, _) = arg.as_chunks::<8>();
    if words.len() != n {
        return Err(Errno::EINVAL);
    }
    for (w, b) in w.iter_mut().zip(words) {
        *w = u64::from_ne_bytes(*b);
    }
    Ok(w)
}

/// The caller's name-value list.
fn list_in(arg: &[u8], user: &dyn User) -> Result<NvList, Errno> {
    let [data, len, _] = list_place(arg, 3)?;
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
    let [data, _, room] = list_place(arg, 3)?;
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
