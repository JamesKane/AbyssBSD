// SPDX-License-Identifier: BSD-2-Clause
//! `tsensN`: a controller's sysctls and its watch.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, MmioGrant, StartCx, StopCx, StopReason,
};
use regs::Bytes;
use sched::{Sleepable, Thread, WaitQueue};
use sync::SpinLock;
use sysctl::{NodeId, Number, Tree};

use crate::hw::{self, Alarm, Watch};

/// How often the sensors are looked at.
const WATCH_NS: u64 = 1_000_000_000;
const KIND_TEMP: u32 = ctltype::INT | ctlflag::RD | ctlflag::MPSAFE;

/// One sensor that is on.
#[derive(Clone, Copy, Debug)]
struct Sensor {
    n: usize,
    name: Option<&'static str>,
}

impl Sensor {
    fn name(&self) -> String {
        self.name
            .map_or_else(|| alloc::format!("sensor{}", self.n), String::from)
    }
}

/// A controller.
struct Controller {
    regs: MmioGrant<Bytes>,
    unit: u32,
    sensors: Vec<Sensor>,
    stopped: AtomicBool,
    wake: WaitQueue,
}

impl core::fmt::Debug for Controller {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Controller")
            .field("unit", &self.unit)
            .field("sensors", &self.sensors)
            .finish_non_exhaustive()
    }
}

impl Controller {
    fn temperature(&self, n: usize) -> Option<i32> {
        let mut again = false;
        hw::temperature(n, |at| {
            if core::mem::replace(&mut again, true) {
                bus::manager().delay_us(1);
            }
            self.regs.read32(at)
        })
    }

    /// The hottest of CPU `cpu`'s sensors here.
    fn cpu(&self, cpu: u32) -> Option<i32> {
        self.sensors
            .iter()
            .filter(|s| s.name.and_then(hw::cpu) == Some(cpu))
            .filter_map(|s| self.temperature(s.n))
            .max()
    }

    /// Looks at the sensors until the driver stops.
    fn watch(&self, s: &Sleepable) {
        let stopped = || self.stopped.load(Ordering::Acquire);
        let mut watch = Watch::default();
        while !stopped() {
            for sensor in &self.sensors {
                let t = self.temperature(sensor.n);
                if let Some(alarm) = watch.check(sensor.n, t) {
                    self.alarm(sensor, t.unwrap_or(hw::CRITICAL), alarm);
                }
            }
            bus::manager().wait_timeout(s, &self.wake, &mut || stopped(), WATCH_NS);
        }
    }

    fn alarm(&self, sensor: &Sensor, t: i32, alarm: Alarm) {
        let name = sensor.name();
        let celsius = (t - hw::ZERO_C_TO_K) / 10;
        let m = bus::manager();
        match alarm {
            Alarm::Warn => {
                m.log(format_args!(
                    "tsens{}: {name}: critical temperature: {celsius} C",
                    self.unit
                ));
                m.notify("tsens", "Thermal", &name, Some("notify=0xcc"));
            }
            Alarm::PowerOff => {
                m.log(format_args!(
                    "tsens{}: WARNING - {name} ({celsius} C) exceeds safe limits",
                    self.unit
                ));
                if let Some(svc) = acpi::service::service() {
                    svc.ops().critical_temperature();
                }
            }
        }
    }
}

/// The controllers that run, and the CPUs' nodes: a CPU's sensors are on more
/// than one controller.
struct Running {
    controllers: Vec<Arc<Controller>>,
    cpu_nodes: Vec<NodeId>,
}

static RUNNING: SpinLock<Running> = SpinLock::new(Running {
    controllers: Vec::new(),
    cpu_nodes: Vec::new(),
});

/// CPU `cpu`'s temperature: its hottest sensor's, of every controller.
fn cpu_temperature(cpu: u32) -> Option<i32> {
    let controllers = RUNNING.lock().controllers.clone();
    controllers.iter().filter_map(|c| c.cpu(cpu)).max()
}

/// Makes `dev.cpu.N.temperature` for the CPUs that have a sensor while a
/// controller with one runs, and takes them away after the last.
fn cpu_nodes(t: &mut Tree) {
    let (mut cpus, nodes) = {
        let mut r = RUNNING.lock();
        let cpus: Vec<u32> = r
            .controllers
            .iter()
            .flat_map(|c| c.sensors.iter())
            .filter_map(|s| s.name.and_then(hw::cpu))
            .collect();
        if cpus.is_empty() == r.cpu_nodes.is_empty() {
            return;
        }
        (cpus, core::mem::take(&mut r.cpu_nodes))
    };
    for n in nodes {
        t.remove(n);
    }
    cpus.sort_unstable();
    cpus.dedup();
    let mut added = Vec::new();
    for cpu in cpus {
        let Some(node) = bus::device_node(t, "cpu", cpu) else {
            continue;
        };
        added.extend(t.add_query(
            node,
            Number::Auto,
            "temperature",
            "Current temperature",
            KIND_TEMP,
            "IK",
            reading(move || cpu_temperature(cpu)),
        ));
    }
    RUNNING.lock().cpu_nodes = added;
}

/// A read-only deciKelvin leaf.
fn reading(f: impl Fn() -> Option<i32> + Send + Sync + 'static) -> sysctl::QueryFn {
    Arc::new(move |written, out| {
        if written.is_some() {
            return Err(Errno::EPERM);
        }
        out.extend_from_slice(&f().ok_or(Errno::ENXIO)?.to_ne_bytes());
        Ok(())
    })
}

/// `tsensN`.
#[derive(Debug)]
pub struct Tsens {
    controller: Arc<Controller>,
    watcher: SpinLock<Option<Arc<Thread>>>,
}

impl Driver for Tsens {
    const NAME: &'static str = "tsens";
    const IDS: Ids = Ids::Nexus(&["tsens"]);

    fn describe(_: &Ident) -> String {
        "Qualcomm TSENS temperature sensors".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let regs = cx.mmio_bytes(0)?;
        let config = cx.mmio_bytes(1)?;
        if regs.len() < hw::status(hw::SENSORS) || config.len() < hw::CTRL + 4 {
            return Err(AttachError::Device("register windows too small"));
        }
        let on = hw::enabled(config.read32(hw::CTRL));
        if on == 0 {
            return Err(AttachError::Device("the firmware left the sensors off"));
        }
        let base = regs.phys();
        let sensors = (0..hw::SENSORS)
            .filter(|n| on & (1 << n) != 0)
            .map(|n| Sensor {
                n,
                name: hw::name(base, n),
            })
            .collect();
        Ok(Self {
            controller: Arc::new(Controller {
                regs,
                unit: cx.unit(),
                sensors,
                stopped: AtomicBool::new(false),
                wake: WaitQueue::new(),
            }),
            watcher: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let s = cx.sleepable();
        let c = &self.controller;
        let m = bus::manager();
        m.log(format_args!("tsens{}: {} sensors", c.unit, c.sensors.len()));
        m.sysctl(s, &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, c.unit) else {
                return;
            };
            for sensor in &c.sensors {
                let (c, n) = (Arc::clone(c), sensor.n);
                let _ = t.add_query(
                    node,
                    Number::Auto,
                    &sensor.name(),
                    "Current temperature",
                    KIND_TEMP,
                    "IK",
                    reading(move || c.temperature(n)),
                );
            }
        });
        let watched = Arc::clone(c);
        let t = sched::Builder::new(&alloc::format!("tsens{}", c.unit))
            .priority(sched::Priority::KERNEL)
            .spawn(move |s| watched.watch(s))
            .map_err(|_| AttachError::NoMemory)?;
        *self.watcher.lock() = Some(t);
        RUNNING.lock().controllers.push(Arc::clone(c));
        // Once the CPUs have attached.
        bus::config_intrhook_oneshot(s, "tsens", |s| {
            bus::manager().sysctl(s, &mut cpu_nodes);
        });
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let s = cx.sleepable();
        let c = &self.controller;
        RUNNING.lock().controllers.retain(|r| !Arc::ptr_eq(r, c));
        bus::manager().sysctl(s, &mut cpu_nodes);
        c.stopped.store(true, Ordering::Release);
        c.wake.wake_all();
        let t = self.watcher.lock().take();
        if let Some(t) = t {
            t.join(s);
        }
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Tsens>();
