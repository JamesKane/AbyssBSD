// SPDX-License-Identifier: BSD-2-Clause
//! The requests of `gif(4)`: a tunnel's ends, its routing table and options.
//! The interface is in [`inet::gif`].
//!
//! Behavior reference: sys/net/if_gif.c (`gif_ioctl`), sys/netinet/in_gif.c
//! (`in_gif_ioctl`), sys/netinet6/in6_gif.c (`in6_gif_ioctl`),
//! sys/netinet6/scope6.c (`sa6_embedscope`).

use core::sync::atomic::Ordering;

use abi::errno::Errno;
use abi::inet::{AF_INET, AF_INET6};
use abi::net::{IFNAMSIZ, sio};
use inet::gif::{self, Ends};
use inet::jailnet::Af;
use net::Family;
use net::addr::{from_v4, sockaddr_in, sockaddr_in6, v4_of};
use net::ifnet::Net;

use super::curvnet;
use super::ioctl::ifp;
use crate::cred::Priv;
use crate::fs::priv_check;
use crate::uaccess;

/// `struct sockaddr_in`'s and `struct sockaddr_in6`'s sizes.
const SIN: usize = 16;
const SIN6: usize = 28;

/// `gif_clone_create` by the current thread, whose process's routing table
/// the packets outside go by.
pub(super) fn init() {
    net::clone::set_gif(|vnet, unit, ctx| {
        // Relaxed: a setting.
        let fib = crate::proc::Process::current().map_or(0, |p| p.fib.load(Ordering::Relaxed));
        Ok(gif::create(vnet, unit, ctx, fib))
    });
}

/// Whether the interface that `arg` names is a `gif`.
pub(super) fn is_one(arg: &[u8]) -> bool {
    let vn = curvnet();
    let n = vn.net.lock();
    ifp(&n, arg).is_ok_and(|i| gif::of(i).is_some())
}

/// The address of `family` at `at`, and its zone.
fn end(n: &Net, arg: &[u8], at: usize, family: Family) -> Result<([u8; 16], u16), Errno> {
    let (af, len) = match family {
        Family::Inet => (AF_INET, SIN),
        Family::Inet6 => (AF_INET6, SIN6),
    };
    let sa = arg.get(at..at + len).ok_or(Errno::EINVAL)?;
    if usize::from(sa[0]) != len || sa[1] != af {
        return Err(Errno::EINVAL);
    }
    if family == Family::Inet {
        return Ok((from_v4([sa[4], sa[5], sa[6], sa[7]]), 0));
    }
    let mut a = [0u8; 16];
    a.copy_from_slice(&sa[8..24]);
    let zone = u32::from_ne_bytes([sa[24], sa[25], sa[26], sa[27]]);
    if zone == 0 || !inet::in6::is_zoned(&a) {
        return Ok((a, 0));
    }
    let zone = u16::try_from(zone).map_err(|_| Errno::ENXIO)?;
    n.by_index(zone).ok_or(Errno::ENXIO)?;
    Ok((a, zone))
}

/// `in_gif_ioctl` and `in6_gif_ioctl` with `SIOCSIFPHYADDR`, of `family`.
fn set(n: &mut Net, arg: &[u8], family: Family) -> Result<(), Errno> {
    let len = match family {
        Family::Inet => SIN,
        Family::Inet6 => SIN6,
    };
    let index = ifp(n, arg)?.index;
    // `struct in_aliasreq` and `struct in6_aliasreq`.
    let (src, src_zone) = end(n, arg, IFNAMSIZ, family)?;
    let (dst, dst_zone) = end(n, arg, IFNAMSIZ + len, family)?;
    let ends = Ends {
        family,
        src,
        dst,
        src_zone,
        dst_zone,
    };
    gif::set(n, index, ends)
}

/// `gif_ioctl`.
pub(super) fn ioctl(req: u32, arg: &mut [u8]) -> Result<usize, Errno> {
    // `struct ifreq`: a name, and what is asked.
    const DATA: usize = IFNAMSIZ;
    let word = |arg: &[u8]| {
        let b = arg.get(DATA..DATA + 4).and_then(|b| b.try_into().ok());
        b.map(u32::from_ne_bytes).ok_or(Errno::EINVAL)
    };
    let ptr = |arg: &[u8]| {
        let b = arg.get(DATA..DATA + 8).and_then(|b| b.try_into().ok());
        b.map(u64::from_ne_bytes).ok_or(Errno::EINVAL)
    };
    match req {
        // `ifhwioctl`.
        sio::SIOCSIFPHYADDR | sio::SIOCSIFPHYADDR_IN6 | sio::SIOCDIFPHYADDR => {
            priv_check(Priv::NetHwioctl)?;
        }
        _ => {}
    }
    let vn = curvnet();
    let mut n = vn.net.lock();
    let index = {
        let i = ifp(&n, arg)?;
        gif::of(i).ok_or(Errno::EINVAL)?;
        i.index
    };
    let device = |n: &Net| -> Result<Ends, Errno> {
        let d = n.by_index(index).and_then(gif::of);
        d.and_then(gif::Device::ends).ok_or(Errno::EADDRNOTAVAIL)
    };
    match req {
        sio::SIOCSIFPHYADDR => set(&mut n, arg, Family::Inet)?,
        sio::SIOCSIFPHYADDR_IN6 => set(&mut n, arg, Family::Inet6)?,
        sio::SIOCDIFPHYADDR => gif::unset(&mut n, index)?,
        sio::SIOCGIFPSRCADDR
        | sio::SIOCGIFPDSTADDR
        | sio::SIOCGIFPSRCADDR_IN6
        | sio::SIOCGIFPDSTADDR_IN6 => {
            let family = match req {
                sio::SIOCGIFPSRCADDR | sio::SIOCGIFPDSTADDR => Family::Inet,
                _ => Family::Inet6,
            };
            let e = device(&n)?;
            if e.family != family {
                return Err(Errno::EADDRNOTAVAIL);
            }
            let (a, zone) = match req {
                sio::SIOCGIFPSRCADDR | sio::SIOCGIFPSRCADDR_IN6 => (e.src, e.src_zone),
                _ => (e.dst, e.dst_zone),
            };
            let (af, sa) = match family {
                Family::Inet => (Af::Inet, sockaddr_in(v4_of(&a), 0)),
                Family::Inet6 => (Af::Inet6, sockaddr_in6(&a, 0, u32::from(zone))),
            };
            let to = arg.get_mut(DATA..DATA + sa.len()).ok_or(Errno::EINVAL)?;
            // `prison_if`.
            let jail = crate::fs::inet::cred().jail;
            if jail.is_some_and(|j| !j.allows(af, &a)) {
                return Err(Errno::EADDRNOTAVAIL);
            }
            to.copy_from_slice(&sa);
        }
        sio::SIOCGTUNFIB => {
            let d = n.by_index(index).and_then(gif::of).ok_or(Errno::EINVAL)?;
            let to = arg.get_mut(DATA..DATA + 4).ok_or(Errno::EINVAL)?;
            to.copy_from_slice(&u32::from(d.tunnel_fib()).to_ne_bytes());
        }
        sio::SIOCSTUNFIB => {
            priv_check(Priv::NetGif)?;
            let d = n.by_index(index).and_then(gif::of).ok_or(Errno::EINVAL)?;
            d.set_tunnel_fib(&n, word(arg)?)?;
        }
        sio::GIFGOPTS => {
            let d = n.by_index(index).and_then(gif::of).ok_or(Errno::EINVAL)?;
            let o = d.options();
            // Memory of the user's may have to be read from a disk.
            drop(n);
            uaccess::copy_out(ptr(arg)?, &o.to_ne_bytes())?;
        }
        sio::GIFSOPTS => {
            priv_check(Priv::NetGif)?;
            drop(n);
            let mut b = [0u8; 4];
            uaccess::copy_in(&mut b, ptr(arg)?)?;
            let n = vn.net.lock();
            let d = n.by_index(index).and_then(gif::of).ok_or(Errno::ENXIO)?;
            d.set_options(&n, u32::from_ne_bytes(b))?;
        }
        _ => return Err(Errno::EINVAL),
    }
    Ok(0)
}
