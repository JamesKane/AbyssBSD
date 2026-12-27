// SPDX-License-Identifier: BSD-2-Clause
//! The protocol: versions, channels, and the receive buffers ("intents") each side offers the
//! other before it is sent anything.
//!
//! [`Link`] holds this side's state and touches nothing but the rings it is given. What it sends
//! is queued until [`Link::flush`] finds room.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use regs::Mmio32;

use crate::pipe::{Broken, Pipes};

const VERSION: u16 = 0;
const VERSION_ACK: u16 = 1;
const OPEN: u16 = 2;
const CLOSE: u16 = 3;
const OPEN_ACK: u16 = 4;
const INTENT: u16 = 5;
const RX_DONE: u16 = 6;
const RX_INTENT_REQ: u16 = 7;
const RX_INTENT_REQ_ACK: u16 = 8;
const TX_DATA: u16 = 9;
const CLOSE_ACK: u16 = 11;
const TX_DATA_CONT: u16 = 12;
const READ_NOTIF: u16 = 13;
const RX_DONE_W_REUSE: u16 = 14;
const SIGNALS: u16 = 15;

/// The protocol's version.
const GLINK_1: u16 = 1;
/// A receive buffer may be used again after its message.
const INTENT_REUSE: u32 = 1 << 0;

/// The longest channel name, with its final zero.
const MAX_NAME: u32 = 64;
/// Bounds on what the other side can make this one keep.
const MAX_CHANNELS: usize = 64;
const MAX_INTENTS: usize = 256;
/// The largest receive buffer given on request, and the longest message sent.
const MAX_MESSAGE: u32 = 8192;
/// The most words queued for the ring.
const MAX_QUEUE: usize = 16 * 1024;
/// The most words of messages that wait for a channel's buffers and the ring. Below
/// [`MAX_QUEUE`], which a driver's messages alone then never reach.
const MAX_HELD: usize = MAX_QUEUE / 2;
/// The most messages one [`Link::receive`] takes.
const BATCH: usize = 256;

/// A channel this side opened, by its own number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local(u16);

/// What happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The other side offers this channel.
    Announced(String),
    /// The other side took back this channel.
    Closed(String),
    /// A channel that was opened can be sent on.
    Ready(Local),
    /// A message.
    Message(Local, Vec<u8>),
}

/// Why a message was not sent, or a channel not opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The other side does not offer the channel, or it is not open.
    NoChannel,
    /// It is open already.
    Open,
    /// Longer than any message may be.
    TooLong,
    /// Too much waits for the other side.
    Busy,
}

/// A receive buffer.
#[derive(Debug)]
struct Intent {
    id: u32,
    size: u32,
    /// The other side's: a message is in it. This side's: the message so far.
    used: bool,
    data: Vec<u8>,
}

/// This side of a channel.
#[derive(Debug)]
struct Mine {
    id: u16,
    ready: bool,
    intents: Vec<Intent>,
    next_intent: u32,
    /// Buffers offered once it is open: how many, and of what size.
    offer: (u32, u32),
    /// Messages the other side has no buffer for yet, in order.
    held: VecDeque<Vec<u8>>,
    /// It was asked for one, and has not answered.
    asked: bool,
}

#[derive(Debug)]
struct Channel {
    name: String,
    /// The other side's number for it.
    remote: u16,
    /// The other side's buffers.
    intents: Vec<Intent>,
    mine: Option<Mine>,
}

/// The state of a link.
#[derive(Debug, Default)]
pub struct Link {
    channels: Vec<Channel>,
    /// What both sides can do, once agreed.
    features: Option<u32>,
    next: u16,
    out: VecDeque<Vec<u32>>,
    queued: usize,
    /// Rings the doorbell although nothing was sent.
    ring: bool,
    /// Messages that named no channel or buffer of this side's, and were dropped.
    strays: u32,
}

fn first(command: u16, param: u16) -> u32 {
    u32::from(param) << 16 | u32::from(command)
}

/// The words of `bytes`, with zeros up to a multiple of eight bytes.
fn words(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let word = |at: usize| {
        let mut w = [0; 4];
        for (b, v) in w.iter_mut().zip(bytes.iter().skip(at)) {
            *b = *v;
        }
        u32::from_le_bytes(w)
    };
    (0..bytes.len().next_multiple_of(8)).step_by(4).map(word)
}

impl Link {
    /// A link not yet begun: queues this side's version.
    #[must_use]
    pub fn new() -> Self {
        let mut l = Self::default();
        l.queue(alloc::vec![first(VERSION, GLINK_1), INTENT_REUSE]);
        l
    }

    /// Whether the two sides agreed on a version.
    #[must_use]
    pub fn up(&self) -> bool {
        self.features.is_some()
    }

    /// The names of the channels the other side offers.
    pub fn channels(&self) -> impl Iterator<Item = &str> {
        self.channels.iter().map(|c| c.name.as_str())
    }

    /// How many messages were dropped because they named nothing here.
    #[must_use]
    pub fn strays(&self) -> u32 {
        self.strays
    }

    /// Whether something waits for room in the ring.
    #[must_use]
    pub fn blocked(&self) -> bool {
        !self.out.is_empty()
    }

    fn queue(&mut self, message: Vec<u32>) {
        self.queued += message.len();
        self.out.push_back(message);
    }

    /// Writes what is queued, as far as there is room. Whether to ring the doorbell.
    pub fn flush<M: Mmio32>(&mut self, pipes: &mut Pipes<M>) -> Result<bool, Broken> {
        let mut ring = core::mem::take(&mut self.ring);
        while let Some(message) = self.out.front() {
            if !pipes.push(message)? {
                break;
            }
            self.queued -= message.len();
            self.out.pop_front();
            ring = true;
        }
        Ok(ring)
    }

    /// Opens channel `name`, which the other side must have announced, and offers it `count`
    /// receive buffers of `size` bytes. [`Event::Ready`] follows.
    pub fn open(&mut self, name: &str, count: u32, size: u32) -> Result<Local, Refused> {
        if count as usize > MAX_INTENTS || size > MAX_MESSAGE {
            return Err(Refused::TooLong);
        }
        let c = self
            .channels
            .iter_mut()
            .find(|c| c.name == name)
            .ok_or(Refused::NoChannel)?;
        if c.mine.is_some() {
            return Err(Refused::Open);
        }
        // Numbers are not used twice: a channel is opened once per announcement.
        let id = self.next.checked_add(1).ok_or(Refused::Busy)?;
        self.next = id;
        c.mine = Some(Mine {
            id,
            ready: false,
            intents: Vec::new(),
            next_intent: 1,
            offer: (count, size),
            held: VecDeque::new(),
            asked: false,
        });
        let mut text = Vec::from(name.as_bytes());
        text.push(0);
        let len = u32::try_from(text.len()).map_err(|_| Refused::TooLong)?;
        let mut message = alloc::vec![first(OPEN, id), len];
        message.extend(words(&text));
        self.queue(message);
        Ok(Local(id))
    }

    /// Sends `data` on `channel`, as soon as the other side has a buffer for it.
    pub fn send(&mut self, channel: Local, data: &[u8]) -> Result<(), Refused> {
        if data.len() > MAX_MESSAGE as usize {
            return Err(Refused::TooLong);
        }
        // With what a message's header takes, so that small ones count too.
        let words = |d: &[u8]| d.len().div_ceil(4) + 6;
        let mine = self.channels.iter().filter_map(|c| c.mine.as_ref());
        let held: usize = mine.flat_map(|m| m.held.iter()).map(|d| words(d)).sum();
        if self.queued + held + words(data) > MAX_HELD {
            return Err(Refused::Busy);
        }
        let of = |c: &Channel| {
            c.mine
                .as_ref()
                .is_some_and(|m| m.id == channel.0 && m.ready)
        };
        let at = self.channels.iter().position(of);
        let at = at.ok_or(Refused::NoChannel)?;
        if let Some(m) = self.channels[at].mine.as_mut() {
            m.held.push_back(Vec::from(data));
        }
        self.post(at);
        Ok(())
    }

    /// Sends what channel number `at` holds, as far as there are buffers, and asks for one if
    /// there are too few.
    fn post(&mut self, at: usize) {
        let c = &mut self.channels[at];
        let Some(m) = c.mine.as_mut() else { return };
        let mut out = Vec::new();
        while let Some(data) = m.held.front() {
            let Ok(len) = u32::try_from(data.len()) else {
                return;
            };
            // The smallest that will do.
            let fit = c.intents.iter_mut().filter(|i| !i.used && i.size >= len);
            let Some(intent) = fit.min_by_key(|i| i.size) else {
                if !m.asked {
                    m.asked = true;
                    out.push(alloc::vec![first(RX_INTENT_REQ, m.id), len]);
                }
                break;
            };
            intent.used = true;
            let mut message = alloc::vec![first(TX_DATA, m.id), intent.id, len, 0];
            message.extend(words(data));
            out.push(message);
            m.held.pop_front();
        }
        for message in out {
            self.queue(message);
        }
    }

    /// Takes the messages that wait and adds what they mean to `events`. Whether to call again
    /// at once, as there may be more.
    pub fn receive<M: Mmio32>(
        &mut self,
        pipes: &mut Pipes<M>,
        events: &mut Vec<Event>,
    ) -> Result<bool, Broken> {
        for _ in 0..BATCH {
            if self.queued > MAX_QUEUE {
                return Err(Broken("it reads nothing it is sent"));
            }
            let waiting = pipes.waiting()?;
            if waiting == 0 {
                return Ok(false);
            }
            let w = pipes.peek(0);
            let [a, b, c, d] = w.to_le_bytes();
            let (command, param) = (u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]));
            let value = pipes.peek(1);
            let extra = match command {
                OPEN if (1..=MAX_NAME).contains(&value) => value.next_multiple_of(8),
                OPEN => return Err(Broken("a channel name of an impossible length")),
                INTENT if value as usize <= MAX_INTENTS => value * 8,
                INTENT => return Err(Broken("too many buffers at once")),
                TX_DATA | TX_DATA_CONT if waiting < 16 => return Ok(false),
                TX_DATA | TX_DATA_CONT => pipes
                    .peek(2)
                    .checked_next_multiple_of(8)
                    .and_then(|n| n.checked_add(8))
                    .ok_or(Broken("a message longer than the ring"))?,
                _ => 0,
            };
            let total = extra
                .checked_add(8)
                .filter(|&n| n <= pipes.most())
                .ok_or(Broken("a message longer than the ring"))?;
            if waiting < total {
                // The rest is still being written; the doorbell rings when it is there.
                return Ok(false);
            }
            let body: Vec<u32> = (2..total / 4).map(|n| pipes.peek(n)).collect();
            pipes.consume(total);
            self.message(command, param, value, &body, events)?;
        }
        Ok(true)
    }

    fn message(
        &mut self,
        command: u16,
        param: u16,
        value: u32,
        body: &[u32],
        events: &mut Vec<Event>,
    ) -> Result<(), Broken> {
        match command {
            VERSION => {
                if param != GLINK_1 {
                    return Err(Broken("an unknown version of the protocol"));
                }
                let common = value & INTENT_REUSE;
                self.features = Some(common);
                self.queue(alloc::vec![first(VERSION_ACK, GLINK_1), common]);
            }
            VERSION_ACK => {
                if param != GLINK_1 {
                    return Err(Broken("an unknown version of the protocol"));
                }
                self.features = Some(value & INTENT_REUSE);
            }
            OPEN => self.announced(param, value, body, events)?,
            CLOSE => {
                self.queue(alloc::vec![first(CLOSE_ACK, param), 0]);
                match self.channels.iter().position(|c| c.remote == param) {
                    Some(at) => events.push(Event::Closed(self.channels.remove(at).name)),
                    None => self.strays += 1,
                }
            }
            OPEN_ACK => self.opened(param, events),
            INTENT => {
                let Some(at) = self.channels.iter().position(|c| c.remote == param) else {
                    self.strays += 1;
                    return Ok(());
                };
                let c = &mut self.channels[at];
                for &[size, id] in body.as_chunks::<2>().0 {
                    if c.intents.len() >= MAX_INTENTS {
                        return Err(Broken("too many buffers"));
                    }
                    c.intents.push(Intent {
                        id,
                        size,
                        used: false,
                        data: Vec::new(),
                    });
                }
                if let Some(m) = c.mine.as_mut() {
                    m.asked = false;
                }
                self.post(at);
            }
            RX_DONE | RX_DONE_W_REUSE => {
                let used = |i: &Intent| i.id == value && i.used;
                let of = |c: &Channel| c.remote == param && c.intents.iter().any(used);
                let Some(at) = self.channels.iter().position(of) else {
                    self.strays += 1;
                    return Ok(());
                };
                let intents = &mut self.channels[at].intents;
                if command == RX_DONE {
                    intents.retain(|i| !used(i));
                } else {
                    for i in intents.iter_mut().filter(|i| used(i)) {
                        i.used = false;
                    }
                }
                self.post(at);
            }
            RX_INTENT_REQ => self.asked_for_buffer(param, value),
            TX_DATA | TX_DATA_CONT => return self.data(param, value, body, events),
            READ_NOTIF => self.ring = true,
            // A buffer that is granted comes by itself. After a refusal the next buffer that
            // comes back is a chance to ask again.
            RX_INTENT_REQ_ACK => {
                let channel = self.channels.iter_mut().find(|c| c.remote == param);
                if let Some(m) = channel.and_then(|c| c.mine.as_mut())
                    && value == 0
                {
                    m.asked = false;
                }
            }
            // Nothing here closes or signals.
            CLOSE_ACK | SIGNALS => {}
            _ => return Err(Broken("an unknown command")),
        }
        Ok(())
    }

    /// The other side opened its end of a channel.
    fn announced(
        &mut self,
        remote: u16,
        len: u32,
        body: &[u32],
        events: &mut Vec<Event>,
    ) -> Result<(), Broken> {
        let name: String = body
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .take(len as usize)
            .take_while(|&b| b != 0)
            .map(|b| if b.is_ascii_graphic() { b as char } else { '?' })
            .collect();
        let known = |c: &Channel| c.remote == remote || c.name == name;
        if name.is_empty() || self.channels.iter().any(known) {
            self.strays += 1;
            return Ok(());
        }
        if self.channels.len() >= MAX_CHANNELS {
            return Err(Broken("too many channels"));
        }
        self.queue(alloc::vec![first(OPEN_ACK, remote), 0]);
        events.push(Event::Announced(name.clone()));
        self.channels.push(Channel {
            name,
            remote,
            intents: Vec::new(),
            mine: None,
        });
        Ok(())
    }

    /// This side's end of the channel, by its number.
    fn mine(&mut self, id: u16) -> Option<&mut Mine> {
        self.channels
            .iter_mut()
            .filter_map(|c| c.mine.as_mut())
            .find(|m| m.id == id)
    }

    /// The other side acknowledged that channel `id` was opened: it gets its buffers.
    fn opened(&mut self, id: u16, events: &mut Vec<Event>) {
        let Some(m) = self.mine(id).filter(|m| !m.ready) else {
            self.strays += 1;
            return;
        };
        m.ready = true;
        let mut offers = Vec::new();
        for _ in 0..m.offer.0 {
            offers.push(m.add(m.offer.1));
        }
        for o in offers {
            self.queue(o);
        }
        events.push(Event::Ready(Local(id)));
    }

    /// The other side has a message of `size` bytes and no buffer for it.
    fn asked_for_buffer(&mut self, remote: u16, size: u32) {
        let channel = self.channels.iter_mut().find(|c| c.remote == remote);
        let Some(m) = channel.and_then(|c| c.mine.as_mut()).filter(|m| m.ready) else {
            // There is no number to answer by.
            self.strays += 1;
            return;
        };
        let id = m.id;
        let give = size <= MAX_MESSAGE && m.intents.len() < MAX_INTENTS;
        let offer = give.then(|| m.add(size));
        if let Some(o) = offer {
            self.queue(o);
        }
        self.queue(alloc::vec![first(RX_INTENT_REQ_ACK, id), u32::from(give)]);
    }

    /// A piece of a message for this side's buffer `id`.
    fn data(
        &mut self,
        remote: u16,
        id: u32,
        body: &[u32],
        events: &mut Vec<Event>,
    ) -> Result<(), Broken> {
        let reuse = self.features.unwrap_or(0) & INTENT_REUSE != 0;
        let [len, left, bytes @ ..] = body else {
            return Err(Broken("a message without a length"));
        };
        let channel = self.channels.iter_mut().find(|c| c.remote == remote);
        let mine = channel.and_then(|c| c.mine.as_mut());
        let found = mine.and_then(|m| {
            let at = m.intents.iter().position(|i| i.id == id)?;
            Some((m, at))
        });
        let Some((m, at)) = found else {
            self.strays += 1;
            return Ok(());
        };
        let intent = &mut m.intents[at];
        let whole = (intent.data.len() as u64) + u64::from(*len) + u64::from(*left);
        if whole > u64::from(intent.size) {
            return Err(Broken("a message longer than its buffer"));
        }
        let bytes = bytes.iter().flat_map(|w| w.to_le_bytes());
        intent.data.extend(bytes.take(*len as usize));
        if *left > 0 {
            return Ok(());
        }
        let data = core::mem::take(&mut intent.data);
        let channel = m.id;
        let done = if reuse {
            RX_DONE_W_REUSE
        } else {
            m.intents.remove(at);
            RX_DONE
        };
        self.queue(alloc::vec![first(done, channel), id]);
        events.push(Event::Message(Local(channel), data));
        Ok(())
    }
}

impl Mine {
    /// Adds a buffer of `size` bytes: the message that offers it.
    fn add(&mut self, size: u32) -> Vec<u32> {
        let id = self.next_intent;
        self.next_intent = self.next_intent.wrapping_add(1);
        self.intents.push(Intent {
            id,
            size,
            used: false,
            data: Vec::new(),
        });
        alloc::vec![first(INTENT, self.id), 1, size, id]
    }
}
