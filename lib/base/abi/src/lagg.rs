// SPDX-License-Identifier: BSD-2-Clause
//! `lagg`'s requests (`net/if_lagg.h`); their numbers are in
//! [`crate::net::sio`].

use crate::layout::{Arches, ConstValue};
use crate::net::{IFNAMSIZ, sio};

plain::plain! {
    /// `struct iflaggparam`: what `SIOCIFCREATE2` is given.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Iflaggparam {
        pub lagg_type: u8,
        pub reserved_8: [u8; 3],
        pub reserved_32: [u32; 3],
    }
}

plain::plain! {
    /// `struct lacp_opreq`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct LacpOpreq {
        pub actor_prio: u16,
        pub actor_mac: [u8; 6],
        pub actor_key: u16,
        pub actor_portprio: u16,
        pub actor_portno: u16,
        pub actor_state: u8,
        pub _pad0: u8,
        pub partner_prio: u16,
        pub partner_mac: [u8; 6],
        pub partner_key: u16,
        pub partner_portprio: u16,
        pub partner_portno: u16,
        pub partner_state: u8,
        pub _pad1: u8,
    }
}

plain::plain! {
    /// `struct lagg_reqport`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct LaggReqport {
        pub rp_ifname: [u8; IFNAMSIZ],
        pub rp_portname: [u8; IFNAMSIZ],
        pub rp_prio: u32,
        pub rp_flags: u32,
        pub rp_psc: LacpOpreq,
    }
}

plain::plain! {
    /// `struct lagg_reqall`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct LaggReqall {
        pub ra_ifname: [u8; IFNAMSIZ],
        pub ra_proto: u32,
        pub _pad0: u32,
        pub ra_size: u64,
        pub ra_port: u64,
        pub ra_ports: i32,
        pub ra_psc: LacpOpreq,
        pub _pad1: u32,
    }
}

plain::plain! {
    /// `struct lagg_reqflags`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct LaggReqflags {
        pub rf_ifname: [u8; IFNAMSIZ],
        pub rf_flags: u32,
    }
}

plain::plain! {
    /// `struct lagg_reqopts`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct LaggReqopts {
        pub ro_ifname: [u8; IFNAMSIZ],
        pub ro_opts: i32,
        pub ro_count: u32,
        pub ro_active: u32,
        pub ro_flapping: u32,
        pub ro_flowid_shift: i32,
        pub ro_bkt: u32,
    }
}

/// `LAGG_TYPE_*`.
pub const TYPE_ETHERNET: u8 = 0;

/// `lagg_proto`.
pub mod proto {
    pub const NONE: u32 = 0;
    pub const ROUNDROBIN: u32 = 1;
    pub const FAILOVER: u32 = 2;
    pub const LOADBALANCE: u32 = 3;
    pub const LACP: u32 = 4;
    pub const BROADCAST: u32 = 5;
}

/// `LAGG_F_HASH*`.
pub mod hash {
    pub const L2: u32 = 1;
    pub const L3: u32 = 2;
    pub const L4: u32 = 4;
    pub const MASK: u32 = 7;
}

/// `LAGG_PORT_*`.
pub mod flag {
    pub const MASTER: u32 = 1;
    pub const ACTIVE: u32 = 4;
    pub const COLLECTING: u32 = 8;
    pub const DISTRIBUTING: u32 = 0x10;
}

/// `LAGG_OPT_*`.
pub mod opt {
    pub const USE_FLOWID: i32 = 1;
    pub const FLOWIDSHIFT: i32 = 2;
    pub const USE_NUMA: i32 = 4;
    pub const LACP_STRICT: i32 = 0x10;
    pub const LACP_TXTEST: i32 = 0x20;
    pub const LACP_RXTEST: i32 = 0x40;
    pub const LACP_FAST_TIMO: i32 = 0x80;
    pub const RR_LIMIT: i32 = 0x100;
}

pub(crate) const CONSTANTS: &[ConstValue] = &[
    c("LAGG_TYPE_ETHERNET", TYPE_ETHERNET as i64),
    c("LAGG_PROTO_NONE", proto::NONE as i64),
    c("LAGG_PROTO_ROUNDROBIN", proto::ROUNDROBIN as i64),
    c("LAGG_PROTO_FAILOVER", proto::FAILOVER as i64),
    c("LAGG_PROTO_LOADBALANCE", proto::LOADBALANCE as i64),
    c("LAGG_PROTO_LACP", proto::LACP as i64),
    c("LAGG_PROTO_BROADCAST", proto::BROADCAST as i64),
    c("LAGG_F_HASHL2", hash::L2 as i64),
    c("LAGG_F_HASHL3", hash::L3 as i64),
    c("LAGG_F_HASHL4", hash::L4 as i64),
    c("LAGG_F_HASHMASK", hash::MASK as i64),
    c("LAGG_PORT_MASTER", flag::MASTER as i64),
    c("LAGG_PORT_ACTIVE", flag::ACTIVE as i64),
    c("LAGG_PORT_COLLECTING", flag::COLLECTING as i64),
    c("LAGG_PORT_DISTRIBUTING", flag::DISTRIBUTING as i64),
    c("LAGG_OPT_USE_FLOWID", opt::USE_FLOWID as i64),
    c("LAGG_OPT_FLOWIDSHIFT", opt::FLOWIDSHIFT as i64),
    c("LAGG_OPT_USE_NUMA", opt::USE_NUMA as i64),
    c("LAGG_OPT_LACP_STRICT", opt::LACP_STRICT as i64),
    c("LAGG_OPT_LACP_TXTEST", opt::LACP_TXTEST as i64),
    c("LAGG_OPT_LACP_RXTEST", opt::LACP_RXTEST as i64),
    c("LAGG_OPT_LACP_FAST_TIMO", opt::LACP_FAST_TIMO as i64),
    c("LAGG_OPT_RR_LIMIT", opt::RR_LIMIT as i64),
    c("SIOCGLAGGPORT", sio::SIOCGLAGGPORT as i64),
    c("SIOCSLAGGPORT", sio::SIOCSLAGGPORT as i64),
    c("SIOCSLAGGDELPORT", sio::SIOCSLAGGDELPORT as i64),
    c("SIOCGLAGG", sio::SIOCGLAGG as i64),
    c("SIOCSLAGG", sio::SIOCSLAGG as i64),
    c("SIOCGLAGGFLAGS", sio::SIOCGLAGGFLAGS as i64),
    c("SIOCSLAGGHASH", sio::SIOCSLAGGHASH as i64),
    c("SIOCGLAGGOPTS", sio::SIOCGLAGGOPTS as i64),
    c("SIOCSLAGGOPTS", sio::SIOCSLAGGOPTS as i64),
];

const fn c(c_name: &'static str, value: i64) -> ConstValue {
    ConstValue {
        c_name,
        header: "net/if_lagg.h",
        value,
        arches: Arches::All,
    }
}
