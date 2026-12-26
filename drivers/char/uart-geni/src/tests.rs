// SPDX-License-Identifier: BSD-2-Clause
//! The driver against a model of the engine, as the specification
//! describes it.

use core::cell::RefCell;
use core::fmt::Write;
use std::collections::VecDeque;
use std::vec::Vec;

use super::*;

/// What the engine does with a send.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sender {
    Works,
    /// Runs until canceled.
    StuckOnce,
    /// Never ends.
    Stuck,
}

struct State {
    sender: Sender,
    /// Bytes the running send still wants.
    left: u32,
    /// Polls of the status until a complete send ends.
    busy: u32,
    line: Vec<u8>,
    commands: Vec<u32>,
    trans_len: u32,
    receiving: bool,
    rx: VecDeque<u8>,
    /// A byte that arrives just as the status is cleared.
    late: Option<u8>,
    s_status: u32,
    s_enable: u32,
    m_enable: u32,
    se_enable: u32,
    watermark: u32,
}

struct Model(RefCell<State>);

impl State {
    fn raise(&mut self) {
        if self.watermark > 0 && self.rx.len() >= self.watermark as usize {
            self.s_status |= 1 << 26;
        }
    }
}

impl Model {
    fn new(sender: Sender) -> Self {
        Self(RefCell::new(State {
            sender,
            left: 0,
            busy: 0,
            line: Vec::new(),
            commands: Vec::new(),
            trans_len: 0,
            receiving: true,
            rx: VecDeque::new(),
            late: None,
            s_status: 0,
            s_enable: 0,
            m_enable: 0,
            se_enable: 0,
            watermark: 0,
        }))
    }

    fn receive(&self, b: u8) {
        let mut s = self.0.borrow_mut();
        s.rx.push_back(b);
        s.raise();
    }

    /// Whether the interrupt line is up.
    fn interrupts(&self) -> bool {
        let s = self.0.borrow();
        s.s_status & s.s_enable != 0 && s.m_enable & (1 << 31) != 0 && s.se_enable & 0xc != 0
    }
}

impl Registers for &Model {
    fn read(&self, offset: usize) -> u32 {
        let mut s = self.0.borrow_mut();
        match offset {
            STATUS => {
                let mut active = s.left > 0 || s.busy > 0;
                s.busy = s.busy.saturating_sub(1);
                active |= s.sender != Sender::Works;
                u32::from(active) | (u32::from(s.receiving) << 12)
            }
            RX_FIFO_STATUS => u32::try_from(s.rx.len()).unwrap(),
            RX_FIFO => u32::from(s.rx.pop_front().expect("read of an empty FIFO")),
            S_IRQ_STATUS => s.s_status,
            M_IRQ_STATUS => 0,
            SE_IRQ_EN => s.se_enable,
            o => panic!("read of {o:#x}"),
        }
    }

    fn write(&self, offset: usize, v: u32) {
        let mut s = self.0.borrow_mut();
        match offset {
            TX_TRANS_LEN => s.trans_len = v,
            M_CMD0 => {
                assert_eq!(v, 0x0800_0000);
                assert!(s.left == 0 && s.busy == 0, "a send over a running one");
                s.left = s.trans_len;
                let n = s.trans_len;
                s.commands.push(n);
            }
            TX_FIFO => {
                assert!(s.left > 0, "more bytes than the command's");
                s.line.push(u8::try_from(v).unwrap());
                s.left -= 1;
                if s.left == 0 {
                    s.busy = 3;
                }
            }
            M_CMD_CTRL => {
                if s.sender == Sender::StuckOnce {
                    s.sender = Sender::Works;
                }
            }
            S_CMD0 => {
                assert_eq!(v, 0x0800_0000);
                s.receiving = true;
            }
            S_IRQ_CLEAR => {
                s.s_status &= !v;
                if let Some(b) = s.late.take() {
                    s.rx.push_back(b);
                }
                s.raise();
            }
            S_IRQ_EN => s.s_enable = v,
            M_IRQ_EN => s.m_enable = v,
            SE_IRQ_EN => s.se_enable = v,
            RX_WATERMARK => s.watermark = v,
            o => panic!("write of {o:#x}"),
        }
    }
}

#[test]
fn text_goes_out_in_commands_that_fit_the_fifo() {
    let m = Model::new(Sender::Works);
    let mut u = Uart::init(&m);
    u.write_str("AbyssBSD on a Dragon\nsecond line\n").unwrap();
    u.put(b'!');
    let s = m.0.borrow();
    assert_eq!(s.line, b"AbyssBSD on a Dragon\r\nsecond line\r\n!");
    assert!(s.commands.iter().all(|&n| (1..=16).contains(&n)));
    assert_eq!(s.commands.iter().sum::<u32>() as usize, s.line.len());
    assert_eq!(s.left, 0);
}

#[test]
fn a_stuck_send_is_canceled_and_a_dead_transmitter_given_up() {
    let m = Model::new(Sender::StuckOnce);
    Uart::init(&m).put(b'a');
    assert_eq!(m.0.borrow().line, b"a");
    let m = Model::new(Sender::Stuck);
    Uart::init(&m).put(b'a');
    assert!(m.0.borrow().line.is_empty());
}

#[test]
fn receiving_starts_only_if_firmware_did_not_start_it() {
    let m = Model::new(Sender::Works);
    m.0.borrow_mut().receiving = false;
    let _ = Uart::init(&m);
    assert!(m.0.borrow().receiving);
}

#[test]
fn one_byte_interrupts_and_reading_it_ends_the_interrupt() {
    let m = Model::new(Sender::Works);
    let u = Uart::init(&m);
    u.enable_rx_interrupt();
    assert!(!m.interrupts());
    m.receive(b'x');
    assert!(m.interrupts());
    assert_eq!(u.get(), Some(b'x'));
    assert_eq!(u.get(), None);
    assert!(!m.interrupts());
}

#[test]
fn a_byte_that_comes_while_the_status_is_cleared_is_not_lost() {
    let m = Model::new(Sender::Works);
    let u = Uart::init(&m);
    u.enable_rx_interrupt();
    m.receive(b'x');
    assert_eq!(u.get(), Some(b'x'));
    m.0.borrow_mut().late = Some(b'y');
    assert_eq!(u.get(), Some(b'y'));
    assert_eq!(u.get(), None);
    assert!(!m.interrupts());
}

#[test]
fn masked_bytes_wait_and_interrupt_when_unmasked() {
    let m = Model::new(Sender::Works);
    let u = Uart::init(&m);
    u.enable_rx_interrupt();
    u.set_rx_interrupt(false);
    m.receive(b'x');
    assert!(!m.interrupts());
    u.set_rx_interrupt(true);
    assert!(m.interrupts());
}
