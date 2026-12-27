// SPDX-License-Identifier: BSD-2-Clause
//! The packets of the router between a SoC's processors. Each processor is a node, each client
//! or service a port of it.

use alloc::vec::Vec;

use crate::{bytes, half, word};

/// This system, as the other processors know it.
pub const NODE: u32 = 1;
/// All nodes.
pub const EVERYONE: u32 = 0xffff_ffff;
/// The port of a node's router itself.
pub const CONTROL: u32 = 0xffff_fffe;

pub const DATA: u32 = 1;
pub const HELLO: u32 = 2;
pub const BYE: u32 = 3;
pub const NEW_SERVER: u32 = 4;
pub const DEL_SERVER: u32 = 5;
pub const RESUME_TX: u32 = 7;

const VERSION_1: u32 = 1;
/// The second version's number.
const VERSION_2: u8 = 3;

/// A node and a port of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address {
    pub node: u32,
    pub port: u32,
}

/// A packet that was received.
#[derive(Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    pub kind: u32,
    pub from: Address,
    pub to: Address,
    /// The sender waits for [`RESUME_TX`] before it sends more.
    pub confirm: bool,
    pub data: &'a [u8],
}

/// A packet to send, of the first version, which every router understands.
#[must_use]
pub fn packet(kind: u32, from: Address, to: Address, data: &[u8]) -> Vec<u8> {
    let size = u32::try_from(data.len()).unwrap_or(0);
    let mut p = bytes(&[
        VERSION_1, kind, from.node, from.port, 0, size, to.node, to.port,
    ]);
    p.extend_from_slice(data);
    p.resize(p.len().next_multiple_of(4), 0);
    p
}

/// A message of the routers themselves: `words` fills its fixed length.
#[must_use]
pub fn control(kind: u32, from: Address, to: Address, words: &[u32]) -> Vec<u8> {
    let mut data = bytes(&[kind]);
    data.extend(bytes(words));
    data.resize(20, 0);
    packet(kind, from, to, &data)
}

/// Reads a packet, of either version.
#[must_use]
pub fn parse(p: &[u8]) -> Option<Packet<'_>> {
    if *p.first()? == VERSION_2 {
        let wide = |v: u16| {
            // The two highest numbers have the meaning of their longer forms.
            if v >= 0xfffe {
                0xffff_0000 | u32::from(v)
            } else {
                u32::from(v)
            }
        };
        let at = 16 + usize::from(*p.get(3)?);
        let size = usize::try_from(word(p, 4)?).ok()?;
        let address = |at| {
            Some(Address {
                node: wide(half(p, at)?),
                port: wide(half(p, at + 2)?),
            })
        };
        return Some(Packet {
            kind: u32::from(*p.get(1)?),
            from: address(8)?,
            to: address(12)?,
            confirm: p.get(2)? & 1 != 0,
            data: p.get(at..)?.get(..size)?,
        });
    }
    if word(p, 0)? != VERSION_1 {
        return None;
    }
    let address = |at| {
        Some(Address {
            node: word(p, at)?,
            port: word(p, at + 4)?,
        })
    };
    let size = usize::try_from(word(p, 20)?).ok()?;
    Some(Packet {
        kind: word(p, 4)?,
        from: address(8)?,
        to: address(24)?,
        confirm: word(p, 16)? != 0,
        data: p.get(32..)?.get(..size)?,
    })
}
