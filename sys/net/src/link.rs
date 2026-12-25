// SPDX-License-Identifier: BSD-2-Clause
//! The device side of an interface: what sends its packets
//! (`if_transmit`), reports its media, and is destroyed with it. `lo` and
//! `epair` are software ones; drivers come with the net class (P7.3).
//!
//! Behavior reference: sys/net/if_var.h (`if_transmit`, `if_ioctl`),
//! sys/net/if_media.c, sys/net/if_ethersubr.c (`ether_gen_addr_byname`).

use alloc::sync::Arc;
use core::any::Any;

use mbuf::{NoBufs, Packet};

use crate::{Family, Vnet};

/// `IFM_*` words as `SIOCGIFMEDIA` returns them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Media {
    pub current: i32,
    pub active: i32,
    pub status: i32,
    /// The one supported word (`ifm_ulist`), these drivers having one.
    pub supported: i32,
}

/// `IFM_ETHER`, `IFM_AUTO`, `IFM_NONE`, the twisted-pair subtypes,
/// `IFM_FDX`, `IFM_HDX`, `IFM_AVALID`, `IFM_ACTIVE`.
pub mod ifm {
    pub const ETHER: i32 = 0x20;
    pub const AUTO: i32 = 0;
    pub const NONE: i32 = 2;
    pub const T10G: i32 = 26;
    pub const T10: i32 = 3;
    pub const TX100: i32 = 6;
    pub const T1000: i32 = 16;
    /// `IFM_X(37)` and `IFM_X(38)`: extended subtypes, bits above the
    /// five of `IFM_TMASK` shifted into `IFM_ETH_XTYPE`.
    pub const T2500: i32 = 0x805;
    pub const T5000: i32 = 0x806;
    pub const FDX: i32 = 0x0010_0000;
    pub const HDX: i32 = 0x0020_0000;
    pub const AVALID: i32 = 0x1;
    pub const ACTIVE: i32 = 0x2;
}

impl Media {
    /// Whether it is an Ethernet link that goes both ways at once.
    pub(crate) const fn is_full_duplex_ether(&self) -> bool {
        // `IFM_NMASK`.
        self.active & 0xe0 == ifm::ETHER && self.active & ifm::FDX != 0
    }

    /// `ifmedia_baudrate`; 0 for one that is not known.
    pub(crate) const fn baudrate(&self) -> u64 {
        // `IFM_TMASK` and `IFM_ETH_XTYPE`.
        1_000_000
            * match self.active & 0x781f {
                ifm::T10 => 10,
                ifm::TX100 => 100,
                ifm::T1000 => 1000,
                ifm::T2500 => 2500,
                ifm::T5000 => 5000,
                ifm::T10G => 10_000,
                _ => 0,
            }
    }
}

/// The address that a tunnel's packets come from, on this host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Near {
    pub family: Family,
    pub addr: crate::addr::In6,
    /// The zone of a link-local one, 0 for none.
    pub zone: u16,
}

/// [`Link::tunnel`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tunnel {
    /// Not one, or not one that depends on its address.
    No,
    /// One that has no ends yet.
    Unset,
    From(Near),
}

/// An interface's device.
pub trait Link: Send + Sync {
    /// Takes a packet out of interface `index` of `vnet` (`if_output`
    /// and `if_transmit`): a frame for an Ethernet device, or for a
    /// loopback one a packet of `family`.
    ///
    /// # Errors
    ///
    /// `NoBufs` when it cannot take it (a full queue, or an end down);
    /// the packet is dropped and counted.
    fn transmit(
        &self,
        vnet: &Arc<Vnet>,
        index: u16,
        family: Option<Family>,
        m: Packet,
    ) -> Result<(), NoBufs>;

    /// Its media, if it has any (`SIOCGIFMEDIA`).
    fn media(&self) -> Option<Media> {
        None
    }

    /// Its interface moved to `vnet` as interface `index` (`if_vmove`).
    fn moved(&self, _vnet: &Arc<Vnet>, _index: u16) {}

    /// Whether it runs (`IFF_DRV_RUNNING`) exactly while up, as a driver
    /// whose `if_init` starts it on `SIOCSIFFLAGS` does.
    fn runs_while_up(&self) -> bool {
        false
    }

    /// The physical link's state, if the device knows it: read when the
    /// interface comes up (`if_init`'s `if_link_state_change`).
    fn link_status(&self) -> Option<bool> {
        None
    }

    /// Its interface's flags changed (`SIOCSIFFLAGS` to the driver):
    /// promiscuous or all-multicast reception went on or off. Called
    /// under the interfaces' lock; a driver that must sleep to act defers.
    fn flags_changed(&self, _flags: u32) {}

    /// Its interface's link-layer multicast memberships changed
    /// (`SIOCADDMULTI` and `SIOCDELMULTI` to the driver): the whole list.
    /// Called under the interfaces' lock, as `flags_changed` is.
    fn multicast_changed(&self, _groups: &[[u8; 6]]) {}

    /// Its interface's enabled capabilities changed (`SIOCSIFCAP` to the
    /// driver, or a bridge taking a member's LRO away): the new
    /// `capenable`. Called under the interfaces' lock, as `flags_changed`
    /// is.
    fn caps_changed(&self, _capenable: u32) {}

    /// Whether a packet may go out now, checked before it is queued
    /// (`tunoutput`'s `EHOSTDOWN` while no one has the device open).
    ///
    /// # Errors
    ///
    /// Why it may not.
    fn ready(&self) -> Result<(), abi::errno::Errno> {
        Ok(())
    }

    /// Whether packet `m` of `family` may go out, for a tunnel, which has
    /// places to send only some to. One that may not is given to
    /// [`Link::transmit`] all the same, which tells its source, but its
    /// sender has the error too.
    ///
    /// # Errors
    ///
    /// Why it may not.
    fn admit(
        &self,
        _n: &crate::ifnet::Net,
        _index: u16,
        _family: Family,
        _m: &Packet,
    ) -> Result<(), abi::errno::Errno> {
        self.ready()
    }

    /// Whether [`Link::settle`] is to be called, and going up is left to it:
    /// `IFF_DRV_RUNNING` is the device's, and an address does not bring it up.
    fn settles(&self) -> bool {
        false
    }

    /// The near end of the tunnel that it is, if it runs
    /// (`IFF_DRV_RUNNING`) only while that is an address of this host.
    fn tunnel(&self) -> Tunnel {
        Tunnel::No
    }

    /// The least its interface's MTU may be, and the most.
    fn min_mtu(&self) -> u32 {
        0
    }

    fn max_mtu(&self) -> u32 {
        u32::MAX
    }

    /// Its interface's flags were set, or it moved: called with no lock held,
    /// one at a time in the system, some time after.
    fn settle(&self) {}

    /// Its interface is destroyed, and nothing sends by it any more. Called
    /// with no lock held.
    fn gone(&self) {}

    /// The status text `SIOCGIFSTATUS` returns, if the driver has one
    /// (`tunifioctl`'s "Opened by PID").
    fn status(&self) -> Option<alloc::string::String> {
        None
    }

    /// Its interface's counters (`if_get_counter`), which counted `own`.
    fn counters(&self, own: crate::ifnet::Counters) -> crate::ifnet::Counters {
        own
    }

    fn as_any(&self) -> &dyn Any;
}

/// An interface's device, if it has one.
#[derive(Clone, Default)]
pub struct LinkRef(pub Option<Arc<dyn Link>>);

impl core::fmt::Debug for LinkRef {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(if self.0.is_some() {
            "LinkRef(..)"
        } else {
            "LinkRef(None)"
        })
    }
}

/// The address `ether_gen_addr_byname` makes for `name`: in FreeBSD's
/// generated range, from the SHA-1 of `uuid-name-jail`; `None` (a random
/// address instead) while the host UUID is the default.
#[must_use]
pub fn gen_addr(uuid: &str, name: &str, jail: &str) -> Option<[u8; 6]> {
    if uuid == "00000000-0000-0000-0000-000000000000" {
        return None;
    }
    let mut h = crypto::sha1::Sha1::new();
    h.update(uuid.as_bytes());
    h.update(b"-");
    h.update(name.as_bytes());
    h.update(b"-");
    h.update(jail.as_bytes());
    let d = h.finish();
    Some([0x58, 0x9c, 0xfc, 0x10, d[0], d[1]])
}

/// A random unicast, locally administered address (`ether_gen_addr`'s
/// fallback).
#[must_use]
pub fn random_addr(mut r: [u8; 6]) -> [u8; 6] {
    r[0] &= 0xfe;
    r[0] |= 0x02;
    r
}
