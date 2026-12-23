// SPDX-License-Identifier: BSD-2-Clause
//! What `pfctl` asks: the netlink family `pfctl`, and the requests it
//! still makes of `/dev/pf`.
//!
//! Behavior reference: sys/netpfil/pf/pf_nl.c, pf_ioctl.c (`pfioctl`,
//! `pf_ioctl_*`), pf_syncookies.c.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use abi::errno::Errno;
use net::genl::{Command, Family, Request, cap};
use net::netlink::Msg;
use nv::{NvList, Value};

use crate::ifaces::{self, RECORD};
use crate::packet::{Ends, proto};
use crate::pools::{self, Member};
use crate::rule::Settings as RuleSettings;
use crate::rule::{End, INET, INET6, Labels, SET_PRIORITY, Use};
use crate::rulesets::{AnchorLimits, Element, PATH, Part, Which, normal};
use crate::scrub::{NO_DF, RANDOM_ID, SCRUB_TCP, SET_TOS};
use crate::states::{Live, Lives, State, States};
use crate::wire::Value as _;
use crate::{
    Limit, Pf, Stacks, Syncookies, TABLE_COUNTERS, Timeout, eval, frames, now, osfp, tablectl,
};

/// `FWRITE`: a file opened for writing.
pub const WRITE: u32 = 0x2;

/// `IFNAMSIZ`.
const NAME: usize = 16;

/// The commands (`PFNL_CMD_*`).
pub(crate) mod cmd {
    pub(crate) const GETSTATES: u8 = 1;
    pub(crate) const GETCREATORS: u8 = 2;
    pub(crate) const START: u8 = 3;
    pub(crate) const STOP: u8 = 4;
    pub(crate) const ADDRULE: u8 = 5;
    pub(crate) const GETRULES: u8 = 6;
    pub(crate) const GETRULE: u8 = 7;
    pub(crate) const CLRSTATES: u8 = 8;
    pub(crate) const KILLSTATES: u8 = 9;
    pub(crate) const SET_STATUSIF: u8 = 10;
    pub(crate) const GET_STATUS: u8 = 11;
    pub(crate) const CLEAR_STATUS: u8 = 12;
    pub(crate) const NATLOOK: u8 = 13;
    pub(crate) const SET_DEBUG: u8 = 14;
    pub(crate) const SET_TIMEOUT: u8 = 15;
    pub(crate) const GET_TIMEOUT: u8 = 16;
    pub(crate) const SET_LIMIT: u8 = 17;
    pub(crate) const GET_LIMIT: u8 = 18;
    pub(crate) const BEGIN_ADDRS: u8 = 19;
    pub(crate) const ADD_ADDR: u8 = 20;
    pub(crate) const GET_ADDRS: u8 = 21;
    pub(crate) const GET_ADDR: u8 = 22;
    pub(crate) const GET_RULESETS: u8 = 23;
    pub(crate) const GET_RULESET: u8 = 24;
    pub(crate) const GET_SRCNODES: u8 = 25;
    pub(crate) const CLEAR_TABLES: u8 = 26;
    pub(crate) const ADD_TABLE: u8 = 27;
    pub(crate) const DEL_TABLE: u8 = 28;
    pub(crate) const GET_TSTATS: u8 = 29;
    pub(crate) const CLR_TSTATS: u8 = 30;
    pub(crate) const CLR_ADDRS: u8 = 31;
    pub(crate) const TABLE_ADD_ADDR: u8 = 32;
    pub(crate) const TABLE_DEL_ADDR: u8 = 33;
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
    /// One that changes what is in force: refused from securelevel 3 on.
    const fn sets(number: u8, caps: u32) -> Command {
        Command {
            number,
            caps,
            secure: 3,
        }
    }
    /// Any other.
    const fn asks(number: u8, caps: u32) -> Command {
        Command {
            number,
            caps,
            secure: 4,
        }
    }
    [
        asks(cmd::GETSTATES, DO | cap::DUMP),
        asks(cmd::GETCREATORS, DO | cap::DUMP),
        sets(cmd::START, DO),
        sets(cmd::STOP, DO),
        sets(cmd::ADDRULE, DO | cap::DUMP),
        asks(cmd::GETRULES, DUMP),
        asks(cmd::GETRULE, DUMP),
        sets(cmd::CLRSTATES, DO | cap::DUMP),
        sets(cmd::KILLSTATES, DO | cap::DUMP),
        sets(cmd::SET_STATUSIF, DO),
        asks(cmd::GET_STATUS, DUMP),
        sets(cmd::CLEAR_STATUS, DO),
        asks(cmd::NATLOOK, DUMP),
        sets(cmd::SET_DEBUG, DO),
        sets(cmd::SET_TIMEOUT, DO),
        asks(cmd::GET_TIMEOUT, DUMP),
        sets(cmd::SET_LIMIT, DO),
        asks(cmd::GET_LIMIT, DUMP),
        asks(cmd::BEGIN_ADDRS, DO | cap::DUMP),
        asks(cmd::ADD_ADDR, DO),
        asks(cmd::GET_ADDRS, DUMP),
        asks(cmd::GET_ADDR, DUMP),
        asks(cmd::GET_RULESETS, DUMP),
        asks(cmd::GET_RULESET, DUMP),
        asks(cmd::GET_SRCNODES, DUMP),
        sets(cmd::CLEAR_TABLES, DO),
        sets(cmd::ADD_TABLE, DO),
        sets(cmd::DEL_TABLE, DO),
        asks(cmd::GET_TSTATS, DUMP),
        asks(cmd::CLR_TSTATS, DO),
        asks(cmd::CLR_ADDRS, DO),
        asks(cmd::TABLE_ADD_ADDR, DO),
        asks(cmd::TABLE_DEL_ADDR, DO),
    ]
};

impl Pf {
    /// The requests about rules and their addresses. Out of line, as what they
    /// take of the stack is not to be under every request.
    #[inline(never)]
    fn rule_command(&self, r: &Request<'_>, out: &mut Vec<u8>) -> Result<(), Errno> {
        match r.command {
            cmd::GETRULES => {
                // `PF_GR_ANCHOR` and `PF_GR_ACTION`; `PF_GR_NR` and
                // `PF_GR_TICKET`.
                let (anchor, action) = (r.name(1, PATH)?, r.byte(2)?);
                let (nr, ticket) = self.rulesets.lock().info(anchor, action)?;
                let mut m = r.reply();
                m.u32(3, nr);
                m.u32(4, ticket);
                out.extend(m.finish());
            }
            cmd::ADDRULE => self.add_rule(r)?,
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
                let (rule, held) = {
                    let mut t = self.rulesets.lock();
                    let rule = t.rule(which, nr)?;
                    let section = net::view::enter();
                    let held = t.held(&rule, r.vnet.net.view(&section));
                    (rule, held)
                };
                let from = &anchor[anchor.iter().take_while(|c| **c == b'/').count()..];
                let mut m = r.reply();
                rule.tell(&mut m, from, held);
                out.extend(m.finish());
                if r.byte(5)? != 0 {
                    rule.clear();
                }
            }
            cmd::BEGIN_ADDRS => {
                let ticket = self.rulesets.lock().begin_pools();
                let mut m = r.reply();
                m.u32(1, ticket);
                out.extend(m.finish());
            }
            cmd::ADD_ADDR => {
                let mut m = Member::read(r.attribute(9).unwrap_or(&[]))?;
                m.family = r.byte(7)?;
                let (ticket, u) = (r.number(2)?, wanted_use(r)?);
                self.rulesets.lock().add_member(ticket, u, m)?;
            }
            cmd::GET_ADDRS => {
                let (which, nr) = (pool_of(r)?, r.number(4)?);
                let n = self.rulesets.lock().members(which, nr, wanted_use(r)?)?;
                let mut m = r.reply();
                m.u32(3, n);
                out.extend(m.finish());
            }
            cmd::GET_ADDR => {
                let (which, nr, i) = (pool_of(r)?, r.number(4)?, r.number(3)?);
                let (u, action, last) = (wanted_use(r)?, r.number(1)?, r.byte(6)?);
                let section = net::view::enter();
                let view = r.vnet.net.view(&section);
                let found = self.rulesets.lock().member(which, nr, (u, i), view)?;
                let mut m = r.reply();
                m.u32(1, action);
                m.u32(2, which.ticket);
                m.u32(3, i);
                m.u32(4, nr);
                m.u8(5, which.action);
                m.u8(6, last);
                m.u8(7, found.family);
                m.string(8, which.anchor);
                found.write(&mut m, 9);
                out.extend(m.finish());
            }
            _ => return Err(Errno::EOPNOTSUPP),
        }
        Ok(())
    }

    /// `pf_handle_natlook`.
    #[inline(never)]
    fn look_command(&self, r: &Request<'_>, out: &mut Vec<u8>) -> Result<(), Errno> {
        // `PF_NL_*`.
        let address = |ty| r.attribute(ty).map_or(Ok([0; 16]), <[u8; 16]>::read);
        let port = |ty| -> Result<u16, Errno> {
            let b = r.attribute(ty).map_or(Ok(0), u16::read)?;
            Ok(u16::from_be(b))
        };
        let q = Look {
            family: r.byte(1)?,
            direction: r.byte(2)?,
            proto: r.byte(3)?,
            addr: [address(4)?, address(5)?],
            port: [port(6)?, port(7)?],
        };
        let to = self.look(&q)?;
        let mut m = r.reply();
        m.attr(4, &to.addr[0]);
        m.attr(5, &to.addr[1]);
        m.attr(6, &to.port[0].to_be_bytes());
        m.attr(7, &to.port[1].to_be_bytes());
        out.extend(m.finish());
        Ok(())
    }
}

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
                pf.status(r.vnet, &mut m);
                out.extend(m.finish());
            }
            cmd::CLEAR_STATUS => pf.clear_status(r.vnet),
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
            cmd::GETRULES
            | cmd::ADDRULE
            | cmd::GETRULE
            | cmd::BEGIN_ADDRS
            | cmd::ADD_ADDR
            | cmd::GET_ADDRS
            | cmd::GET_ADDR => pf.rule_command(r, out)?,
            cmd::NATLOOK => pf.look_command(r, out)?,
            cmd::GETSTATES => pf.tell_states(r, out)?,
            cmd::GETCREATORS => {
                // Every state is of this host's making: `PF_ST_CREATORID`.
                if pf.states.get().is_some_and(|s| s.len() != 0) {
                    let mut m = r.part();
                    m.u32(2, pf.settings.lock().hostid);
                    out.extend(m.finish());
                }
                out.extend(r.end());
            }
            cmd::CLRSTATES | cmd::KILLSTATES => {
                // `PF_CS_KILLED`.
                let n = pf.kill_states(r)?;
                let mut m = r.reply();
                m.u32(13, u32::try_from(n).unwrap_or(u32::MAX));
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
            cmd::GET_SRCNODES => {
                let wait = pf.settings.lock().timeouts[Timeout::SrcNode as usize];
                let (now, clock) = (net::uptime(), (pf.host.clock)());
                pf.sources.each(|s| {
                    let mut m = r.part();
                    s.tell(&mut m, now, wait, clock);
                    out.extend(m.finish());
                });
                out.extend(r.end());
            }
            cmd::CLEAR_TABLES..=cmd::TABLE_DEL_ADDR => pf.table_command(r, out)?,
            _ => return Err(Errno::EOPNOTSUPP),
        }
        Ok(())
    }
}

impl Pf {
    /// `pf_handle_get_status`'s reply.
    #[inline(never)]
    fn status(&self, vnet: &net::Vnet, m: &mut Msg) {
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
        let states = self.states.get();
        let held = states.map_or(0, States::len);
        m.u32(gs::STATES, u32::try_from(held).unwrap_or(u32::MAX));
        let sources = &self.sources;
        m.u32(
            gs::SRC_NODES,
            u32::try_from(sources.len()).unwrap_or(u32::MAX),
        );
        m.u32(gs::REASSEMBLE, self.reassemble.load(Ordering::Relaxed));
        let always = self.when().mode == Syncookies::Always;
        let active = always || self.cookies.is_active();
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
        let did = states.map_or([0; 3], |s| s.did.values());
        let names = TABLE_COUNTERS.iter().copied();
        counters(gs::FCOUNTERS, &mut names.clone().zip(did));
        counters(gs::SCOUNTERS, &mut names.zip(sources.did.values()));
        // The interface of `set loginterface`: bytes by family and way,
        // packets by family, way and whether they passed.
        let counts = ifaces::counts(vnet, &s.interface);
        let (packets, bytes) = counts.split_at(ifaces::BYTES);
        let bytes: Vec<u64> = bytes.as_chunks().0.iter().map(|[a, b]| a + b).collect();
        for (ty, values) in [(gs::BCOUNTERS, &*bytes), (gs::PCOUNTERS, packets)] {
            let at = m.nest(ty);
            for n in values {
                m.attr(0, &n.to_ne_bytes());
            }
            m.end_nest(at);
        }
        m.attr(gs::CHKSUM, &s.checksum);
    }

    fn clear_status(&self, vnet: &net::Vnet) {
        self.reasons.clear();
        self.limit_counters.clear();
        if let Some(s) = self.states.get() {
            s.did.0.clear();
        }
        self.sources.did.0.clear();
        let name = {
            let mut s = self.settings.lock();
            s.since = net::uptime();
            s.interface.clone()
        };
        self.interfaces.lock().zero(vnet, &name, seconds());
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
        let old = core::mem::replace(index(&mut s.limits, which)?, limit);
        if which as usize == Limit::States as usize
            && let Some(t) = self.states.get()
        {
            t.set_limit(limit);
        }
        if which as usize == Limit::SrcNodes as usize {
            self.sources.set_limit(limit);
        }
        Ok(old)
    }

    fn limit(&self, which: u32) -> Result<u32, Errno> {
        index(&mut self.settings.lock().limits, which).map(|l| *l)
    }

    /// `pf_get_syncookies`.
    pub(crate) fn syncookies(&self) -> NvList {
        let w = self.when();
        let mut l = NvList::new();
        l.add("enabled", Value::Bool(w.mode != Syncookies::Never));
        l.add("adaptive", Value::Bool(w.mode == Syncookies::Adaptive));
        l.add("highwater", Value::Number(u64::from(w.high)));
        l.add("lowwater", Value::Number(u64::from(w.low)));
        l.add("halfopen_states", Value::Number(w.half));
        l
    }

    /// `pf_set_syncookies`.
    fn set_syncookies(&self, l: &NvList) -> Result<(), Errno> {
        let flag = |name| l.get_bool(name).ok_or(Errno::EBADMSG);
        let (enabled, adaptive) = (flag("enabled")?, flag("adaptive")?);
        let mut w = self.cookies_when.lock();
        let water = |name, old| match l.get_number(name) {
            None => Ok(old),
            Some(v) => u32::try_from(v).map_err(|_| Errno::EINVAL),
        };
        let high = water("highwater", w.1[0])?;
        let low = water("lowwater", w.1[1])?;
        if low >= high {
            return Err(Errno::EINVAL);
        }
        let mode = match (enabled, adaptive) {
            (false, _) => Syncookies::Never,
            (true, false) => Syncookies::Always,
            (true, true) => Syncookies::Adaptive,
        };
        *w = (mode, [high, low]);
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
pub(crate) const fn iowr(number: u32, size: u32) -> u32 {
    0xc000_0000 | (size << 16) | (0x44 << 8) | number
}

const CLRSTATUS: u32 = 0x2000_0000 | (0x44 << 8) | 22;
const NATLOOK: u32 = iowr(23, 76);
const SETDEBUG: u32 = iowr(24, 4);
const SETTIMEOUT: u32 = iowr(29, 8);
const GETTIMEOUT: u32 = iowr(30, 8);
const GETLIMIT: u32 = iowr(39, 8);
const SETLIMIT: u32 = iowr(40, 8);
const OSFPFLUSH: u32 = 0x2000_0000 | (0x44 << 8) | 78;
const OSFPADD: u32 = iowr(79, 136);
const OSFPGET: u32 = iowr(80, 136);
const GETRULESETS: u32 = iowr(58, 1092);
const GETRULESET: u32 = iowr(59, 1092);
const GETSRCNODES: u32 = iowr(84, 16);
const XBEGIN: u32 = iowr(81, 16);
const XCOMMIT: u32 = iowr(82, 16);
const XROLLBACK: u32 = iowr(83, 16);
const CLRSRCNODES: u32 = 0x2000_0000 | (0x44 << 8) | 85;
const KILLSRCNODES: u32 = iowr(91, 128);
const SETHOSTID: u32 = iowr(86, 4);
const IGETIFACES: u32 = iowr(87, 40);
const SETIFFLAG: u32 = iowr(89, 40);
const CLRIFFLAG: u32 = iowr(90, 40);
const GETSYNCOOKIES: u32 = iowr(94, 24);
const SETSYNCOOKIES: u32 = iowr(95, 24);
const KEEPCOUNTERS: u32 = iowr(96, 24);
const ADDETHRULE: u32 = iowr(97, 24);
const GETETHRULE: u32 = iowr(98, 24);
const GETETHRULES: u32 = iowr(99, 24);
const GETETHRULESETS: u32 = iowr(100, 24);
const GETETHRULESET: u32 = iowr(101, 24);
const SETREASS: u32 = iowr(102, 4);

/// The most bytes a list may have.
const MAX_LIST: usize = 65535;

/// `net.pf.request_maxcount`: the most elements an array may have
/// (`pf_ioctl_maxcount`).
pub static MAX_COUNT: AtomicUsize = AtomicUsize::new(65535);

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
        vnet: &Arc<net::Vnet>,
        req: u32,
        arg: &mut [u8],
        (flags, secure): (u32, bool),
        user: &dyn User,
    ) -> Result<(), Errno> {
        let reads = matches!(
            req,
            GETTIMEOUT
                | NATLOOK
                | GETLIMIT
                | GETSYNCOOKIES
                | OSFPGET
                | IGETIFACES
                | GETRULESETS
                | GETRULESET
                | GETSRCNODES
                | GETETHRULE
                | GETETHRULES
                | GETETHRULESETS
                | GETETHRULESET
        );
        // `pfctl` asks at its start whether there is ALTQ, whatever it is to
        // do: there is not, as in FreeBSD's GENERIC.
        if altq_question(req) {
            return Err(Errno::ENODEV);
        }
        let reads = reads || tablectl::reads(req);
        let allowed = matches!(req, SETDEBUG | CLRSTATUS | CLRSRCNODES);
        if secure && !reads && !allowed && !tablectl::secure(req, arg) {
            return Err(Errno::EPERM);
        }
        if flags & WRITE == 0 && !reads && !tablectl::unwritten(req, arg) {
            return Err(Errno::EACCES);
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
            CLRSTATUS => pf.clear_status(vnet),
            NATLOOK => {
                // `struct pfioc_natlook`: the four addresses, the four ports,
                // the family, the protocol and the direction.
                let b: &mut [u8; 76] = arg.try_into().map_err(|_| Errno::EINVAL)?;
                let at = |i: usize| core::array::from_fn(|j| b[16 * i + j]);
                let port = |i: usize| u16::from_be_bytes([b[64 + 2 * i], b[65 + 2 * i]]);
                let to = pf.look(&Look {
                    addr: [at(0), at(1)],
                    port: [port(0), port(1)],
                    family: b[72],
                    proto: b[73],
                    direction: b[74],
                })?;
                b[32..48].copy_from_slice(&to.addr[0]);
                b[48..64].copy_from_slice(&to.addr[1]);
                b[68..70].copy_from_slice(&to.port[0].to_be_bytes());
                b[70..72].copy_from_slice(&to.port[1].to_be_bytes());
                return Ok(());
            }
            SETDEBUG => pf.settings.lock().debug = word(arg, 0)?,
            SETTIMEOUT => answer = Some(pf.set_timeout(word(arg, 0)?, word(arg, 1)?)?),
            GETTIMEOUT => answer = Some(pf.timeout(word(arg, 0)?)?),
            GETLIMIT => answer = Some(pf.limit(word(arg, 0)?)?),
            SETLIMIT => answer = Some(pf.set_limit(word(arg, 0)?, word(arg, 1)?)?),
            SETHOSTID => {
                let id = match word(arg, 0)? {
                    0 => (self.host.random)(),
                    id => id,
                };
                pf.settings.lock().hostid = id;
            }
            SETREASS => {
                // `PF_REASS_ENABLED | PF_REASS_NODF`; the second only with
                // the first.
                let v = word(arg, 0)? & 0x3;
                let v = if v & 1 == 0 { 0 } else { v };
                pf.reassemble.store(v, Ordering::Relaxed);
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
            XBEGIN | XCOMMIT | XROLLBACK => {
                pf.transaction(req, arg, user)?;
                if req == XCOMMIT {
                    pf.settle_frames(vnet);
                }
            }
            GETRULESETS | GETRULESET => {
                // `struct pfioc_ruleset`: a number, the path, a name.
                let nr = word(arg, 0)?;
                let (head, name) = arg.split_at_mut_checked(4 + PATH).ok_or(Errno::EINVAL)?;
                // One that fills its place is cut short.
                let path = &head[4..4 + PATH - 1];
                let path = path.split(|&c| c == 0).next().unwrap_or(&[]);
                let mut r = pf.rulesets.lock();
                if req == GETRULESETS {
                    let n = r.count(path)?;
                    head[..4].copy_from_slice(&n.to_ne_bytes());
                } else {
                    let found = r.name(path, nr)?;
                    name.fill(0);
                    let to = name.get_mut(..found.len()).ok_or(Errno::EINVAL)?;
                    to.copy_from_slice(&found);
                }
            }
            // `pfctl` asks by netlink; so many bytes, of none here.
            GETSRCNODES => {
                if let Some(len) = arg.get_mut(..4) {
                    len.fill(0);
                }
            }
            CLRSRCNODES => {
                pf.sources.kill(|_, _, _| true);
            }
            KILLSRCNODES => {
                // `struct pfioc_src_node_kill`: a family nobody looks at, two
                // `struct pf_rule_addr`, and how many went.
                let b: &mut [u8; 128] = arg.try_into().map_err(|_| Errno::EINVAL)?;
                let n = pf.sources.kill(|from, to, family| {
                    [(8, from), (64, to)].into_iter().all(|(at, a)| {
                        let part =
                            |i: usize| -> [u8; 16] { core::array::from_fn(|j| b[at + i + j]) };
                        let w = crate::rule::Address {
                            addr: part(0),
                            mask: part(16),
                            ..Default::default()
                        };
                        eval::has(&w, a, family) == (b[at + 52] == 0)
                    })
                });
                b[120..124].copy_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_ne_bytes());
            }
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
            ADDETHRULE => pf.add_frames(&list_in(arg, user)?)?,
            GETETHRULE => {
                let (l, r) = pf.frames(&list_in(arg, user)?, flags & WRITE != 0)?;
                list_out(arg, &l, user)?;
                if let Some(r) = r {
                    r.did.clear();
                }
            }
            SETSYNCOOKIES => pf.set_syncookies(&list_in(arg, user)?)?,
            KEEPCOUNTERS => {
                let keep = list_in(arg, user)?
                    .get_bool("keep_counters")
                    .ok_or(Errno::EBADMSG)?;
                pf.settings.lock().keep_counters = keep;
            }
            tablectl::CLRTABLES
            | tablectl::ADDTABLES
            | tablectl::DELTABLES
            | tablectl::GETTABLES
            | tablectl::GETTSTATS
            | tablectl::CLRTSTATS
            | tablectl::CLRADDRS
            | tablectl::ADDADDRS
            | tablectl::DELADDRS
            | tablectl::SETADDRS
            | tablectl::GETADDRS
            | tablectl::GETASTATS
            | tablectl::CLRASTATS
            | tablectl::TSTADDRS
            | tablectl::SETTFLAGS
            | tablectl::INADEFINE => pf.table_request(req, arg, user)?,
            _ => return Err(Errno::ENODEV),
        }
        if let (Some(v), Some(to)) = (answer, arg.get_mut(4..8)) {
            to.copy_from_slice(&v.to_ne_bytes());
        }
        Ok(())
    }
}

/// The time of day, as `pf`'s structures have it.
fn seconds() -> u32 {
    u32::try_from(now()).unwrap_or(u32::MAX)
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
pub(crate) fn elements(
    arg: &[u8],
    (count, each): (usize, usize),
    size: usize,
) -> Result<usize, Errno> {
    if usize::try_from(number(arg, each)?) != Ok(size) {
        return Err(Errno::ENODEV);
    }
    usize::try_from(number(arg, count)?)
        .ok()
        // Relaxed: a setting by itself.
        .filter(|n| *n <= MAX_COUNT.load(Ordering::Relaxed))
        .ok_or(Errno::EINVAL)
}

/// Which rule's addresses a request is about: `PF_AA_*`.
fn pool_of<'a>(r: &'a Request<'_>) -> Result<Which<'a>, Errno> {
    Ok(Which {
        anchor: r.name(8, PATH)?,
        action: r.byte(5)?,
        ticket: r.number(2)?,
    })
}

/// And those for what: `PF_RDR`, as older programs mean without saying,
/// `PF_NAT` or `PF_RT`.
fn wanted_use(r: &Request<'_>) -> Result<Use, Errno> {
    match r.number(10)? {
        0 | 8 => Ok(Use::Rdr),
        4 => Ok(Use::Nat),
        14 => Ok(Use::Route),
        _ => Err(Errno::EINVAL),
    }
}

/// A question what the ends of a connection are on the other side of a
/// translation (`struct pfioc_natlook`).
#[derive(Clone, Copy, Debug)]
struct Look {
    addr: [[u8; 16]; 2],
    port: [u16; 2],
    family: u8,
    proto: u8,
    /// `PF_INOUT` 0, `PF_IN` 1, `PF_OUT` 2.
    direction: u8,
}

impl Pf {
    /// `pf_ioctl_natlook`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a question about nothing, `EAFNOSUPPORT` for a family,
    /// `ENOENT` for no state and `E2BIG` for several.
    fn look(&self, q: &Look) -> Result<Ends, Errno> {
        let n = if q.family == INET { 4 } else { 16 };
        let none = |a: &[u8; 16]| a[..n].iter().all(|b| *b == 0);
        let has_ports = matches!(q.proto, proto::TCP | proto::UDP);
        if q.proto == 0
            || q.addr.iter().any(none)
            || has_ports && q.port.contains(&0)
            || q.direction > 2
        {
            return Err(Errno::EINVAL);
        }
        if !matches!(q.family, INET | INET6) {
            return Err(Errno::EAFNOSUPPORT);
        }
        // Theirs of one coming in is from here out.
        let incoming = q.direction == 1;
        let asked = Ends {
            addr: q.addr.map(|a| pools::only(a, q.family)),
            port: q.port,
        };
        let key = asked.key(!incoming, (q.family, q.proto));
        // Its source is the key's first end but for one coming in.
        let key = if incoming { key } else { key.through() };
        let ways: &[bool] = match q.direction {
            0 => &[false, true],
            1 => &[false],
            _ => &[true],
        };
        let found = self.states.get().and_then(|s| s.find_all(&key, ways));
        let (s, more) = found.ok_or(Errno::ENOENT)?;
        if more {
            return Err(Errno::E2BIG);
        }
        let k = if incoming { &s.stack } else { &s.wire };
        let i = usize::from(incoming);
        Ok(Ends {
            addr: [k.addr[i], k.addr[1 - i]],
            port: [k.port[i], k.port[1 - i]],
        })
    }

    fn anchor_limits(&self) -> AnchorLimits {
        let l = &self.settings.lock().limits;
        AnchorLimits {
            rules: l[Limit::Anchors as usize],
            ethernet: l[Limit::EthAnchors as usize],
        }
    }

    /// `PFNL_CMD_ADDRULE`: `PF_ART_*` are the set's ticket, the pools', the
    /// anchor, the one the rule calls, and the rule.
    #[inline(never)]
    fn add_rule(&self, r: &Request<'_>) -> Result<(), Errno> {
        let rule = RuleSettings::read(r.attribute(5).unwrap_or(&[]))?;
        rule.check()?;
        let which = Which {
            anchor: r.name(3, PATH)?,
            action: rule.action,
            ticket: r.number(1)?,
        };
        let limits = self.anchor_limits();
        let (pools, call) = (r.number(2)?, r.name(4, PATH)?);
        self.prepare(|t| t.add(which, pools, call, rule, (r.user, r.port), limits))
    }

    /// `DIOCXBEGIN`, `DIOCXCOMMIT` and `DIOCXROLLBACK`.
    #[inline(never)]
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
                self.prepare(|t| t.begin(&mut all, limits))?;
                for (i, e) in all.iter().enumerate() {
                    let at = place(i).wrapping_add(4 + PATH as u64);
                    user.copy_out(&e.ticket.to_ne_bytes(), at)?;
                }
                Ok(())
            }
            XCOMMIT => {
                let keep = self.settings.lock().keep_counters;
                let turn = self.turn();
                // The long part, without the lock.
                let mut merges = self.rulesets.lock().merges(&all);
                merges.values_mut().for_each(crate::tables::Merge::run);
                let sum = turn.change(|t| t.commit(&all, keep, &merges, now()))?;
                if let Some(sum) = sum {
                    self.settings.lock().checksum = sum;
                }
                Ok(())
            }
            _ => self.prepare(|t| t.roll_back(&all)),
        }
    }

    /// `DIOCADDETHRULE`.
    #[inline(never)]
    fn add_frames(&self, l: &NvList) -> Result<(), Errno> {
        let ticket = l.get_number("ticket").ok_or(Errno::EBADMSG)?;
        let anchor = l.get_string("anchor").unwrap_or("");
        let call = l.get_string("anchor_call").unwrap_or("");
        let set = frames::Settings::read(l)?;
        let limits = self.anchor_limits();
        let which = (anchor.as_bytes(), ticket);
        self.prepare(|t| t.add_frames(which, call.as_bytes(), set, limits))
    }

    /// `DIOCGETETHRULE`: what there is to tell of a rule; and it, if its
    /// counters are to be cleared once that is told.
    fn frames(
        &self,
        l: &NvList,
        may_clear: bool,
    ) -> Result<(NvList, Option<Arc<frames::Rule>>), Errno> {
        let ticket = l.get_number("ticket").ok_or(Errno::EBADMSG)?;
        let anchor = l.get_string("anchor").ok_or(Errno::EBADMSG)?;
        let clear = l.get_bool("clear").unwrap_or(false);
        if clear && !may_clear {
            return Err(Errno::EACCES);
        }
        let nr = l.get_number("nr").ok_or(Errno::EBADMSG)?;
        let which = (anchor.as_bytes(), ticket);
        let (r, held) = self.rulesets.lock().frames(which, nr)?;
        let from = normal(anchor.as_bytes());
        Ok((r.tell(from, held), clear.then_some(r)))
    }

    /// `DIOCGETETHRULES`, `DIOCGETETHRULESETS` and `DIOCGETETHRULESET`: about
    /// the Ethernet rules of an anchor, and the anchors in one.
    fn ethernet(&self, req: u32, l: &NvList) -> Result<NvList, Errno> {
        let text = |name| l.get_string(name).ok_or(Errno::EBADMSG);
        let mut r = self.rulesets.lock();
        let mut out = NvList::new();
        match req {
            GETETHRULES => {
                let (ticket, nr) = r.ethernet_info(text("anchor")?.as_bytes())?;
                out.add("ticket", Value::Number(u64::from(ticket)));
                out.add("nr", Value::Number(nr as u64));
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
        vnet: &Arc<net::Vnet>,
        arg: &mut [u8],
        user: &dyn User,
    ) -> Result<(), Errno> {
        // `struct pfioc_iface`: the name, the array, the element's size, the
        // count.
        let room = elements(arg, (7, 6), RECORD)?;
        let array = list_place(arg.get(16..24).ok_or(Errno::EINVAL)?, 1)?[0];
        let n = ifaces::Names::of(vnet);
        let named = self.rulesets.lock().interfaces();
        let counts = |name: &[u8]| ifaces::counts(vnet, name);
        let filter = iface_name(arg)?;
        let mut all = self.interfaces.lock();
        let (records, found) = all.list(&n, filter, room, seconds(), &named, &counts);
        drop(all);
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

/// `PF_STATE_VERSION`.
const STATE_VERSION: u64 = 2023_0404;

/// Which states to end (`struct pf_kstate_kill`).
#[derive(Debug, Default)]
struct Kill {
    id: u64,
    creator: u32,
    family: u8,
    proto: u8,
    src: End,
    dst: End,
    route: End,
    interface: Vec<u8>,
    label: Vec<u8>,
    /// Those on this host's other side too.
    pair: bool,
    /// The addresses are those that translation makes.
    translated: bool,
}

impl Kill {
    /// `clear_states_parser`: `PF_CS_*`.
    fn read(r: &Request<'_>) -> Result<Self, Errno> {
        let end = |ty| match r.attribute(ty) {
            Some(b) => End::read(b),
            None => Ok(End::default()),
        };
        Ok(Self {
            id: long(r.attribute(1))?,
            creator: r.number(2)?,
            family: r.byte(4)?,
            proto: r.byte(5)?,
            src: end(6)?,
            dst: end(7)?,
            route: end(8)?,
            interface: r.name(9, NAME)?.to_vec(),
            label: r.name(10, 64)?.to_vec(),
            pair: r.byte(11)? != 0,
            translated: r.byte(12)? != 0,
        })
    }

    /// `pf_killstates_row`.
    fn picks(&self, s: &State) -> bool {
        // From who began it.
        let (a, b) = if s.out { (1, 0) } else { (0, 1) };
        let k = if self.translated { &s.stack } else { &s.wire };
        let end = |e: &End, i: usize| {
            let there = eval::has(&e.address, &k.addr[i], k.family) == (e.not == 0);
            there && eval::has_port(e, k.port[i])
        };
        let Labels(labels) = &s.rule.set.labels;
        let by = s.acts.route.as_ref().map_or([0; 16], |r| r.addr);
        (self.family == 0 || self.family == k.family)
            && (self.proto == 0 || self.proto == k.proto)
            && end(&self.src, a)
            && end(&self.dst, b)
            && eval::has(&self.route.address, &by, k.family) == (self.route.not == 0)
            && (self.label.is_empty() || labels.iter().any(|l| l.bytes() == self.label))
            && (self.interface.is_empty() || self.interface == home(s))
    }
}

/// Eight bytes as a number, 0 for none.
fn long(b: Option<&[u8]>) -> Result<u64, Errno> {
    b.map_or(Ok(0), |b| {
        let b = b.try_into().map_err(|_| Errno::EINVAL)?;
        Ok(u64::from_ne_bytes(b))
    })
}

impl Pf {
    /// `pf_handle_killclear_states`: how many went.
    fn kill_states(&self, r: &Request<'_>) -> Result<usize, Errno> {
        let k = Kill::read(r)?;
        let Some(states) = self.states.get() else {
            return Ok(0);
        };
        if r.command == cmd::CLRSTATES {
            let all = k.interface.is_empty();
            return Ok(states.kill((k.pair, k.translated), |s, _| all || home(s) == k.interface));
        }
        if k.id != 0 {
            let ours = k.creator == 0 || k.creator == self.settings.lock().hostid;
            return Ok(states.kill((false, false), |s, _| ours && s.id.to_be() == k.id));
        }
        Ok(states.kill((k.pair, k.translated), |s, _| k.picks(s)))
    }

    /// `pf_handle_getstates`: one by its id, or all that the request picks.
    fn tell_states(&self, r: &Request<'_>, out: &mut Vec<u8>) -> Result<(), Errno> {
        // `PF_ST_*`.
        let (id, creator) = (long(r.attribute(1))?, r.number(2)?);
        let interface = r.name(3, NAME)?;
        let family = r.byte(19)?;
        let proto = match r.attribute(21) {
            Some(b) => u16::read(b)?,
            None => 0,
        };
        let address = |ty| r.attribute(ty).map_or(Ok([0; 16]), <[u8; 16]>::read);
        let (addr, mask) = (address(29)?, address(30)?);
        let (host, timeouts) = {
            let s = self.settings.lock();
            (s.hostid, s.timeouts)
        };
        let among = |a: &[u8; 16], family: u8| {
            let n = if family == INET { 4 } else { 16 };
            (0..n).all(|i| (a[i] ^ addr[i]) & mask[i] == 0)
        };
        let mut found = false;
        if let Some(states) = self.states.get() {
            let l = Lives {
                timeouts,
                states: states.len() as u64,
            };
            states.each(|s, live| {
                let k = &s.wire;
                let picked = if id != 0 {
                    s.id.to_be() == id && creator == host
                } else {
                    (creator == 0 || creator == host)
                        && (interface.is_empty() || interface == shown_interface(s))
                        && (proto == 0 || proto == u16::from(k.proto))
                        && (family == 0 || family == k.family)
                        && [k, &s.stack]
                            .iter()
                            .any(|k| k.addr.iter().any(|a| among(a, k.family)))
                };
                if picked {
                    found = true;
                    let mut m = if id != 0 { r.reply() } else { r.part() };
                    tell_state(&mut m, s, live, &l, host);
                    out.extend(m.finish());
                }
            });
        }
        if id == 0 {
            out.extend(r.end());
        } else if !found {
            return Err(Errno::ENOENT);
        }
        Ok(())
    }
}

/// The interface a state is of, for who asks for one's.
fn home(s: &State) -> &[u8] {
    s.bound().unwrap_or(&s.interface)
}

/// The interface a state is shown on: `all`, unless it is bound to one.
fn shown_interface(s: &State) -> &[u8] {
    s.bound().unwrap_or(b"all")
}

/// `state_flags`: what its rules do with its packets.
fn state_flags(s: &State) -> u16 {
    // `PFSTATE_ALLOWOPTS`, `PFSTATE_SLOPPY`.
    let all = [
        (s.acts.options, 1),
        (s.sloppy, 2),
        (s.acts.no_df, NO_DF),
        (s.acts.tos.is_some(), SET_TOS),
        (s.acts.random_id, RANDOM_ID),
        (s.acts.timestamps, SCRUB_TCP),
        (s.acts.priority.is_some(), SET_PRIORITY),
    ];
    let set = all.iter().filter(|(on, _)| *on);
    set.fold(0, |f, (_, bit)| f | bit)
}

/// `dump_state`.
fn tell_state(m: &mut Msg, s: &State, live: &Live, l: &Lives, host: u32) {
    m.attr(28, &STATE_VERSION.to_ne_bytes());
    for (ty, k) in [(5, &s.wire), (6, &s.stack)] {
        let n = if k.family == INET { 4 } else { 16 };
        let at = m.nest(ty);
        m.attr(1, &k.addr[0][..n]);
        m.attr(2, &k.addr[1][..n]);
        m.attr(3, &k.port[0].to_be_bytes());
        m.attr(4, &k.port[1].to_be_bytes());
        m.u8(5, k.family);
        m.attr(6, &u16::from(k.proto).to_ne_bytes());
        m.end_nest(at);
    }
    m.u8(21, s.wire.proto);
    m.u8(19, s.wire.family);
    m.string(3, shown_interface(s));
    m.string(4, s.first_on());
    let now = net::uptime();
    let word = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
    m.u32(13, word(now.saturating_sub(s.created)));
    m.u32(14, word(s.expires(live, l).saturating_sub(now)));
    m.u8(22, if s.out { 2 } else { 1 });
    m.u8(23, s.acts.log);
    m.u8(24, u8::try_from(live.timeout as usize).unwrap_or(0));
    m.attr(25, &state_flags(s).to_ne_bytes());
    let held = s.sources.iter().flatten();
    let flags = held.fold(0, |all, h| all | h.flags());
    // `PFSYNC_FLAG_SRCNODE`, `PFSYNC_FLAG_NATSRCNODE`.
    m.u8(
        26,
        if flags & 1 != 0 { 4 } else { 0 } | if flags & 6 != 0 { 8 } else { 0 },
    );
    m.u8(38, flags);
    m.attr(1, &s.id.to_be_bytes());
    m.u32(2, u32::from_be(host));
    m.u32(10, s.rule.number);
    m.u32(11, s.anchor.as_ref().map_or(u32::MAX, |a| a.number));
    m.u32(12, s.nat.as_ref().map_or(u32::MAX, |r| r.number));
    for (ty, v) in [
        (15, live.packets[0]),
        (16, live.packets[1]),
        (17, live.bytes[0]),
        (18, live.bytes[1]),
    ] {
        m.attr(ty, &v.to_ne_bytes());
    }
    m.u32(31, s.acts.table);
    m.u8(32, s.acts.min_ttl);
    m.attr(33, &s.acts.max_mss.to_ne_bytes());
    if let Some(r) = &s.acts.route {
        let n = if r.family == INET { 4 } else { 16 };
        m.attr(9, &r.addr[..n]);
        m.u8(36, r.how);
        m.string(37, r.interface.bytes());
        m.u8(39, r.family);
    }
    for (ty, p) in [(7, &live.from), (8, &live.to)] {
        let at = m.nest(ty);
        m.u32(5, p.next);
        m.u32(6, p.limit);
        m.u32(7, 0);
        m.attr(8, &p.window.to_ne_bytes());
        m.attr(9, &0u16.to_ne_bytes());
        m.u8(10, p.level);
        m.u8(11, p.scale);
        m.end_nest(at);
    }
}
