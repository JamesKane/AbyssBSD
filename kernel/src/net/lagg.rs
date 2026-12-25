// SPDX-License-Identifier: BSD-2-Clause
//! The requests of `lagg(4)`: its protocol, ports and options. The interface
//! is in [`net::lagg`].
//!
//! Behavior reference: sys/net/if_lagg.c (`lagg_ioctl`, `lagg_port_ioctl`,
//! `lagg_clone_create`).

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use abi::lagg::{Iflaggparam, LaggReqall, LaggReqflags, LaggReqopts, LaggReqport, TYPE_ETHERNET};
use abi::net::{IFNAMSIZ, sio};
use net::ifnet::Net;
use net::lagg::{Lagg, Port, PortInfo, Proto};

use super::curvnet;
use super::ioctl::{ifp, name_of};
use crate::cred::Priv;
use crate::fs::priv_check;
use crate::uaccess::{self, Plain, bytes_of, bytes_of_mut};

/// The request in `arg`.
fn read<T: Plain + Default>(arg: &[u8]) -> Result<T, Errno> {
    let mut v = T::default();
    let b = bytes_of_mut(&mut v);
    b.copy_from_slice(arg.get(..b.len()).ok_or(Errno::EINVAL)?);
    Ok(v)
}

fn write<T: Plain>(arg: &mut [u8], v: &T) -> Result<(), Errno> {
    let b = bytes_of(v);
    let to = arg.get_mut(..b.len()).ok_or(Errno::EINVAL)?;
    to.copy_from_slice(b);
    Ok(())
}

fn put_name(to: &mut [u8; IFNAMSIZ], name: &[u8]) {
    let n = name.len().min(IFNAMSIZ - 1);
    to.fill(0);
    to[..n].copy_from_slice(&name[..n]);
}

fn reqport(lagg: &[u8], i: &PortInfo) -> LaggReqport {
    let mut r = LaggReqport {
        rp_flags: i.flags,
        rp_psc: i.lacp,
        ..LaggReqport::default()
    };
    put_name(&mut r.rp_ifname, lagg);
    put_name(&mut r.rp_portname, i.name.as_bytes());
    r
}

/// What a new `lagg` is given: its type, of which there is one.
pub(super) fn check_params(ptr: u64) -> Result<(), Errno> {
    let mut p = Iflaggparam::default();
    uaccess::copy_in(bytes_of_mut(&mut p), ptr)?;
    if p.lagg_type != TYPE_ETHERNET {
        return Err(Errno::EINVAL);
    }
    Ok(())
}

/// The port that interface `name` is; its index either way.
fn port(n: &Net, name: &[u8; IFNAMSIZ]) -> Result<(u16, Option<Arc<Port>>), Errno> {
    let i = n.by_name(name_of(name)).filter(|_| name[0] != 0);
    let i = i.ok_or(Errno::EINVAL)?;
    Ok((i.index, i.lagg.clone()))
}

/// `SIOCGLAGGPORT` of a port itself (`lagg_port_ioctl`).
fn of_port(p: &Port, arg: &mut [u8]) -> Result<usize, Errno> {
    let r: LaggReqport = read(arg)?;
    if name_of(&r.rp_portname) != name_of(arg) {
        return Err(Errno::EINVAL);
    }
    let l = p.lagg().ok_or(Errno::ENOENT)?;
    let i = l.port_info(p).ok_or(Errno::ENOENT)?;
    let name = l.name().ok_or(Errno::ENOENT)?;
    write(arg, &reqport(name.as_bytes(), &i))?;
    Ok(0)
}

/// `lagg_ioctl`; `EINVAL` from another interface.
pub(super) fn ioctl(req: u32, arg: &mut [u8]) -> Result<usize, Errno> {
    let vn = curvnet();
    let (index, link, on) = {
        let n = vn.net.lock();
        let i = ifp(&n, arg)?;
        (i.index, i.link.0.clone(), i.lagg.clone())
    };
    let l = link.as_ref().and_then(|l| l.as_any().downcast_ref());
    let l: &Lagg = match (l, on) {
        (Some(l), _) => l,
        (None, Some(p)) if req == sio::SIOCGLAGGPORT => return of_port(&p, arg),
        _ => return Err(Errno::EINVAL),
    };
    match req {
        sio::SIOCGLAGG => {
            let mut r: LaggReqall = read(arg)?;
            let ports: Vec<LaggReqport> = l
                .port_infos()
                .iter()
                .map(|i| reqport(name_of(arg), i))
                .collect();
            let room = usize::try_from(r.ra_size).unwrap_or(usize::MAX) / size_of::<LaggReqport>();
            let ports = &ports[..ports.len().min(room)];
            r.ra_proto = l.proto().number();
            r.ra_psc = l.lacp_info();
            r.ra_ports = i32::try_from(ports.len()).unwrap_or(0);
            r.ra_size = size_of_val(ports) as u64;
            let mut out = Vec::with_capacity(size_of_val(ports));
            for p in ports {
                out.extend_from_slice(bytes_of(p));
            }
            uaccess::copy_out(r.ra_port, &out)?;
            write(arg, &r)?;
        }
        sio::SIOCGLAGGOPTS => {
            let mut r: LaggReqopts = read(arg)?;
            let o = l.options();
            r.ro_opts = o.opts;
            r.ro_active = o.active;
            r.ro_flapping = o.flapping;
            r.ro_flowid_shift = o.flowid_shift;
            r.ro_bkt = o.stride;
            write(arg, &r)?;
        }
        sio::SIOCGLAGGFLAGS => {
            let mut r: LaggReqflags = read(arg)?;
            r.rf_flags = l.layers();
            write(arg, &r)?;
        }
        sio::SIOCGLAGGPORT => {
            let r: LaggReqport = read(arg)?;
            let (_, p) = port(&vn.net.lock(), &r.rp_portname)?;
            let i = p.and_then(|p| l.port_info(&p)).ok_or(Errno::ENOENT)?;
            let r = reqport(name_of(arg), &i);
            write(arg, &r)?;
        }
        _ => {
            priv_check(Priv::NetLagg)?;
            change(l, index, req, arg)?;
        }
    }
    Ok(0)
}

fn change(l: &Lagg, index: u16, req: u32, arg: &[u8]) -> Result<(), Errno> {
    let vn = curvnet();
    match req {
        sio::SIOCSLAGG => {
            let r: LaggReqall = read(arg)?;
            l.set_proto(Proto::from_number(r.ra_proto)?);
            Ok(())
        }
        sio::SIOCSLAGGOPTS => {
            let r: LaggReqopts = read(arg)?;
            l.set_option(r.ro_opts, r.ro_flowid_shift, r.ro_bkt)
        }
        sio::SIOCSLAGGHASH => l.set_layers(read::<LaggReqflags>(arg)?.rf_flags),
        sio::SIOCSLAGGPORT => {
            let r: LaggReqport = read(arg)?;
            let mut n = vn.net.lock();
            let (p, _) = port(&n, &r.rp_portname)?;
            net::lagg::add(&mut n, index, p)
        }
        sio::SIOCSLAGGDELPORT => {
            let r: LaggReqport = read(arg)?;
            let (_, p) = port(&vn.net.lock(), &r.rp_portname)?;
            l.remove(&p.ok_or(Errno::ENOENT)?)
        }
        _ => Err(Errno::EINVAL),
    }
}
