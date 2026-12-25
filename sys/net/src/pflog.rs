// SPDX-License-Identifier: BSD-2-Clause
//! `pflog` interfaces: what the packet filter logs is read there with
//! `bpf(4)`. They take no packets and give none. There are such while
//! `pflog.ko` is loaded.
//!
//! Behavior reference: sys/netpfil/pf/if_pflog.c.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::net::{IFT_PFLOG, LINK_STATE_UNKNOWN, nd6_iff};
use mbuf::{NoBufs, Packet};
use sync::PreemptLock;

use crate::bpf::{Tap, Way};
use crate::ifnet::{Ifnet, NdInfo, PCP_NONE, Stats};
use crate::link::{Link, LinkRef};
use crate::{Family, Vnet, clone};

/// Its cloner's name.
pub(crate) const NAME: &str = "pflog";
/// `PFLOGMTU`: 32 KiB, `MHLEN` and `MLEN`.
const MTU: u32 = 32768 + 160 + 224;

/// Whether there are such interfaces.
static ATTACHED: AtomicBool = AtomicBool::new(false);

/// One that the filter can log to.
#[derive(Clone, Debug)]
struct Log {
    unit: i32,
    tap: Arc<Tap>,
    stats: Arc<Stats>,
}

/// Those of a VNET (`V_pflogifs`).
#[derive(Debug)]
pub struct Logs(PreemptLock<Vec<Log>>);

impl Logs {
    pub(crate) const fn new() -> Self {
        Self(PreemptLock::new(Vec::new()))
    }

    /// Number `unit`, if it is there and somebody reads it.
    fn reader(&self, unit: u8) -> Option<Log> {
        let all = self.0.lock();
        let l = all.iter().find(|l| l.unit == i32::from(unit))?;
        l.tap.peers().then(|| l.clone())
    }

    /// Whether somebody reads number `unit`.
    #[must_use]
    pub fn is_read(&self, unit: u8) -> bool {
        self.reader(unit).is_some()
    }

    /// Tells number `unit` of `m`, behind `head` (`struct pfloghdr`).
    pub fn tell(&self, unit: u8, head: &[u8], m: &Packet) {
        if let Some(l) = self.reader(unit) {
            l.stats.opackets.add(1);
            l.stats.obytes.add(m.len() as u64);
            l.tap.mtap2(head, m, Way::Out);
        }
    }

    pub(crate) fn remove(&self, unit: i32) {
        self.0.lock().retain(|l| l.unit != unit);
    }
}

struct Device;

impl Link for Device {
    /// `pflogoutput`.
    fn transmit(&self, _: &Arc<Vnet>, _: u16, _: Option<Family>, _: Packet) -> Result<(), NoBufs> {
        Ok(())
    }

    fn runs_while_up(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) fn is_attached() -> bool {
    ATTACHED.load(Ordering::Acquire)
}

/// `pflog_clone_create`, of a unit that is taken already.
pub(crate) fn create(vnet: &Arc<Vnet>, unit: i32, now: i64) -> String {
    let log = Log {
        unit,
        tap: Tap::pflog(),
        stats: Arc::new(Stats::default()),
    };
    let name = format!("{NAME}{unit}");
    let mut n = vnet.net.lock();
    let index = n.next_index();
    n.attach(Ifnet {
        index,
        name: name.clone(),
        dname: NAME,
        dunit: unit,
        home: vnet.id,
        fib: 0,
        flags: 0,
        mtu: MTU,
        metric: 0,
        ty: IFT_PFLOG,
        link_state: LINK_STATE_UNKNOWN,
        capabilities: 0,
        capenable: 0,
        hwassist: 0,
        nd6_flags: nd6_iff::PERFORMNUD | nd6_iff::IFDISABLED | nd6_iff::AUTO_LINKLOCAL,
        nd: NdInfo::DEFAULT,
        description: None,
        groups: alloc::vec![String::from(NAME)],
        addrs: Vec::new(),
        epoch: now,
        lastchange: (now, 0),
        stats: Arc::clone(&log.stats),
        lladdr: None,
        baudrate: 0,
        bpf: Some(Arc::clone(&log.tap)),
        pcount: 0,
        amcount: 0,
        trunk: None,
        lagg: None,
        maddrs: Vec::new(),
        pcp: PCP_NONE,
        bridge: None,
        hwaddr: None,
        link: LinkRef(Some(Arc::new(Device))),
    });
    drop(n);
    vnet.logs.0.lock().push(log);
    name
}

/// `vnet_pflog_init`: `pflog0`, which every VNET has.
pub fn first(vnet: &Arc<Vnet>, now: i64) {
    if let Ok(name) = clone::unit(vnet, NAME, Some(0)) {
        create(vnet, name, now);
    }
}

/// From now on there are such interfaces (`pflog.ko` is loaded).
pub fn attach(now: i64) {
    ATTACHED.store(true, Ordering::Release);
    for v in Vnet::all() {
        first(&v, now);
    }
}

/// There are none any more, and nobody logs to one.
pub fn detach() {
    ATTACHED.store(false, Ordering::Release);
    for v in Vnet::all() {
        let names: Vec<String> = {
            let n = v.net.lock();
            let ours = n.ifaces.iter().filter(|i| i.dname == NAME);
            ours.map(|i| i.name.clone()).collect()
        };
        for name in names {
            // One that is gone already is as good.
            let _: Result<_, Errno> = clone::remove(&v, name.as_bytes());
        }
    }
}
