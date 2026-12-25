// SPDX-License-Identifier: BSD-2-Clause
//! Interfaces and the control plane (docs/net/networking.md §5, §10, §11):
//! VNETs, the interfaces in each with their addresses, the routes, and
//! the routing-socket and netlink messages that describe them.
//!
//! Every piece of network state lives in a [`Vnet`]; code reaches it
//! through the VNET of the socket, thread, or interface at hand, never a
//! global. The system's own is [`vnet0`]; a VNET jail has its own.
//!
//! Behavior reference: sys/net/vnet.c, sys/net/if.c, sys/net/if_loop.c.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod addr;
pub mod announce;
pub mod arp;
pub mod bpf;
pub mod bridge;
mod bridge_filter;
#[cfg(test)]
mod bridge_tests;
pub mod clone;
pub mod defer;
pub mod ether;
pub mod genl;
pub mod ifnet;
mod jobs;
mod lacp;
#[cfg(test)]
mod lacp_tests;
pub mod lagg;
#[cfg(test)]
mod lagg_tests;
pub mod link;
#[cfg(test)]
mod link_tests;
pub mod lltable;
pub mod lro;
#[cfg(test)]
mod lro_tests;
pub mod netif;
pub mod netisr;
pub mod netlink;
pub mod output;
pub mod pfil;
pub mod pflog;
pub mod rtmsg;
pub mod rtsock;
mod stp;
#[cfg(test)]
mod stp_tests;
#[cfg(test)]
mod tests;
pub mod tuntap;
pub mod view;
pub mod vlan;
#[cfg(test)]
mod vlan_tests;
mod vnet;

pub use vnet::{Vnet, vnet0};

use core::sync::atomic::{AtomicU32, Ordering};

use abi::inet::{AF_INET, AF_INET6};

/// `net.fibs` (`rt_numfibs`): the routing tables every VNET has, set once
/// at boot.
static NUMFIBS: AtomicU32 = AtomicU32::new(1);

/// `RT_MAXFIBS`.
pub const MAXFIBS: u32 = 65536;

/// The number of routing tables.
#[must_use]
pub fn numfibs() -> u32 {
    NUMFIBS.load(Ordering::Relaxed)
}

/// Sets `net.fibs` from the boot tunable (1 to `RT_MAXFIBS`).
pub fn set_numfibs(n: u32) {
    NUMFIBS.store(n.clamp(1, MAXFIBS), Ordering::Relaxed);
}

/// The uptime clock in seconds, for entries that age.
static UPTIME: sync::Once<fn() -> u64> = sync::Once::new();

/// Sets the uptime clock.
pub fn set_uptime(f: fn() -> u64) {
    let _ = UPTIME.set(f);
}

/// Seconds since boot (`time_uptime`).
#[must_use]
pub fn uptime() -> u64 {
    UPTIME.get().map_or(0, |f| f())
}

static CLOCK: sync::Once<fn() -> u64> = sync::Once::new();

/// Sets the clock of what a second is too long for.
pub fn set_clock(f: fn() -> u64) {
    let _ = CLOCK.set(f);
}

/// Nanoseconds since boot.
pub(crate) fn clock() -> u64 {
    CLOCK
        .get()
        .map_or_else(|| uptime() * 1_000_000_000, |f| f())
}

/// Whether more than so many quarters of the running thread's stack are used.
static STACK_USED: sync::Once<fn(usize) -> bool> = sync::Once::new();

/// Sets the test for a stack of which more than so many quarters are used.
pub fn set_stack_used(f: fn(usize) -> bool) {
    let _ = STACK_USED.set(f);
}

/// Whether what may go deep is to be left to the `netisr` thread. Any packet
/// that a system call sends is past this.
pub(crate) fn is_stack_low() -> bool {
    STACK_USED.get().is_some_and(|f| f(1))
}

/// Whether half of the stack is used: there is not room for a packet to go
/// into a tunnel, and out by another interface.
#[must_use]
pub fn is_stack_half() -> bool {
    STACK_USED.get().is_some_and(|f| f(2))
}

/// Whether the stack may end before what is under way does, which must then
/// be given up.
pub(crate) fn is_stack_ending() -> bool {
    STACK_USED.get().is_some_and(|f| f(3))
}

/// The time of day in seconds, for interfaces' attach times.
static REALTIME: sync::Once<fn() -> i64> = sync::Once::new();

/// Sets the time-of-day clock.
pub fn set_realtime(f: fn() -> i64) {
    let _ = REALTIME.set(f);
}

/// Seconds since the epoch (`time_second`).
#[must_use]
pub fn realtime() -> i64 {
    REALTIME.get().map_or(0, |f| f())
}

/// The kernel's log (`log(9)`): a priority and the message.
static LOG: sync::Once<fn(i32, &str)> = sync::Once::new();

/// Sets the log.
pub fn set_log(f: fn(i32, &str)) {
    let _ = LOG.set(f);
}

/// Logs `msg` at priority `pri`.
pub fn log(pri: i32, msg: &str) {
    if let Some(f) = LOG.get() {
        f(pri, msg);
    }
}

/// The kernel's console and message buffer (`if_printf`): a whole line.
static PRINT: sync::Once<fn(&str)> = sync::Once::new();

/// Sets where [`print`] writes.
pub fn set_print(f: fn(&str)) {
    let _ = PRINT.set(f);
}

/// Prints the line `msg`.
pub(crate) fn print(msg: &str) {
    if let Some(f) = PRINT.get() {
        f(msg);
    }
}

/// What IPv6 (in the protocols' crate) does for the interface layer,
/// under the interfaces' lock: neighbor discovery's resolution, and
/// what an address or interface coming and going sets off (DAD, the
/// multicast groups an address joins, its ND state).
#[derive(Clone, Copy, Debug)]
pub struct In6Hooks {
    /// `nd6_resolve` for a unicast next hop on an interface: the
    /// neighbor's address, or the packet held while it is solicited
    /// (taken from the slot).
    pub resolve: fn(
        &mut ifnet::Net,
        u16,
        &addr::In6,
        &mut Option<mbuf::Packet>,
    ) -> Result<arp::Resolved, abi::errno::Errno>,
    /// `in6_broadcast_ifa`: an address was added to an interface (new if
    /// the flag says so), with `ifnet::ifa6_update` flags.
    pub ifa_added: fn(&mut ifnet::Net, u16, &addr::In6, bool, u32),
    /// `in6_purgeaddr`: an address left an interface.
    pub ifa_removed: fn(&mut ifnet::Net, u16, &ifnet::Ifaddr),
    /// `in6_if_up`: an interface came up.
    pub if_up: fn(&mut ifnet::Net, u16),
    /// `in6_ifdetach`: an interface is leaving the VNET.
    pub if_detach: fn(&mut ifnet::Net, u16),
    /// `nd6_lle_event`: a published (proxy) entry for an address came
    /// (true) or went, whose solicited-node group the interface joins or
    /// leaves.
    pub proxy: fn(&mut ifnet::Net, u16, &addr::In6, bool),
    /// Sends a message that was made under the lock (`ifnet::Net::later6`),
    /// after it was let go: the one hook called without it.
    pub send: fn(&alloc::sync::Arc<vnet::Vnet>, ifnet::Later6),
    /// `get_rand_ifid`: an interface identifier made from the host's name.
    pub host_ifid: fn() -> [u8; 8],
}

static IN6: sync::Once<In6Hooks> = sync::Once::new();

/// Sets IPv6's hooks.
pub fn set_in6_hooks(h: In6Hooks) {
    let _ = IN6.set(h);
}

/// IPv6's hooks, once set.
#[must_use]
pub fn in6_hooks() -> Option<&'static In6Hooks> {
    IN6.get()
}

/// Registers the link layer's protocols with `netisr`: Ethernet input,
/// and ARP behind it.
pub fn init() {
    netisr::register(netisr::Proto::Ether, ether::input);
    netisr::register(netisr::Proto::Arp, arp::input);
}

/// An address family the network layer carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    Inet,
    Inet6,
}

impl Family {
    /// Its `AF_*`.
    #[must_use]
    pub const fn af(self) -> u8 {
        match self {
            Self::Inet => AF_INET,
            Self::Inet6 => AF_INET6,
        }
    }

    /// The family of `AF_*` `af`.
    #[must_use]
    pub const fn from_af(af: u8) -> Option<Self> {
        match af {
            AF_INET => Some(Self::Inet),
            AF_INET6 => Some(Self::Inet6),
            _ => None,
        }
    }
}
