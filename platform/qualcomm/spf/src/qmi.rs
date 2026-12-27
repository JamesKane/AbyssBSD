// SPDX-License-Identifier: BSD-2-Clause
//! The messages of Qualcomm's services: a short header, then values that each have a type and a
//! length.

use alloc::vec::Vec;

use crate::half;

pub const REQUEST: u8 = 0;
pub const RESPONSE: u8 = 2;
pub const INDICATION: u8 = 4;

/// The value of a response that says how the request went: two halves, both zero if well.
pub const RESULT: u8 = 2;

/// A message that was received.
#[derive(Debug, PartialEq, Eq)]
pub struct Message<'a> {
    pub kind: u8,
    /// A response carries its request's.
    pub transaction: u16,
    pub id: u16,
    values: &'a [u8],
}

/// A message to send, with `values` as (type, contents).
#[must_use]
pub fn message(kind: u8, transaction: u16, id: u16, values: &[(u8, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (t, v) in values {
        body.push(*t);
        body.extend(u16::try_from(v.len()).unwrap_or(0).to_le_bytes());
        body.extend_from_slice(v);
    }
    let mut m = alloc::vec![kind];
    m.extend(transaction.to_le_bytes());
    m.extend(id.to_le_bytes());
    m.extend(u16::try_from(body.len()).unwrap_or(0).to_le_bytes());
    m.extend(body);
    m
}

/// Reads a message.
#[must_use]
pub fn parse(m: &[u8]) -> Option<Message<'_>> {
    let values = m.get(7..)?;
    if usize::from(half(m, 5)?) != values.len() {
        return None;
    }
    Some(Message {
        kind: *m.first()?,
        transaction: half(m, 1)?,
        id: half(m, 3)?,
        values,
    })
}

impl<'a> Message<'a> {
    /// The value of type `t`.
    #[must_use]
    pub fn value(&self, t: u8) -> Option<&'a [u8]> {
        let mut rest = self.values;
        loop {
            let len = usize::from(half(rest, 1)?);
            let value = rest.get(3..)?.get(..len)?;
            if *rest.first()? == t {
                return Some(value);
            }
            rest = rest.get(3 + len..)?;
        }
    }
}
