// SPDX-License-Identifier: BSD-2-Clause
//! Which driver has which channel: opens a channel once it is both wanted and announced, and
//! tells its driver what happens on it.

use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::link::{Event, Link, Local, Refused};

/// The driver of a channel. It is called from the link's thread, with no lock held, and may send
/// from there; it must not wait for an answer there.
pub trait Client: Send + Sync {
    /// The channel is open: messages can be sent.
    fn ready(&self);
    /// The other side sent a message.
    fn message(&self, data: &[u8]);
    /// The other side took the channel back. It is opened again if it is offered again.
    fn closed(&self);
}

struct Port {
    name: &'static str,
    /// The receive buffers: how many, and of what size.
    offer: (u32, u32),
    /// `None` once its driver has gone. The channel stays, as none is ever closed.
    client: Option<Arc<dyn Client>>,
    /// Since it was opened.
    local: Option<Local>,
}

/// A call to make once no lock is held.
pub(crate) enum Call {
    Ready(Arc<dyn Client>),
    Message(Arc<dyn Client>, Vec<u8>),
    Closed(Arc<dyn Client>),
}

impl Call {
    pub(crate) fn make(self) {
        match self {
            Self::Ready(c) => c.ready(),
            Self::Message(c, data) => c.message(&data),
            Self::Closed(c) => c.closed(),
        }
    }
}

/// The channels that are wanted.
#[derive(Default)]
pub(crate) struct Ports(Vec<Port>);

impl Ports {
    /// Wants channel `name`: its number here.
    pub(crate) fn want(
        &mut self,
        name: &'static str,
        offer: (u32, u32),
        client: Arc<dyn Client>,
    ) -> Result<usize, Refused> {
        if self.0.iter().any(|p| p.name == name) {
            return Err(Refused::Open);
        }
        self.0.push(Port {
            name,
            offer,
            client: Some(client),
            local: None,
        });
        Ok(self.0.len() - 1)
    }

    /// Its driver goes: it is told no more.
    pub(crate) fn release(&mut self, port: usize) -> Option<Arc<dyn Client>> {
        self.0.get_mut(port)?.client.take()
    }

    /// The link has ended, and every channel with it.
    pub(crate) fn end(&mut self) -> Vec<Call> {
        let mut calls = Vec::new();
        for p in &mut self.0 {
            if p.local.take().is_some() {
                calls.extend(p.client.clone().map(Call::Closed));
            }
        }
        calls
    }

    pub(crate) fn local(&self, port: usize) -> Option<Local> {
        self.0.get(port)?.local
    }

    /// Opens what is wanted and offered.
    pub(crate) fn open(&mut self, link: &mut Link) {
        for p in &mut self.0 {
            if p.local.is_none() && p.client.is_some() {
                p.local = link.open(p.name, p.offer.0, p.offer.1).ok();
            }
        }
    }

    /// Who is to be told of `event`.
    pub(crate) fn event(&mut self, event: Event) -> Option<Call> {
        let at = |ports: &[Port], l: Local| ports.iter().position(|p| p.local == Some(l));
        match event {
            Event::Announced(_) => None,
            Event::Ready(l) => {
                let p = &self.0[at(&self.0, l)?];
                p.client.clone().map(Call::Ready)
            }
            Event::Message(l, data) => {
                let p = &self.0[at(&self.0, l)?];
                p.client.clone().map(|c| Call::Message(c, data))
            }
            Event::Closed(name) => {
                let p = self.0.iter_mut().find(|p| p.name == name)?;
                p.local.take()?;
                p.client.clone().map(Call::Closed)
            }
        }
    }
}
