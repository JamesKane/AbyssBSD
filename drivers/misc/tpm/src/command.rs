// SPDX-License-Identifier: BSD-2-Clause
//! The few TPM 2.0 commands the driver sends itself, and how long each
//! command of a caller's may take. Numbers on the wire are big-endian.
//!
//! Behavior reference: sys/dev/tpm/tpm20.c, tpm20.h.

/// The bytes before a command's or a response's parameters: a tag, the
/// whole length, and the command or response code.
pub const HEADER: usize = 10;

/// The longest command or response (`TPM_BUFSIZE`).
pub const MAX: usize = 4096;

/// `TPM_ST_NO_SESSIONS`: no authorization follows the header.
const NO_SESSIONS: u16 = 0x8001;

/// Command codes (`TPM_CC_*`).
mod code {
    pub(super) const CREATE_PRIMARY: u32 = 0x131;
    pub(super) const SEQUENCE_COMPLETE: u32 = 0x13e;
    pub(super) const STARTUP: u32 = 0x144;
    pub(super) const SHUTDOWN: u32 = 0x145;
    pub(super) const CREATE: u32 = 0x153;
    pub(super) const SEQUENCE_UPDATE: u32 = 0x15c;
    pub(super) const GET_CAPABILITY: u32 = 0x17a;
    pub(super) const GET_RANDOM: u32 = 0x17b;
    pub(super) const PCR_EXTEND: u32 = 0x182;
    pub(super) const EVENT_SEQUENCE_COMPLETE: u32 = 0x185;
    pub(super) const HASH_SEQUENCE_START: u32 = 0x186;
    pub(super) const CREATE_LOADED: u32 = 0x191;
}

/// `TPM_SU_CLEAR`: the next start is a reset.
const SU_CLEAR: u16 = 0;

/// Response codes (`TPM_RC_*`).
const SUCCESS: u32 = 0;
const TESTING: u32 = 0x90a;
const RETRY: u32 = 0x922;

/// How long the TPM may take over `command`, in milliseconds
/// (`tpm20_get_timeout`): making a key can take tens of seconds.
#[must_use]
pub fn timeout_ms(command: &[u8]) -> u64 {
    match be32(command, 6) {
        Some(code::CREATE_PRIMARY | code::CREATE | code::CREATE_LOADED) => 40_000,
        Some(
            code::SEQUENCE_COMPLETE
            | code::STARTUP
            | code::SEQUENCE_UPDATE
            | code::GET_CAPABILITY
            | code::PCR_EXTEND
            | code::EVENT_SEQUENCE_COMPLETE
            | code::HASH_SEQUENCE_START,
        ) => 200,
        _ => 2000,
    }
}

/// A command whose one parameter is a 16-bit number.
fn with_number(code: u32, n: u16) -> [u8; 12] {
    let mut c = [0; 12];
    c[..2].copy_from_slice(&NO_SESSIONS.to_be_bytes());
    c[2..6].copy_from_slice(&12u32.to_be_bytes());
    c[6..10].copy_from_slice(&code.to_be_bytes());
    c[10..].copy_from_slice(&n.to_be_bytes());
    c
}

/// `TPM2_Shutdown(CLEAR)`: power may go, and the next start is a reset.
/// Without it the TPM counts the start as one after a power failure.
#[must_use]
pub fn shutdown() -> [u8; 12] {
    with_number(code::SHUTDOWN, SU_CLEAR)
}

/// `TPM2_GetRandom`: `n` random bytes.
#[must_use]
pub fn get_random(n: u16) -> [u8; 12] {
    with_number(code::GET_RANDOM, n)
}

/// What a response says of its command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Done.
    Success,
    /// The TPM is busy, or testing itself: ask again.
    Again,
    /// It refused, with this response code.
    Error(u32),
    /// The response makes no sense.
    Malformed,
}

/// Reads the header of a response to a command without sessions.
#[must_use]
pub fn status(response: &[u8]) -> Status {
    let sized = be32(response, 2).is_some_and(|n| n as usize == response.len());
    let tagged = response.starts_with(&NO_SESSIONS.to_be_bytes());
    match be32(response, 6) {
        Some(rc) if sized && tagged => match rc {
            SUCCESS => Status::Success,
            TESTING | RETRY => Status::Again,
            rc => Status::Error(rc),
        },
        _ => Status::Malformed,
    }
}

/// The random bytes of a response to [`get_random`]; the TPM may give
/// fewer than asked for.
#[must_use]
pub fn random(response: &[u8]) -> Option<&[u8]> {
    if status(response) != Status::Success {
        return None;
    }
    let (n, bytes) = response.get(HEADER..)?.split_first_chunk::<2>()?;
    bytes.get(..usize::from(u16::from_be_bytes(*n)))
}

/// The big-endian number at `at`.
pub(crate) fn be32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..)?.first_chunk().map(|n| u32::from_be_bytes(*n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_freebsds() {
        // `tpm20_harvest`'s and `tpm20_command`'s bytes.
        assert_eq!(get_random(16), [0x80, 1, 0, 0, 0, 12, 0, 0, 1, 0x7b, 0, 16]);
        assert_eq!(shutdown(), [0x80, 1, 0, 0, 0, 12, 0, 0, 1, 0x45, 0, 0]);
    }

    #[test]
    fn a_key_gets_longer_than_the_rest() {
        let t = |c| timeout_ms(&with_number(c, 0));
        assert_eq!(t(code::CREATE), 40_000);
        assert_eq!(t(code::PCR_EXTEND), 200);
        assert_eq!(t(code::GET_RANDOM), 2000);
        assert_eq!(timeout_ms(&[]), 2000);
    }

    #[test]
    fn a_response_is_checked_before_it_is_used() {
        let r = [0x80, 1, 0, 0, 0, 14, 0, 0, 0, 0, 0, 2, 7, 8];
        assert_eq!(random(&r), Some(&[7, 8][..]));
        // Fewer bytes than it says it brings.
        let mut lies = r;
        lies[11] = 3;
        assert_eq!(random(&lies), None);
        // Cut short, or of another kind.
        assert_eq!(status(&r[..13]), Status::Malformed);
        assert_eq!(status(&[]), Status::Malformed);
        let mut sessions = r;
        sessions[1] = 2;
        assert_eq!(status(&sessions), Status::Malformed);
        let answer = |rc: u32| {
            let mut e = [0x80, 1, 0, 0, 0, 10, 0, 0, 0, 0];
            e[6..].copy_from_slice(&rc.to_be_bytes());
            status(&e)
        };
        assert_eq!(answer(RETRY), Status::Again);
        assert_eq!(answer(TESTING), Status::Again);
        assert_eq!(answer(0x101), Status::Error(0x101));
    }
}
