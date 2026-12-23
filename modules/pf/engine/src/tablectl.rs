// SPDX-License-Identifier: BSD-2-Clause
//! What `pfctl -t` asks: the requests about tables, of `/dev/pf` and of the
//! netlink family.
//!
//! Behavior reference: sys/netpfil/pf/pf_ioctl.c (`DIOCR*`), pf_nl.c
//! (`pf_handle_*_table*`, `pf_handle_*_tstats`, `pf_handle_*_addrs`),
//! pf_table.c.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use abi::errno::Errno;
use net::genl::Request;

use crate::control::{MAX_COUNT, User, cmd, elements, iowr};
use crate::prefixes::Prefix;
use crate::rule::INET;
use crate::rulesets::PATH;
use crate::tables::{ADDRESS, Address, Content, Id, NAME, Told, accept, how, tflag};
use crate::tables::{Table, fate};
use crate::wire::{Value as _, attributes};
use crate::{Limit, Pf, now};

/// `struct pfr_table`: the anchor, the name, the flags, and a mark.
const TABLE: usize = PATH + NAME + 8;

/// `struct pfioc_table`.
const REQUEST: u32 = 1104;

/// `struct pfr_tstats`, `struct pfr_astats`.
const TABLE_COUNTS: usize = 1200;
const ADDRESS_COUNTS: usize = 96;

/// The most addresses one netlink request gives.
const MOST: usize = 256;

const fn table(number: u32) -> u32 {
    iowr(number, REQUEST)
}

pub(crate) const CLRTABLES: u32 = table(60);
pub(crate) const ADDTABLES: u32 = table(61);
pub(crate) const DELTABLES: u32 = table(62);
pub(crate) const GETTABLES: u32 = table(63);
pub(crate) const GETTSTATS: u32 = table(64);
pub(crate) const CLRTSTATS: u32 = table(65);
pub(crate) const CLRADDRS: u32 = table(66);
pub(crate) const ADDADDRS: u32 = table(67);
pub(crate) const DELADDRS: u32 = table(68);
pub(crate) const SETADDRS: u32 = table(69);
pub(crate) const GETADDRS: u32 = table(70);
pub(crate) const GETASTATS: u32 = table(71);
pub(crate) const CLRASTATS: u32 = table(72);
pub(crate) const TSTADDRS: u32 = table(73);
pub(crate) const SETTFLAGS: u32 = table(74);
pub(crate) const INADEFINE: u32 = table(77);

/// Whether `req` only looks.
pub(crate) fn reads(req: u32) -> bool {
    matches!(req, GETTABLES | GETTSTATS | GETADDRS | GETASTATS | TSTADDRS)
}

/// Whether `req` is allowed above securelevel 2: what a table holds may
/// change, and which tables there are only for trial.
pub(crate) fn secure(req: u32, arg: &[u8]) -> bool {
    reads(req)
        || matches!(
            req,
            CLRTSTATS | CLRADDRS | ADDADDRS | DELADDRS | SETADDRS | CLRASTATS
        )
        || (matches!(req, CLRTABLES | ADDTABLES | DELTABLES | SETTFLAGS) && is_trial(arg))
}

/// Whether `req` is allowed on a file not open for writing.
pub(crate) fn unwritten(req: u32, arg: &[u8]) -> bool {
    let changes = matches!(
        req,
        CLRTABLES
            | ADDTABLES
            | DELTABLES
            | CLRTSTATS
            | CLRADDRS
            | ADDADDRS
            | DELADDRS
            | SETADDRS
            | SETTFLAGS
    );
    reads(req) || (changes && is_trial(arg))
}

/// The numbers of a `struct pfioc_table`, by their place in it.
#[derive(Clone, Copy, Debug)]
enum Field {
    TableFlags = 264,
    Each = 268,
    Size = 269,
    /// Also `pfrio_naddr` and `pfrio_setflag`.
    Size2 = 270,
    /// Also `pfrio_clrflag`, `pfrio_nzero` and `pfrio_nmatch`.
    Added = 271,
    Deleted = 272,
    Changed = 273,
    Flags = 274,
    Ticket = 275,
}

fn get(arg: &[u8], f: Field) -> Result<u32, Errno> {
    let at = 4 * f as usize;
    let b = arg.get(at..at + 4).and_then(|b| b.try_into().ok());
    b.map(u32::from_ne_bytes).ok_or(Errno::EINVAL)
}

/// Puts a count there.
fn put(arg: &mut [u8], f: Field, n: usize) {
    let at = 4 * f as usize;
    if let Some(to) = arg.get_mut(at..at + 4) {
        to.copy_from_slice(&i32::try_from(n).unwrap_or(i32::MAX).to_ne_bytes());
    }
}

fn is_trial(arg: &[u8]) -> bool {
    get(arg, Field::Flags).is_ok_and(|f| f & how::DUMMY != 0)
}

/// The text at the start of `b`, which has nothing after its end.
fn text(b: &[u8]) -> Result<&[u8], Errno> {
    let len = b.iter().position(|c| *c == 0).ok_or(Errno::EINVAL)?;
    let (s, rest) = b.split_at(len);
    if rest.iter().any(|c| *c != 0) {
        return Err(Errno::EINVAL);
    }
    Ok(s)
}

/// A `struct pfr_table`'s table and flags, of which only `known` may be set.
fn table_in(b: &[u8], user: bool, known: u32) -> Result<(Id, u32), Errno> {
    let (anchor, name) = (b.get(..PATH), b.get(PATH..PATH + NAME));
    let (Some(anchor), Some(name)) = (anchor, name) else {
        return Err(Errno::EINVAL);
    };
    let flags = get(b, Field::TableFlags)?;
    if flags & !known != 0 {
        return Err(Errno::EINVAL);
    }
    Ok((Id::new(text(anchor)?, text(name)?, user)?, flags))
}

/// `t` as one, in the first bytes of `N`.
fn table_out<const N: usize>(t: &Told) -> [u8; N] {
    let mut b = [0; N];
    for (at, s) in [(0, &t.id.anchor), (PATH, &t.id.name)] {
        b[at..at + s.len()].copy_from_slice(s);
    }
    b[PATH + NAME..PATH + NAME + 4].copy_from_slice(&t.flags.to_ne_bytes());
    b
}

/// The caller's array: where it is, and how many there are in it.
#[derive(Clone, Copy, Debug)]
struct Array {
    at: u64,
    count: usize,
}

impl Array {
    /// That of a request, of elements of `each` bytes.
    fn of(arg: &[u8], each: usize) -> Result<Self, Errno> {
        let at = arg.get(PATH + NAME + 8..PATH + NAME + 16);
        let at = at.and_then(|b| b.try_into().ok()).ok_or(Errno::EINVAL)?;
        Ok(Self {
            at: u64::from_ne_bytes(at),
            count: elements(arg, (Field::Size as usize, Field::Each as usize), each)?,
        })
    }

    /// The same, with no limit of its own: the filter has only so many, and
    /// a negative count is more than that.
    fn unlimited(arg: &[u8], each: usize) -> Result<Self, Errno> {
        if usize::try_from(get(arg, Field::Each)?) != Ok(each) {
            return Err(Errno::ENODEV);
        }
        let count = get(arg, Field::Size)?;
        let mut a = arg.to_vec();
        put(&mut a, Field::Size, 0);
        Ok(Self {
            count: usize::try_from(count).unwrap_or(usize::MAX),
            ..Self::of(&a, each)?
        })
    }

    fn addresses(self, user: &dyn User) -> Result<Vec<Address>, Errno> {
        // As many as `net.pf.request_maxcount` says, which may be too many.
        let mut b = Vec::new();
        let len = self.count.checked_mul(ADDRESS).ok_or(Errno::ENOMEM)?;
        b.try_reserve_exact(len).map_err(|_| Errno::ENOMEM)?;
        b.resize(len, 0);
        user.copy_in(self.at, &mut b)?;
        b.as_chunks::<ADDRESS>()
            .0
            .iter()
            .map(Address::read)
            .collect()
    }

    fn put_addresses(self, all: &[Address], user: &dyn User) -> Result<(), Errno> {
        let b: Vec<u8> = all.iter().flat_map(Address::bytes).collect();
        user.copy_out(&b, self.at)
    }

    fn tables(self, user: &dyn User, known: u32) -> Result<Vec<(Id, u32)>, Errno> {
        let mut all = Vec::new();
        for i in 0..self.count {
            let mut b = [0; TABLE];
            user.copy_in(self.at.wrapping_add((i * TABLE) as u64), &mut b)?;
            all.push(table_in(&b, true, known)?);
        }
        Ok(all)
    }
}

impl Pf {
    fn limit_of(&self, l: Limit) -> u32 {
        self.settings.lock().limits[l as usize]
    }

    /// Changes what the table `id` holds: `f` makes of it what it is to be,
    /// how many entries more that is, and the answer. For a `trial` only the
    /// answer.
    fn edit<R>(
        &self,
        id: &Id,
        trial: bool,
        f: impl FnOnce(&Content) -> (Content, usize, R),
    ) -> Result<R, Errno> {
        let turn = self.turn();
        let limit = self.limit_of(Limit::TableEntries);
        let old = self.rulesets.lock().tables.open(id)?;
        // The long part, without the lock.
        let (mut new, more, answer) = f(&old);
        if trial {
            self.rulesets.lock().tables.room(more, limit)?;
        } else {
            turn.change(|t| t.swap(id, &mut new, (more, limit)))?;
        }
        Ok(answer)
    }

    pub(crate) fn add_addresses(
        &self,
        id: &Id,
        all: &mut [Address],
        flags: u32,
    ) -> Result<usize, Errno> {
        accept(flags, how::DUMMY | how::FEEDBACK)?;
        self.edit(id, flags & how::DUMMY != 0, |old| {
            let (new, n) = old.with(all, now());
            (new, n, n)
        })
    }

    /// `pfr_insert_kentry`: puts an address into `t`, or what stands for it.
    pub(crate) fn insert_into(&self, t: &Table, addr: [u8; 16], family: u8) -> Result<(), Errno> {
        let mut all = [Address {
            prefix: Prefix::new(addr, if family == INET { 32 } else { 128 }),
            family,
            not: false,
            fate: fate::NONE,
        }];
        let own = t.id();
        self.add_addresses(&own, &mut all, 0)
            .or_else(|_| self.add_addresses(&own.main(), &mut all, 0))
            .map(|_| ())
    }

    fn delete_addresses(&self, id: &Id, all: &mut [Address], flags: u32) -> Result<usize, Errno> {
        accept(flags, how::DUMMY | how::FEEDBACK)?;
        self.edit(id, flags & how::DUMMY != 0, |old| {
            let (new, n) = old.without(all);
            (new, 0, n)
        })
    }

    fn clear_addresses(&self, id: &Id, flags: u32) -> Result<usize, Errno> {
        accept(flags, how::DUMMY)?;
        self.edit(id, flags & how::DUMMY != 0, |old| {
            (Content::default(), 0, old.len())
        })
    }

    fn clear_counts(&self, id: &Id, flags: u32) -> Result<bool, Errno> {
        accept(flags, how::DUMMY | how::ADDRESSES)?;
        let (trial, now) = (flags & how::DUMMY != 0, now());
        let held = self.rulesets.lock().clear_counts(id, trial, now);
        if let Some(held) = &held
            && !trial
            && flags & how::ADDRESSES != 0
        {
            held.clear(now);
        }
        Ok(held.is_some())
    }

    /// `pfr_clr_tables`: how many went.
    fn clear_tables(&self, anchor: &[u8], flags: u32) -> Result<usize, Errno> {
        let turn = self.turn();
        let all = self.rulesets.lock().clearable(anchor, flags)?;
        if flags & how::DUMMY == 0 {
            turn.each(&all, |t, id| t.delete_table(id, 0).map(|_| ()))?;
            turn.publish();
        }
        Ok(all.len())
    }

    /// `pfr_add_tables`: how many are new. All are added, or none.
    fn add_tables(&self, all: Vec<(Id, u32)>, flags: u32) -> Result<usize, Errno> {
        accept(flags, how::DUMMY)?;
        let turn = self.turn();
        let limit = self.limit_of(Limit::Anchors);
        let mut made = Vec::new();
        let r = turn.each(once(all), |t, (id, f)| {
            if let Some(was) = t.add_table(&id, f, flags, limit, now())? {
                made.push((id, was));
            }
            Ok(())
        });
        let trial = flags & how::DUMMY != 0;
        if r.is_err() && !trial {
            let _ = turn.each(made.iter().rev(), |t, (id, was)| {
                t.undo_table(id, *was);
                Ok(())
            });
        }
        r?;
        if !trial {
            turn.publish();
        }
        Ok(made.len())
    }

    /// `pfr_del_tables`: how many went.
    fn delete_tables(&self, all: Vec<(Id, u32)>, flags: u32) -> Result<usize, Errno> {
        accept(flags, how::DUMMY)?;
        let turn = self.turn();
        let mut n = 0;
        turn.each(once(all), |t, (id, _)| {
            n += usize::from(t.delete_table(&id, flags)?);
            Ok(())
        })?;
        turn.publish();
        Ok(n)
    }

    /// `pfr_set_tflags`, with the flags to set and to clear: how many changed,
    /// and how many went.
    fn change_tables(
        &self,
        all: Vec<(Id, u32)>,
        how: (u32, u32),
        flags: u32,
    ) -> Result<(usize, usize), Errno> {
        accept(flags, how::DUMMY)?;
        if (how.0 | how.1) & !tflag::USER != 0 || how.0 & how.1 != 0 {
            return Err(Errno::EINVAL);
        }
        let turn = self.turn();
        let (mut changed, mut gone) = (0, 0);
        turn.each(once(all), |t, (id, _)| {
            let (c, g) = t.change_table(&id, how, flags)?;
            changed += usize::from(c);
            gone += usize::from(g);
            Ok(())
        })?;
        turn.publish();
        Ok((changed, gone))
    }

    /// The requests of `/dev/pf` that take a `struct pfioc_table`.
    pub(crate) fn table_request(
        &self,
        req: u32,
        arg: &mut [u8],
        user: &dyn User,
    ) -> Result<(), Errno> {
        if u32::try_from(arg.len()) != Ok(REQUEST) {
            return Err(Errno::EINVAL);
        }
        let flags = get(arg, Field::Flags)?;
        match req {
            CLRTABLES | ADDTABLES | DELTABLES | GETTABLES | GETTSTATS | CLRTSTATS | SETTFLAGS => {
                self.tables_request(req, arg, flags, user)
            }
            INADEFINE => {
                accept(flags, how::DUMMY | how::ADDRESSES)?;
                let all = Array::of(arg, ADDRESS)?.addresses(user)?;
                if !all.is_empty() && flags & how::ADDRESSES == 0 {
                    return Err(Errno::EINVAL);
                }
                let (id, table_flags) = table_in(arg, true, tflag::USER)?;
                let mut content =
                    (flags & how::ADDRESSES != 0).then(|| Content::of_list(&all, now()));
                let n = content.as_ref().map_or(0, Content::len);
                let limits = (
                    self.limit_of(Limit::TableEntries),
                    self.limit_of(Limit::Anchors),
                );
                let (ticket, trial) = (get(arg, Field::Ticket)?, flags & how::DUMMY != 0);
                let new = self
                    .prepare(|t| t.define(&id, table_flags, &mut content, ticket, trial, limits))?;
                put(arg, Field::Added, usize::from(new));
                put(arg, Field::Size2, n);
                Ok(())
            }
            _ => self.addresses_request(req, arg, flags, user),
        }
    }

    /// Those about tables as such.
    fn tables_request(
        &self,
        req: u32,
        arg: &mut [u8],
        flags: u32,
        user: &dyn User,
    ) -> Result<(), Errno> {
        let anchor = || text(arg.get(..PATH).ok_or(Errno::EINVAL)?).map(<[u8]>::to_vec);
        // Too many are more than there is memory for.
        let array = |arg: &[u8]| {
            Array::of(arg, TABLE).map_err(|e| match e {
                Errno::EINVAL => Errno::ENOMEM,
                e => e,
            })
        };
        match req {
            CLRTABLES => {
                if get(arg, Field::Each)? != 0 {
                    return Err(Errno::ENODEV);
                }
                let anchor = anchor()?;
                let n = self.clear_tables(&anchor, flags)?;
                put(arg, Field::Deleted, n);
            }
            ADDTABLES => {
                let all = array(arg)?.tables(user, tflag::USER)?;
                put(arg, Field::Added, self.add_tables(all, flags)?);
            }
            DELTABLES => {
                let all = array(arg)?.tables(user, 0)?;
                put(arg, Field::Deleted, self.delete_tables(all, flags)?);
            }
            CLRTSTATS => {
                let a = match array(arg) {
                    Ok(a) => a,
                    // As there: it once took the tables there are to be the
                    // most that can be meant.
                    Err(Errno::ENOMEM) => {
                        put(arg, Field::Size, MAX_COUNT.load(Ordering::Relaxed));
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                };
                accept(flags, how::DUMMY | how::ADDRESSES)?;
                let mut n = 0;
                for (id, _) in a.tables(user, 0)? {
                    n += usize::from(self.clear_counts(&id, flags)?);
                }
                put(arg, Field::Added, n);
            }
            SETTFLAGS => {
                let mut a = Array::unlimited(arg, TABLE)?;
                let there = self.rulesets.lock().count_tables(&anchor()?, flags)?;
                a.count = a.count.min(there);
                put(arg, Field::Size, a.count);
                let all = a.tables(user, 0)?;
                let how = (get(arg, Field::Size2)?, get(arg, Field::Added)?);
                let (changed, gone) = self.change_tables(all, how, flags)?;
                put(arg, Field::Changed, changed);
                put(arg, Field::Deleted, gone);
            }
            _ => {
                let each = if req == GETTABLES {
                    TABLE
                } else {
                    TABLE_COUNTS
                };
                let array = Array::unlimited(arg, each)?;
                let all = self.rulesets.lock().told_tables(&anchor()?, flags)?;
                if all.len() <= array.count {
                    let mut at = array.at;
                    for t in &all {
                        if req == GETTABLES {
                            user.copy_out(&table_out::<TABLE>(t), at)?;
                        } else {
                            user.copy_out(&table_counts(t), at)?;
                        }
                        at = at.wrapping_add(each as u64);
                    }
                }
                put(arg, Field::Size, all.len());
            }
        }
        Ok(())
    }

    /// Those about what a table holds.
    fn addresses_request(
        &self,
        req: u32,
        arg: &mut [u8],
        flags: u32,
        user: &dyn User,
    ) -> Result<(), Errno> {
        let feedback = flags & how::FEEDBACK != 0;
        let trial = flags & how::DUMMY != 0;
        // To look into it, or change it: the filter's own only the first.
        let id = |changes| table_in(arg, changes, 0).map(|t| t.0);
        match req {
            CLRADDRS => {
                if get(arg, Field::Each)? != 0 {
                    return Err(Errno::ENODEV);
                }
                let n = self.clear_addresses(&id(true)?, flags)?;
                put(arg, Field::Deleted, n);
            }
            GETADDRS | GETASTATS => {
                accept(flags, 0)?;
                let each = if req == GETADDRS {
                    ADDRESS
                } else {
                    ADDRESS_COUNTS
                };
                let array = Array::of(arg, each)?;
                let t = self.rulesets.lock().tables.look(&id(false)?)?;
                if t.content.len() <= array.count {
                    let mut b = Vec::with_capacity(t.content.len() * each);
                    for (mut a, counts) in t.content.told(t.counted) {
                        if req == GETADDRS {
                            a.fate = 0;
                        }
                        b.extend_from_slice(&a.bytes());
                        if req == GETASTATS {
                            // To the numbers' alignment.
                            b.extend_from_slice(&[0; 4]);
                            b.extend(counts.iter().flat_map(|c| c.to_ne_bytes()));
                        }
                    }
                    user.copy_out(&b, array.at)?;
                }
                put(arg, Field::Size, t.content.len());
            }
            SETADDRS => {
                accept(flags, how::DUMMY | how::FEEDBACK)?;
                let array = Array::of(arg, ADDRESS)?;
                let room = get(arg, Field::Size2)?;
                let room = usize::try_from(room).map_err(|_| Errno::EINVAL)?;
                if room > MAX_COUNT.load(Ordering::Relaxed) {
                    return Err(Errno::EINVAL);
                }
                let mut all = array.addresses(user)?;
                let id = id(true)?;
                let mut set = |trial| {
                    self.edit(&id, trial, |old| {
                        let (new, c, gone) = old.replaced(&mut all, now());
                        (new, c.added, (c, gone))
                    })
                };
                // With too little room for what went, nothing is changed.
                if feedback && room != 0 {
                    let need = array.count + set(true)?.1.len();
                    if need > room {
                        put(arg, Field::Size2, need);
                        return Ok(());
                    }
                }
                let (c, mut gone) = set(trial)?;
                if feedback {
                    let told = array.count + gone.len();
                    if room >= told {
                        all.append(&mut gone);
                    }
                    array.put_addresses(&all, user)?;
                    put(arg, Field::Size2, told);
                }
                put(arg, Field::Added, c.added);
                put(arg, Field::Deleted, c.deleted);
                put(arg, Field::Changed, c.changed);
            }
            _ => {
                let array = Array::of(arg, ADDRESS)?;
                let mut all = array.addresses(user)?;
                let (field, n) = match req {
                    ADDADDRS => (
                        Field::Added,
                        self.add_addresses(&id(true)?, &mut all, flags)?,
                    ),
                    DELADDRS => (
                        Field::Deleted,
                        self.delete_addresses(&id(true)?, &mut all, flags)?,
                    ),
                    CLRASTATS => {
                        accept(flags, how::DUMMY | how::FEEDBACK)?;
                        let t = self.rulesets.lock().tables.look(&id(false)?)?;
                        let n = t.content.clear_some(&mut all, trial, now());
                        (Field::Added, n)
                    }
                    TSTADDRS => {
                        accept(flags, how::REPLACE)?;
                        let t = self.rulesets.lock().tables.look(&id(false)?)?;
                        let n = t.content.test(&mut all, flags & how::REPLACE != 0)?;
                        (Field::Added, n)
                    }
                    _ => return Err(Errno::ENODEV),
                };
                if feedback || req == TSTADDRS {
                    array.put_addresses(&all, user)?;
                }
                put(arg, field, n);
            }
        }
        Ok(())
    }

    /// The netlink commands about tables.
    pub(crate) fn table_command(&self, r: &Request<'_>, out: &mut Vec<u8>) -> Result<(), Errno> {
        // `PF_T_*`: the anchor, the name, its flags, the request's.
        let id = |user| {
            if r.command != cmd::ADD_TABLE && r.number(3)? != 0 {
                return Err(Errno::EINVAL);
            }
            Id::new(r.name(1, PATH)?, r.name(2, NAME)?, user)
        };
        // The answer's attribute, and whether it has eight bytes.
        let (ty, n, long) = match r.command {
            cmd::CLEAR_TABLES => {
                let (anchor, flags) = (r.name(1, PATH)?, r.number(4)?);
                let n = self.clear_tables(anchor, flags)?;
                (5, n, false)
            }
            cmd::ADD_TABLE => {
                let (id, table_flags, flags) = (id(true)?, r.number(3)?, r.number(4)?);
                if table_flags & !tflag::USER != 0 {
                    return Err(Errno::EINVAL);
                }
                let new = self.add_tables(alloc::vec![(id, table_flags)], flags)?;
                (6, new, false)
            }
            cmd::DEL_TABLE => {
                let (id, flags) = (id(true)?, r.number(4)?);
                let gone = self.delete_tables(alloc::vec![(id, 0)], flags)?;
                (5, gone, false)
            }
            cmd::GET_TSTATS => {
                let (anchor, flags) = (r.name(1, PATH)?, r.number(4)?);
                let all = self.rulesets.lock().told_tables(anchor, flags)?;
                for t in &all {
                    out.extend(tell_table(r, t));
                }
                out.extend(r.end());
                return Ok(());
            }
            cmd::CLR_TSTATS => {
                let there = self.clear_counts(&id(false)?, r.number(4)?)?;
                (9, usize::from(there), true)
            }
            cmd::CLR_ADDRS => {
                let n = self.clear_addresses(&id(true)?, r.number(4)?)?;
                (5, n, true)
            }
            _ => {
                // `PF_TA_*`: the table, the addresses, the request's flags.
                let id = nested_table(r.attribute(1).unwrap_or(&[]))?;
                let mut all = Vec::new();
                while let Some(b) = r.nth(2, all.len()) {
                    if all.len() == MOST {
                        return Err(Errno::E2BIG);
                    }
                    all.push(nested_address(b)?);
                }
                let flags = r.number(3)?;
                if r.command == cmd::TABLE_ADD_ADDR {
                    (4, self.add_addresses(&id, &mut all, flags)?, false)
                } else {
                    (5, self.delete_addresses(&id, &mut all, flags)?, false)
                }
            }
        };
        let mut m = r.reply();
        if long {
            m.attr(ty, &(n as u64).to_ne_bytes());
        } else {
            m.u32(ty, count(n));
        }
        out.extend(m.finish());
        Ok(())
    }
}

/// Each table only the first time it is named.
fn once(all: Vec<(Id, u32)>) -> impl Iterator<Item = (Id, u32)> {
    let mut seen = BTreeSet::new();
    all.into_iter()
        .filter(move |(id, _)| seen.insert(id.clone()))
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// `t` as a `struct pfr_tstats`.
fn table_counts(t: &Told) -> [u8; TABLE_COUNTS] {
    let mut b = table_out::<TABLE_COUNTS>(t);
    let longs = t.counts.iter().chain([&t.since]);
    for (i, c) in longs.enumerate() {
        let at = TABLE + 8 * i;
        b[at..at + 8].copy_from_slice(&c.to_ne_bytes());
    }
    for (i, n) in [t.len, t.used[0], t.used[1]].into_iter().enumerate() {
        let at = TABLE + 8 * 15 + 4 * i;
        b[at..at + 4].copy_from_slice(&count(n).to_ne_bytes());
    }
    b
}

/// `pf_handle_get_tstats`'s message about one, `PF_TS_*`.
fn tell_table(r: &Request<'_>, t: &Told) -> Vec<u8> {
    let mut m = r.part();
    let at = m.nest(1);
    m.string(1, &t.id.anchor);
    m.string(2, &t.id.name);
    m.u32(3, t.flags);
    m.end_nest(at);
    let used = t.used.map(|n| n as u64);
    for (ty, all) in [(2, &t.counts[..6]), (3, &t.counts[6..12]), (8, &used[..])] {
        let at = m.nest(ty);
        for c in all {
            m.attr(0, &c.to_ne_bytes());
        }
        m.end_nest(at);
    }
    for (ty, c) in [
        (4, t.counts[12]),
        (5, t.counts[13]),
        (6, t.since),
        (7, t.len as u64),
    ] {
        m.attr(ty, &c.to_ne_bytes());
    }
    m.finish()
}

/// `nested_table_parser`: a table whose addresses are to change.
fn nested_table(b: &[u8]) -> Result<Id, Errno> {
    let (mut anchor, mut name): (&[u8], &[u8]) = (&[], &[]);
    for (ty, d) in attributes(b) {
        let s = d.split(|c| *c == 0).next().unwrap_or(&[]);
        match ty {
            1 => anchor = s,
            2 => name = s,
            3 if u32::read(d)? != 0 => return Err(Errno::EINVAL),
            _ => {}
        }
    }
    Id::new(anchor, name, true)
}

/// `pfra_addr_parser`: `PFR_A_*`.
fn nested_address(b: &[u8]) -> Result<Address, Errno> {
    let mut a = [0; ADDRESS];
    for (ty, d) in attributes(b) {
        match ty {
            1 => a[16] = u8::read(d)?,
            2 => a[17] = u8::read(d)?,
            3 => a[18] = u8::from(u8::read(d)? != 0),
            4 => a[..16].copy_from_slice(&<[u8; 16]>::read(d)?),
            _ => {}
        }
    }
    Address::read(&a)
}
