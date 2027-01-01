// SPDX-License-Identifier: BSD-2-Clause
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::vec::Vec;

use crate::regs::{self, INTERFACES, PIPES};
use crate::{Events, Io, Refusal, Shown, Timing, adopt, quiet_displayport};

/// Registers that keep what is written, and read 0 otherwise.
#[derive(Default)]
struct Fake {
    regs: RefCell<BTreeMap<u32, u32>>,
    writes: RefCell<Vec<(u32, u32)>>,
}

impl Fake {
    fn set(&self, at: u32, v: u32) {
        self.regs.borrow_mut().insert(at, v);
    }
}

impl Io for Fake {
    fn read(&self, at: u32) -> u32 {
        self.regs.borrow().get(&at).copied().unwrap_or(0)
    }

    fn write(&self, at: u32, v: u32) {
        self.writes.borrow_mut().push((at, v));
        self.set(at, v);
    }
}

/// The pipeline firmware leaves on the Radxa Dragon Q8B with a 1680 by 1050 monitor, as read
/// there on 2026-12-31: pipe VIG2, control path 2, interface 6, two pixels a clock.
fn firmware() -> Fake {
    let f = Fake::default();
    f.set(regs::MDSS_HW_VERSION, 0x8000_0000);
    f.set(regs::INTR_STATUS, 0x2_0400);
    let ctl = regs::ctl(2);
    f.set(ctl + 0x14, 0xF000_0000);
    f.set(ctl + regs::CTL_FLUSH, 0x2000_0000);
    f.set(ctl + regs::CTL_INTF_ACTIVE, 0x40);
    f.set(ctl + regs::CTL_FETCH_PIPE_ACTIVE, 0x4_0000);
    f.set(ctl + 0x134, 0x40);
    let p = PIPES[2].base;
    f.set(p + regs::SSPP_SRC_SIZE, 0x041A_0690);
    f.set(p + regs::SSPP_OUT_SIZE, 0x041A_0690);
    f.set(p + regs::SSPP_SRC0_ADDR, 0xC620_0000);
    f.set(p + regs::SSPP_SRC_YSTRIDE0, 0x1A40);
    f.set(p + regs::SSPP_SRC_FORMAT, 0x2_37FF);
    f.set(p + regs::SSPP_SRC_UNPACK_PATTERN, 0x0302_0001);
    f.set(p + regs::SSPP_SRC_OP_MODE, 0x8000_0000);
    let i = INTERFACES[6].base;
    f.set(i + regs::INTF_TIMING_ENGINE_EN, 1);
    f.set(i + 0x04, 0x80_0000);
    f.set(i + regs::INTF_HSYNC_CTL, 0x0460_0058);
    f.set(i + regs::INTF_VSYNC_PERIOD_F0, 0x12_9C60);
    f.set(i + 0x14, 0x1A40);
    f.set(i + 0x1C, 0xABB8);
    f.set(i + 0x24, 0x12_9C5F);
    f.set(i + 0x3C, 0x045F_0118);
    f.set(i + 0x234, 0x2);
    // The DisplayPort controller's: 2240 by 1089 in all, pulses of 176 and 6 (the first
    // low), 280 and 36 from their starts to the picture.
    let d = regs::DISPLAYPORT[2];
    f.set(d + 0x418, 0x7E90);
    f.set(d + regs::DP_TOTAL_HOR_VER, 0x0441_08C0);
    f.set(d + regs::DP_START_HOR_VER_FROM_SYNC, 0x0024_0118);
    f.set(d + regs::DP_HSYNC_VSYNC_WIDTH_POLARITY, 0x0006_80B0);
    f.set(d + regs::DP_ACTIVE_HOR_VER, 0x041A_0690);
    f
}

#[test]
fn the_firmwares_pipeline_is_read_back() {
    let f = firmware();
    let p = adopt(&f).expect("a pipeline");
    assert_eq!((p.ctl, p.interface), (2, 6));
    assert_eq!(p.pipe().name, "VIG2");
    assert_eq!(p.displayport(), Some(2));
    assert_eq!(
        p.timing,
        Timing {
            hdisplay: 1680,
            hsync_start: 1960,
            hsync_end: 2136,
            htotal: 2240,
            vdisplay: 1050,
            vsync_start: 1053,
            vsync_end: 1059,
            vtotal: 1089,
            hsync_low: true,
            vsync_low: false,
        }
    );
    assert_eq!(
        p.shown,
        Shown {
            addr: 0xC620_0000,
            stride: 6720
        }
    );
    // Reading it wrote nothing.
    assert!(f.writes.borrow().is_empty());
}

#[test]
fn what_the_driver_cannot_go_on_with_is_refused() {
    let dark = Fake::default();
    assert_eq!(adopt(&dark), Err(Refusal::Version(0)));
    dark.set(regs::MDSS_HW_VERSION, 0x8001_0000);
    assert_eq!(adopt(&dark), Err(Refusal::Dark));
    // A device that is gone.
    struct Gone;
    impl Io for Gone {
        fn read(&self, _: u32) -> u32 {
            u32::MAX
        }
        fn write(&self, _: u32, _: u32) {}
    }
    assert_eq!(adopt(&Gone), Err(Refusal::Version(u32::MAX)));

    let stopped = firmware();
    stopped.set(INTERFACES[6].base + regs::INTF_TIMING_ENGINE_EN, 0);
    assert_eq!(adopt(&stopped), Err(Refusal::Dark));

    let two = firmware();
    two.set(regs::ctl(2) + regs::CTL_INTF_ACTIVE, 0xC0);
    assert_eq!(adopt(&two), Err(Refusal::Shape(2)));
    let compressing = firmware();
    compressing.set(regs::ctl(2) + regs::CTL_DSC_ACTIVE, 1);
    assert_eq!(adopt(&compressing), Err(Refusal::Shape(2)));
    // A serial display interface: no DisplayPort controller says what its mode is.
    let serial = firmware();
    serial.set(regs::ctl(2) + regs::CTL_INTF_ACTIVE, 1 << 1);
    serial.set(INTERFACES[1].base + regs::INTF_TIMING_ENGINE_EN, 1);
    assert_eq!(adopt(&serial), Err(Refusal::Shape(2)));

    let none = firmware();
    none.set(regs::ctl(2) + regs::CTL_FETCH_PIPE_ACTIVE, 0);
    assert_eq!(adopt(&none), Err(Refusal::Pipes(0)));
    let second = firmware();
    second.set(regs::ctl(2) + regs::CTL_FETCH_PIPE_ACTIVE, 0x4_0001);
    assert_eq!(adopt(&second), Err(Refusal::Pipes(2)));

    let p = PIPES[2].base;
    let compressed = firmware();
    compressed.set(p + regs::SSPP_SRC_FORMAT, 0x0402_36FF);
    assert_eq!(adopt(&compressed), Err(Refusal::Format(0x0402_36FF)));
    let mirrored = firmware();
    mirrored.set(p + regs::SSPP_SRC_OP_MODE, 0x8000_0001);
    assert_eq!(adopt(&mirrored), Err(Refusal::Format(0x2_37FF)));

    let placed = firmware();
    placed.set(p + regs::SSPP_OUT_XY, 8);
    assert_eq!(adopt(&placed), Err(Refusal::Geometry));
    let narrow = firmware();
    narrow.set(p + regs::SSPP_SRC_YSTRIDE0, 6716);
    assert_eq!(adopt(&narrow), Err(Refusal::Geometry));

    // Counts that are no mode, or not the ones the interface runs.
    let d = regs::DISPLAYPORT[2];
    let zero = firmware();
    zero.set(d + regs::DP_ACTIVE_HOR_VER, 0);
    assert_eq!(adopt(&zero), Err(Refusal::Timing));
    let long = firmware();
    long.set(d + regs::DP_START_HOR_VER_FROM_SYNC, 36 << 16 | 600);
    assert_eq!(adopt(&long), Err(Refusal::Timing));
    let other = firmware();
    other.set(d + regs::DP_TOTAL_HOR_VER, 1125 << 16 | 2200);
    assert_eq!(adopt(&other), Err(Refusal::Timing));
}

#[test]
fn an_interface_of_one_pixel_a_clock_counts_whole_lines() {
    let f = firmware();
    let i = INTERFACES[6].base;
    f.set(i + regs::INTF_HSYNC_CTL, 2240 << 16 | 176);
    f.set(i + regs::INTF_VSYNC_PERIOD_F0, 2240 * 1089);
    assert_eq!(adopt(&f).map(|p| p.timing.htotal), Ok(2240));
}

#[test]
fn another_buffer_is_shown_by_three_writes() {
    let f = firmware();
    let p = adopt(&f).expect("a pipeline");
    // The second plane's stride is in the upper half, and stays.
    f.set(PIPES[2].base + regs::SSPP_SRC_YSTRIDE0, 0x1234_0000 | 6720);
    p.show(&f, 0x9000_0000, 6784);
    assert_eq!(
        *f.writes.borrow(),
        [
            (PIPES[2].base + regs::SSPP_SRC0_ADDR, 0x9000_0000),
            (PIPES[2].base + regs::SSPP_SRC_YSTRIDE0, 0x1234_0000 | 6784),
            (regs::ctl(2) + regs::CTL_FLUSH, 1 << 2),
        ]
    );
    assert!(p.pending(&f));
    // The hardware clears the bit when it has taken the buffer; another block's, which
    // firmware left set, says nothing of the pipe.
    f.set(regs::ctl(2) + regs::CTL_FLUSH, 0x2000_0000);
    assert!(!p.pending(&f));
    f.set(regs::ctl(2) + regs::CTL_FLUSH, u32::MAX);
    assert!(!p.pending(&f));
}

#[test]
fn the_interrupt_is_told_apart_and_acknowledged() {
    let f = firmware();
    let p = adopt(&f).expect("a pipeline");
    p.quiet(&f);
    p.frame_interrupt(&f, true);
    assert_eq!(f.read(regs::INTR_EN), 1 << 17);
    f.writes.borrow_mut().clear();
    // Nothing raised.
    assert_eq!(p.interrupt(&f), Events::default());
    // A frame on interface 6, and DisplayPort controller 2's own.
    f.set(regs::MDSS_INTR_STATUS, 1 | 1 << 14);
    f.set(regs::INTR_STATUS, 1 << 17 | 1 << 25);
    assert_eq!(
        p.interrupt(&f),
        Events {
            frame: true,
            underrun: false,
            others: 1 << 14
        }
    );
    assert_eq!(*f.writes.borrow(), [(regs::INTR_CLEAR, 1 << 17 | 1 << 25)]);
    p.frame_interrupt(&f, false);
    assert_eq!(f.read(regs::INTR_EN), 0);
}

#[test]
fn a_displayport_controllers_interrupts_are_acknowledged_and_turned_off() {
    let f = Fake::default();
    let base = regs::DISPLAYPORT[2];
    // Two causes raised, with their enable bits and another's.
    f.set(base + 0x20, 0b101_000_101 | 1 << 29);
    quiet_displayport(&f, 2);
    assert_eq!(f.read(base + 0x20), 0b010_000_010);
    assert_eq!(f.read(base + 0x24), 0);
    quiet_displayport(&f, 9);
}

/// A DisplayPort controller's side channel with a sink behind it: sixteen bytes of the sink's
/// own data, and a monitor whose identification is its offsets.
#[derive(Default)]
struct Sink {
    sent: RefCell<Vec<u8>>,
    reply: RefCell<Vec<u8>>,
    next: Cell<usize>,
    status: Cell<u32>,
    offset: Cell<u8>,
    /// Messages that went out, by their first byte and how the controller was told to send.
    went: RefCell<Vec<(u8, u32)>>,
    off: bool,
}

impl Io for Sink {
    fn read(&self, at: u32) -> u32 {
        let d = regs::DISPLAYPORT[2];
        if at == d + regs::DP_AUX_CTRL {
            u32::from(!self.off)
        } else if at == d + regs::DP_INTR_STATUS[0] {
            self.status.get()
        } else if at == d + regs::DP_AUX_DATA {
            // The first read after the pointer is set is stale; then the bytes, numbered from 0.
            let i = self.next.get();
            self.next.set(i + 1);
            let Some(i) = i.checked_sub(1) else {
                return 0x13_0301;
            };
            let b = self.reply.borrow().get(i).copied().unwrap_or(0);
            u32::try_from(i).unwrap() << 16 | u32::from(b) << 8 | 1
        } else {
            0
        }
    }

    fn write(&self, at: u32, v: u32) {
        let d = regs::DISPLAYPORT[2];
        if at == d + regs::DP_INTR_STATUS[0] {
            self.status.set(self.status.get() & !(v >> 1));
        } else if at == d + regs::DP_AUX_DATA {
            if v & regs::DP_AUX_DATA_READ != 0 {
                self.next.set(0);
                return;
            }
            if v & regs::DP_AUX_DATA_INDEX_WRITE != 0 {
                self.sent.borrow_mut().clear();
            }
            self.sent.borrow_mut().push(v.to_le_bytes()[1]);
        } else if at == d + regs::DP_AUX_TRANS_CTRL && v & regs::DP_AUX_TRANS_GO != 0 {
            let m = self.sent.borrow().clone();
            assert_eq!(v & 0xFF, u32::try_from(m.len()).unwrap() - 1);
            self.went.borrow_mut().push((m[0], v));
            let (request, address) = (m[0] >> 4, u32::from(m[1]) << 8 | u32::from(m[2]));
            let length = m[3] + 1;
            let mut reply = Vec::new();
            let mut status = regs::DP_AUX_NATIVE_DONE;
            // As the board: the I2C message that ends a transfer is not completed.
            if request & 0xC == 0 {
                status = regs::DP_AUX_WRONG_ADDRESS;
            }
            match request {
                // The sink's own data.
                9 if address < 16 => reply.extend((0..length).map(|i| 0xA0 + m[2] + i)),
                9 => status = regs::DP_AUX_REFUSED,
                // The monitor, at its I2C address alone.
                _ if address != 0x50 => status = regs::DP_AUX_REFUSED,
                4 if m.len() > 4 => self.offset.set(m[4]),
                1 | 5 => {
                    let from = self.offset.get();
                    reply.extend((0..length).map(|i| from.wrapping_add(i)));
                    self.offset.set(from.wrapping_add(length));
                }
                _ => {}
            }
            *self.reply.borrow_mut() = reply;
            self.status.set(status);
        }
    }
}

#[test]
fn the_side_channel_reads_the_sink_and_the_monitor() {
    use displayport::aux::{Aux, Error};
    let sink = Sink::default();
    let pause = |_| {};
    let channel = crate::aux::Aux {
        io: &sink,
        dp: 2,
        pause: &pause,
        last: Cell::new(0),
    };
    let aux = Aux(&channel);
    let mut own = [0u8; 16];
    assert_eq!(aux.read(0, &mut own), Ok(()));
    assert_eq!(own[0], 0xA0);
    assert_eq!(own[15], 0xAF);
    // A native read goes out as four bytes, at once.
    assert_eq!(sink.went.borrow()[0], (0x90, regs::DP_AUX_TRANS_GO | 3));
    assert_eq!(aux.read(0x100, &mut own), Err(Error::Refused));

    let mut id = [0u8; 128];
    assert_eq!(channel.i2c_read(0x50, 128, &mut id), Ok(()));
    assert_eq!(id[0], 128);
    assert_eq!(id[127], 255);
    // The offset goes out as an I2C write that another message follows.
    assert!(sink.went.borrow().contains(&(
        0x40,
        regs::DP_AUX_TRANS_GO | regs::DP_AUX_TRANS_I2C | regs::DP_AUX_TRANS_NO_STOP | 4
    )));
    // The last read ends the transfer; those before it do not.
    let went = sink.went.borrow().clone();
    assert_eq!(went.iter().filter(|m| m.0 == 0x50).count(), 8);
    assert_eq!(
        went.last(),
        Some(&(0x10, regs::DP_AUX_TRANS_GO | regs::DP_AUX_TRANS_I2C | 3))
    );
    assert_eq!(channel.i2c_read(0x51, 0, &mut id), Err(Error::Refused));
    assert_eq!(channel.last.get(), regs::DP_AUX_REFUSED);
    // Nothing raised in time is no answer; a channel firmware left off is not used.
    let silent = Fake::default();
    silent.set(regs::DISPLAYPORT[2] + regs::DP_AUX_CTRL, 1);
    let channel = crate::aux::Aux {
        io: &silent,
        dp: 2,
        pause: &pause,
        last: Cell::new(0),
    };
    assert_eq!(Aux(&channel).read(0, &mut own), Err(Error::NoAnswer));
    let off = Sink {
        off: true,
        ..Sink::default()
    };
    let channel = crate::aux::Aux {
        io: &off,
        dp: 2,
        pause: &pause,
        last: Cell::new(0),
    };
    assert_eq!(Aux(&channel).read(0, &mut own), Err(Error::Channel));
}
