// SPDX-License-Identifier: BSD-2-Clause
//! `SO_REUSEPORT_LB`: sockets with the option that are bound to one address and port make a
//! group, and what comes for that address goes to the member that the sender's address and
//! port pick, so one sender's packets always reach the same one while the group stays as it is.
//!
//! A socket joins as it is bound, by the option as it is then, and leaves when it connects or
//! goes. A TCP socket is picked only once it listens.
//!
//! Behavior reference: sys/netinet/in_pcb.c (`in_pcbinslbgrouphash`, `in_pcbremlbgrouphash`,
//! `in_pcblisten`, `in_pcblbgroup_numa`, `in_pcblookup_lbgroup`), sys/netinet6/in6_pcb.c
//! (`in6_pcblookup_lbgroup`), sys/netinet/in_pcb_var.h.

use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::addr::{In6, is_unspecified};
use crate::jailnet::{Af, JailNet};

/// The most sockets of one group (`INPCBLBGROUP_SIZMAX`).
const MOST: usize = 256;

/// What the members of a group have in common.
#[derive(Clone, Debug)]
pub(crate) struct Key {
    /// The creators' jail, `None` for the host (`cr_prison`).
    pub(crate) prison: Option<i32>,
    /// That jail's address policy.
    pub(crate) jail: Option<Arc<JailNet>>,
    /// `inp_vflag`.
    pub(crate) vflag: u8,
    pub(crate) laddr: In6,
    pub(crate) zone: u32,
    /// `il_numa_domain` (`TCP_REUSPORT_LB_NUMA`); `None` is `M_NODOM`.
    pub(crate) domain: Option<u8>,
}

impl Key {
    fn same(&self, o: &Self) -> bool {
        self.prison == o.prison
            && self.vflag == o.vflag
            && self.laddr == o.laddr
            && self.zone == o.zone
            && self.domain == o.domain
    }
}

/// One group (`struct inpcblbgroup`), its members by PCB id.
#[derive(Debug)]
struct Group {
    key: Key,
    /// Those that are picked (`il_inp`).
    active: Vec<u64>,
    /// TCP sockets that do not listen yet (`il_pending`).
    pending: Vec<u64>,
}

/// The groups of one VNET and port, newest first.
#[derive(Debug, Default)]
pub(crate) struct Groups(Vec<Group>);

impl Groups {
    /// `in_pcbinslbgrouphash`: whether `id` joined; a full group takes no more.
    pub(crate) fn join(&mut self, key: Key, id: u64, active: bool) -> bool {
        let at = self.0.iter().position(|g| g.key.same(&key));
        let at = at.unwrap_or_else(|| {
            self.0.insert(
                0,
                Group {
                    key,
                    active: Vec::new(),
                    pending: Vec::new(),
                },
            );
            0
        });
        let g = &mut self.0[at];
        if g.active.len() + g.pending.len() >= MOST {
            return false;
        }
        if active {
            g.active.push(id);
        } else {
            g.pending.push(id);
        }
        true
    }

    /// `in_pcbremlbgrouphash`: `id` leaves, and an empty group goes. Whether it was active, if
    /// it was there.
    pub(crate) fn leave(&mut self, id: u64) -> Option<bool> {
        for (n, g) in self.0.iter_mut().enumerate() {
            let was = if let Some(i) = g.active.iter().position(|&x| x == id) {
                // The last takes its place, as FreeBSD's does.
                g.active.swap_remove(i);
                true
            } else if let Some(i) = g.pending.iter().position(|&x| x == id) {
                g.pending.swap_remove(i);
                false
            } else {
                continue;
            };
            if g.active.is_empty() && g.pending.is_empty() {
                self.0.remove(n);
            }
            return Some(was);
        }
        None
    }

    /// `in_pcblisten`: `id`, which waited for it, is picked from now on.
    pub(crate) fn listens(&mut self, id: u64) {
        for g in &mut self.0 {
            if let Some(i) = g.pending.iter().position(|&x| x == id) {
                g.pending.swap_remove(i);
                g.active.push(id);
                return;
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The members, for the tests' checks.
    #[cfg(test)]
    pub(crate) fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.0
            .iter()
            .flat_map(|g| g.active.iter().chain(&g.pending).copied())
    }

    /// `in_pcblookup_lbgroup`, `in6_pcblookup_lbgroup`: the member that `hash` picks of the
    /// group for `laddr`. A jail's group comes first, and only for its jail's addresses; then
    /// one bound to the address, then one bound to the wildcard. `None` too if none of that
    /// group listens.
    pub(crate) fn pick(
        &self,
        af: Af,
        vflag: u8,
        laddr: &In6,
        hash: impl FnOnce() -> u32,
    ) -> Option<u64> {
        let (mut jail_exact, mut jail_wild, mut exact, mut wild) = (None, None, None, None);
        for g in self.0.iter().filter(|g| g.key.vflag & vflag != 0) {
            let jail = g.key.jail.as_ref().filter(|j| j.restricted(af));
            if jail.is_some_and(|j| !j.allows(af, laddr)) {
                continue;
            }
            // Nothing here knows a packet's memory domain, which any group suits then.
            if g.key.laddr == *laddr {
                if jail.is_some() {
                    jail_exact = Some(g);
                    break;
                }
                exact = Some(g);
            } else if is_unspecified(&g.key.laddr)
                || af == Af::Inet && crate::addr::v4_of(&g.key.laddr) == [0; 4]
            {
                if jail.is_some() {
                    jail_wild = Some(g);
                } else {
                    wild = Some(g);
                }
            }
        }
        let g = jail_exact.or(jail_wild).or(exact).or(wild)?;
        let n = u32::try_from(g.active.len()).ok().filter(|&n| n != 0)?;
        g.active.get((hash() % n) as usize).copied()
    }
}
