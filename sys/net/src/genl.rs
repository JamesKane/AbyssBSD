// SPDX-License-Identifier: BSD-2-Clause
//! Generic netlink families that a module adds (`genl_register_family`):
//! `pf.ko`'s is what `pfctl` talks to. The controller, `nlctrl`, lists
//! them and answers for itself (`crate::netlink`).
//!
//! Behavior reference: sys/netlink/netlink_generic.c.

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use sync::SpinLock;

use crate::Vnet;
use crate::netlink::{Ctx, Hdr, Msg, attrs, find, rd32};

/// `MAX_FAMILIES`.
const MAX: usize = 20;
/// The first id a module's family takes, after the controller's 16.
const FIRST: u16 = 17;

/// `NLM_F_MULTI`, `NLMSG_DONE`.
const MULTI: u16 = 0x2;
const DONE: u16 = 3;

/// What a command answers to (`GENL_CMD_CAP_*`).
pub mod cap {
    pub const DO: u32 = 0x2;
    pub const DUMP: u32 = 0x4;
    /// Its attributes are checked against a list.
    pub const HASPOL: u32 = 0x8;
}

/// A command a family has (`struct genl_cmd`).
#[derive(Clone, Copy, Debug)]
pub struct Command {
    pub number: u8,
    /// [`cap`] bits.
    pub caps: u32,
    /// The securelevel from which on it is refused, 0 for none.
    pub secure: i32,
}

/// A request to a family.
#[derive(Debug)]
pub struct Request<'a> {
    pub vnet: &'a Arc<Vnet>,
    pub command: u8,
    attributes: Vec<(u16, &'a [u8])>,
    header: Hdr,
    /// The sender's port and user.
    pub port: u32,
    pub user: u32,
    /// Its answer was a dump, whose end stands for the acknowledgement.
    dumped: core::cell::Cell<bool>,
}

impl Request<'_> {
    /// Attribute `ty`'s bytes, if the request has it.
    #[must_use]
    pub fn attribute(&self, ty: u16) -> Option<&[u8]> {
        find(&self.attributes, ty)
    }

    /// The bytes of number `n` of the attributes `ty`, which a request may
    /// have many of.
    #[must_use]
    pub fn nth(&self, ty: u16, n: usize) -> Option<&[u8]> {
        let all = self.attributes.iter().filter(|a| a.0 == ty);
        all.map(|a| a.1).nth(n)
    }

    /// Attribute `ty` as a number, 0 if the request lacks it, as FreeBSD's
    /// parsers leave their structures.
    ///
    /// # Errors
    ///
    /// `EINVAL` if it is not four bytes (`nlattr_get_uint32`).
    pub fn number(&self, ty: u16) -> Result<u32, Errno> {
        match self.attribute(ty) {
            None => Ok(0),
            Some(b) if b.len() == 4 => Ok(rd32(b, 0)),
            Some(_) => Err(Errno::EINVAL),
        }
    }

    /// Attribute `ty` as a byte, 0 if the request lacks it.
    ///
    /// # Errors
    ///
    /// `EINVAL` if it is longer (`nlattr_get_uint8`).
    pub fn byte(&self, ty: u16) -> Result<u8, Errno> {
        match self.attribute(ty) {
            None => Ok(0),
            Some([b]) => Ok(*b),
            Some(_) => Err(Errno::EINVAL),
        }
    }

    /// Attribute `ty` as a name of at most `max` bytes with its end
    /// (`nlattr_get_chara`), empty if the request lacks it.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a longer one.
    pub fn name(&self, ty: u16, max: usize) -> Result<&[u8], Errno> {
        let b = self.attribute(ty).unwrap_or(&[]);
        let s = b.split(|&c| c == 0).next().unwrap_or(&[]);
        if s.len() < max {
            Ok(s)
        } else {
            Err(Errno::EINVAL)
        }
    }

    /// One of the replies that are its answer together, which
    /// [`Request::end`] ends.
    #[must_use]
    pub fn part(&self) -> Msg {
        let h = &self.header;
        let mut m = Msg::new(h.ty, h.flags | MULTI, h.seq, self.port);
        m.raw(&[self.command, 0, 0, 0]);
        m
    }

    /// `nlmsg_end_dump`: the end of such an answer.
    #[must_use]
    pub fn end(&self) -> Vec<u8> {
        self.dumped.set(true);
        let h = &self.header;
        let mut m = Msg::new(DONE, h.flags | MULTI, h.seq, self.port);
        m.raw(&0i32.to_ne_bytes());
        m.finish()
    }

    /// A reply to it (`nlmsg_reply` and the generic header), for its
    /// attributes and [`Msg::finish`].
    #[must_use]
    pub fn reply(&self) -> Msg {
        let h = &self.header;
        let mut m = Msg::new(h.ty, h.flags, h.seq, self.port);
        m.raw(&[self.command, 0, 0, 0]);
        m
    }
}

/// A family of requests (`struct genl_family`). Its commands all want
/// the one privilege [`Ctx::may_pf`] says the sender has.
pub trait Family: Send + Sync {
    fn name(&self) -> &'static str;
    fn version(&self) -> u32;
    fn commands(&self) -> &'static [Command];
    /// Answers `r`, a command of [`Family::commands`]: replies go on `out`.
    /// The acknowledgement is the caller's.
    ///
    /// # Errors
    ///
    /// What the acknowledgement says.
    fn request(&self, r: &Request<'_>, out: &mut Vec<u8>) -> Result<(), Errno>;
}

/// A family as it is listed: a count held is a request inside it, whoever
/// else holds the family.
pub(crate) struct Listed(pub(crate) Arc<dyn Family>);

/// The families by id, from [`FIRST`].
static FAMILIES: SpinLock<Vec<Option<Arc<Listed>>>> = SpinLock::new(Vec::new());

/// A family registered, until [`Registration::withdraw`].
#[must_use = "the family stays until it is withdrawn"]
#[derive(Debug)]
pub struct Registration {
    slot: usize,
}

/// Adds `family` (`genl_register_family` and `genl_register_cmds`).
///
/// # Errors
///
/// `EEXIST` if there is one of its name, `ENOSPC` with no id left.
pub fn register(family: Arc<dyn Family>) -> Result<Registration, Errno> {
    let mut all = FAMILIES.lock();
    if family.name() == "nlctrl" || all.iter().flatten().any(|f| f.0.name() == family.name()) {
        return Err(Errno::EEXIST);
    }
    let slot = match all.iter().position(Option::is_none) {
        Some(i) => i,
        None if all.len() + 1 < MAX => {
            all.push(None);
            all.len() - 1
        }
        None => return Err(Errno::ENOSPC),
    };
    all[slot] = Some(Arc::new(Listed(family)));
    Ok(Registration { slot })
}

impl Registration {
    /// Takes the family away (`genl_unregister_family`) and waits for the
    /// requests inside it, calling `pause` meanwhile: after it none is
    /// running, and none comes.
    pub fn withdraw(self, pause: &mut dyn FnMut()) {
        let listed = FAMILIES.lock().get_mut(self.slot).and_then(Option::take);
        if let Some(listed) = listed {
            while Arc::strong_count(&listed) > 1 {
                pause();
            }
        }
    }
}

/// Every family there is, with its id.
pub(crate) fn all() -> Vec<(u16, Arc<Listed>)> {
    let all = FAMILIES.lock();
    (FIRST..)
        .zip(all.iter())
        .filter_map(|(id, f)| f.clone().map(|f| (id, f)))
        .collect()
}

/// `genl_handle_message`'s part after the controller's: request `msg`, its
/// header `h`, for the family of its type. Whether the answer has its own
/// end.
pub(crate) fn handle(
    ctx: &Ctx,
    vnet: &Arc<Vnet>,
    h: &Hdr,
    msg: &[u8],
    out: &mut Vec<u8>,
) -> Result<bool, Errno> {
    let family = usize::from(h.ty)
        .checked_sub(usize::from(FIRST))
        .and_then(|i| FAMILIES.lock().get(i).cloned().flatten())
        .ok_or(Errno::EOPNOTSUPP)?;
    let command = msg[16];
    let family = &family.0;
    let known = family.commands().iter().find(|c| c.number == command);
    let secure = known.ok_or(Errno::EOPNOTSUPP)?.secure;
    if !ctx.may_pf || (secure > 0 && ctx.securelevel >= secure) {
        return Err(Errno::EPERM);
    }
    let r = Request {
        vnet,
        command,
        attributes: attrs(&msg[20..]),
        header: *h,
        port: ctx.port,
        user: ctx.uid,
        dumped: core::cell::Cell::new(false),
    };
    let answered = family.request(&r, out);
    answered.map(|()| r.dumped.get())
}
