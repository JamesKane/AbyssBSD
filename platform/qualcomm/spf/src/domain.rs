// SPDX-License-Identifier: BSD-2-Clause
//! Whether the domain with the DSP's sound code is up, as the DSP's service registry tells it.
//!
//! [`Watch`] is given the packets that arrive and answers with those to send.

use alloc::vec::Vec;

use crate::qmi::{self, INDICATION, REQUEST, RESPONSE};
use crate::qrtr::{self, Address, CONTROL, EVERYONE, NODE, Packet};
use crate::word;

/// The domain, in the DSP's names.
pub const AUDIO: &str = "msm/adsp/audio_pd";

/// The part of the service registry that tells of changes, and the version of it known here.
const NOTIFIER: u32 = 66;
const NOTIFIER_VERSION: u32 = 1;

const LISTEN: u16 = 0x20;
const CHANGED: u16 = 0x22;
const CHANGED_ACK: u16 = 0x23;

const UP: u32 = 0x1fff_ffff;

/// This side's end: any port that is not a router's.
const HERE: Address = Address {
    node: NODE,
    port: 0x4000,
};
const ROUTER: Address = Address {
    node: NODE,
    port: CONTROL,
};

/// Bounds on what the DSP can make this side keep.
const MAX_SERVICES: usize = 64;

/// How things stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The registry was not offered yet.
    NoRegistry,
    /// It was asked, and has not answered.
    Asked,
    /// It does not tell, with its error.
    Refused(u16),
    Down,
    Up,
}

/// A service that a node offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Service {
    pub id: u32,
    /// Its version in the low byte, and which of several above it.
    pub instance: u32,
    pub at: Address,
}

/// The state of the domain, and the services known.
#[derive(Debug)]
pub struct Watch {
    state: State,
    services: Vec<Service>,
    /// The registry that was asked, and the request's transaction.
    asked: Option<(Address, u16)>,
    transaction: u16,
    greeted: bool,
    /// Packets that made no sense, or were for nobody here.
    strays: u32,
}

impl Default for Watch {
    fn default() -> Self {
        Self::new()
    }
}

impl Watch {
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: State::NoRegistry,
            services: Vec::new(),
            asked: None,
            transaction: 0,
            greeted: false,
            strays: 0,
        }
    }

    #[must_use]
    pub fn state(&self) -> State {
        self.state
    }

    #[must_use]
    pub fn services(&self) -> &[Service] {
        &self.services
    }

    #[must_use]
    pub fn strays(&self) -> u32 {
        self.strays
    }

    /// The channel is open: the greeting that the DSP answers with its services.
    #[must_use]
    pub fn begin(&mut self) -> Vec<u8> {
        *self = Self::new();
        self.greeted = true;
        let everyone = Address {
            node: EVERYONE,
            port: CONTROL,
        };
        qrtr::control(qrtr::HELLO, ROUTER, everyone, &[])
    }

    /// Takes a packet: what to send.
    #[must_use]
    pub fn packet(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let Some(p) = qrtr::parse(bytes) else {
            self.strays += 1;
            return out;
        };
        match p.kind {
            // Answers this side's own. One greeting is enough.
            qrtr::HELLO if self.greeted => {}
            qrtr::HELLO => out.push(self.begin()),
            qrtr::NEW_SERVER => out.extend(self.offered(p.data)),
            qrtr::DEL_SERVER => match service(p.data) {
                Some(s) => self.gone(|k| k.id == s.id && k.at == s.at),
                None => self.strays += 1,
            },
            qrtr::BYE => self.gone(|k| k.at.node == p.from.node),
            qrtr::DATA => out.extend(self.told(&p)),
            // About clients of services, and this side is not one that keeps count.
            _ => {}
        }
        if p.confirm {
            let end = [p.to.node, p.to.port];
            out.push(qrtr::control(qrtr::RESUME_TX, p.to, p.from, &end));
        }
        out
    }

    fn offered(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let known = |s: &Service| self.services.iter().any(|k| k == s);
        let new = service(data).filter(|s| !known(s));
        let Some(s) = new.filter(|_| self.services.len() < MAX_SERVICES) else {
            self.strays += 1;
            return None;
        };
        self.services.push(s);
        if s.id != NOTIFIER || s.instance & 0xff != NOTIFIER_VERSION || self.asked.is_some() {
            return None;
        }
        self.transaction += 1;
        self.asked = Some((s.at, self.transaction));
        self.state = State::Asked;
        let values: [(u8, &[u8]); 2] = [(1, &[1]), (2, AUDIO.as_bytes())];
        let m = qmi::message(REQUEST, self.transaction, LISTEN, &values);
        Some(qrtr::packet(qrtr::DATA, HERE, s.at, &m))
    }

    fn gone(&mut self, which: impl Fn(&Service) -> bool) {
        let asked = self.asked.map(|(at, _)| at);
        if self
            .services
            .iter()
            .any(|s| which(s) && Some(s.at) == asked)
        {
            self.asked = None;
            self.state = State::NoRegistry;
        }
        self.services.retain(|s| !which(s));
    }

    /// The registry's answer or news.
    fn told(&mut self, p: &Packet<'_>) -> Option<Vec<u8>> {
        let registry = self.asked.filter(|(at, _)| *at == p.from && p.to == HERE);
        let known = registry.zip(qmi::parse(p.data));
        let Some(((at, transaction), m)) = known else {
            self.strays += 1;
            return None;
        };
        let state = |v: Option<&[u8]>| match word(v?, 0)? {
            UP => Some(State::Up),
            // Down, about to go down, or not started yet.
            _ => Some(State::Down),
        };
        match (m.kind, m.id) {
            (RESPONSE, LISTEN) if m.transaction == transaction => {
                let result = m.value(qmi::RESULT).and_then(|v| word(v, 0));
                match result {
                    Some(r) if r & 0xffff == 0 => {
                        // News may have come first, and is as good.
                        let now = state(m.value(0x10)).unwrap_or(State::Down);
                        if self.state == State::Asked {
                            self.state = now;
                        }
                    }
                    Some(r) => self.state = State::Refused((r >> 16) as u16),
                    None => self.strays += 1,
                }
                None
            }
            (INDICATION, CHANGED) => {
                let (name, number) = (m.value(2)?, m.value(3)?);
                if name != AUDIO.as_bytes() || number.len() != 2 {
                    self.strays += 1;
                    return None;
                }
                self.state = state(m.value(1))?;
                self.transaction += 1;
                let values: [(u8, &[u8]); 2] = [(1, name), (2, number)];
                let ack = qmi::message(REQUEST, self.transaction, CHANGED_ACK, &values);
                Some(qrtr::packet(qrtr::DATA, HERE, at, &ack))
            }
            _ => None,
        }
    }
}

fn service(data: &[u8]) -> Option<Service> {
    Some(Service {
        id: word(data, 4)?,
        instance: word(data, 8)?,
        at: Address {
            node: word(data, 12)?,
            port: word(data, 16)?,
        },
    })
}
