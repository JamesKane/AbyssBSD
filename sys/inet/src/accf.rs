// SPDX-License-Identifier: BSD-2-Clause
//! Accept filters (`SO_ACCEPTFILTER`): a listener with one hands out a connection only once
//! what arrived on it is enough to work on. Until then it waits on a queue of its own.
//!
//! The filters are here, and each is there to be asked for while its module (`accf_data.ko`,
//! `accf_http.ko`, `accf_dns.ko`, `accf_tls.ko`) is loaded. A connection that waits, and a
//! listener with a filter, keep it when the module goes.
//!
//! Behavior reference: sys/kern/uipc_accf.c, sys/netinet/accf_data.c, accf_http.c, accf_dns.c
//! and accf_tls.c, sys/kern/uipc_socket.c (`soisconnected`, `solisten_enqueue`).

use core::sync::atomic::{AtomicI32, AtomicU32, Ordering};

use abi::errno::Errno;
use mbuf::Chain;

/// `net.accf.unloadable`: whether the modules may go.
pub static UNLOADABLE: AtomicI32 = AtomicI32::new(0);
/// `net.inet.accf.http.parsehttpversion`: a request that is not HTTP/1.0 or 1.1 does not wait
/// for its headers.
pub static HTTP_VERSION: AtomicI32 = AtomicI32::new(1);

/// The filters whose modules are loaded, a bit each.
static LOADED: AtomicU32 = AtomicU32::new(0);

/// A filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Anything to read.
    Data,
    /// The headers of a `GET` or `HEAD`; anything else at once.
    Http,
    /// A DNS request: a length and as much after it.
    Dns,
    /// A first TLS handshake record.
    Tls,
}

impl Filter {
    const ALL: [Self; 4] = [Self::Data, Self::Http, Self::Dns, Self::Tls];

    /// `accf_name`.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Data => "dataready",
            Self::Http => "httpready",
            Self::Dns => "dnsready",
            Self::Tls => "tlsready",
        }
    }

    const fn bit(self) -> u32 {
        1 << self as u32
    }

    /// `accept_filt_get`: the filter with that name, if it is loaded.
    pub(crate) fn find(name: &[u8]) -> Option<Self> {
        // Relaxed: a filter needs nothing its module set up.
        let loaded = LOADED.load(Ordering::Relaxed);
        Self::ALL
            .into_iter()
            .find(|f| loaded & f.bit() != 0 && f.name().as_bytes() == name)
    }
}

/// `accept_filt_generic_mod_event`'s `MOD_LOAD`. Not inlined: the modules call it.
#[inline(never)]
pub fn attach(f: Filter) {
    LOADED.fetch_or(f.bit(), Ordering::Relaxed);
}

/// Its `MOD_UNLOAD`.
///
/// # Errors
///
/// `EOPNOTSUPP` unless `net.accf.unloadable` is set.
#[inline(never)]
pub fn detach(f: Filter) -> Result<(), Errno> {
    if UNLOADABLE.load(Ordering::Relaxed) == 0 {
        return Err(Errno::EOPNOTSUPP);
    }
    LOADED.fetch_and(!f.bit(), Ordering::Relaxed);
    Ok(())
}

/// What a filter looks at: the receive buffer.
pub(crate) struct Got<'a> {
    pub(crate) data: &'a Chain,
    /// Bytes to read (`sbavail`).
    pub(crate) avail: usize,
    /// `soreadable`.
    pub(crate) readable: bool,
    /// Nothing more will come (`SBS_CANTRCVMORE`).
    pub(crate) end: bool,
    /// Nothing more fits (`sbfull`).
    pub(crate) full: bool,
}

impl Got<'_> {
    /// The byte at `at`, which is there.
    fn byte(&self, at: usize) -> u8 {
        let mut b = [0];
        self.data.copy_out(at, &mut b);
        b[0]
    }

    /// Whether what is there from `at` on is `want`, or the beginning of it; and whether it is
    /// all of it.
    fn begins(&self, at: usize, want: &[u8]) -> (bool, bool) {
        let mut b = [0; 8];
        let there = self.avail.saturating_sub(at).min(want.len());
        let n = self.data.copy_out(at, &mut b[..there]);
        (b[..n] == want[..n], n == want.len())
    }
}

/// How far a connection's filter has come (`sb_upcall`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    Data,
    /// `sohashttpget`: for the method.
    HttpMethod,
    /// `soparsehttpvers`: for the first line's third word.
    HttpVersion,
    /// `soishttpconnected`: for the empty line.
    HttpHeaders,
    Dns,
    Tls,
}

impl From<Filter> for Wait {
    fn from(f: Filter) -> Self {
        match f {
            Filter::Data => Self::Data,
            Filter::Http => Self::HttpMethod,
            Filter::Dns => Self::Dns,
            Filter::Tls => Self::Tls,
        }
    }
}

impl Wait {
    /// Whether the connection may be accepted now (`SU_ISCONNECTED`).
    pub(crate) fn over(&mut self, got: &Got<'_>) -> bool {
        let next = match self {
            Self::Data => return got.readable || got.end,
            // It alone does not look for the end: a request cut short is never handed out.
            Self::Dns => return got.full || dns(got),
            _ if got.end || got.full => return true,
            Self::Tls => return tls(got),
            Self::HttpMethod => method(got),
            Self::HttpVersion => version(got),
            Self::HttpHeaders => headers(got),
        };
        match next {
            Some(w) => {
                *self = w;
                false
            }
            None => true,
        }
    }
}

/// `skippacket`.
fn dns(got: &Got<'_>) -> bool {
    got.avail >= 2 && got.avail >= 2 + usize::from(u16::from_be_bytes([got.byte(0), got.byte(1)]))
}

/// `so_hastls`.
fn tls(got: &Got<'_>) -> bool {
    if got.avail < 5 {
        return false;
    }
    let len = usize::from(u16::from_be_bytes([got.byte(3), got.byte(4)]));
    got.byte(0) != 0x16 || len > 16384 || got.avail >= 5 + len
}

/// What to wait for next after a look for `GET` or `HEAD`; `None` for no more.
fn method(got: &Got<'_>) -> Option<Wait> {
    if got.avail < 2 {
        return Some(Wait::HttpMethod);
    }
    let want: &[u8] = match got.byte(0) {
        b'G' => b"ET ",
        b'H' => b"EAD ",
        _ => return None,
    };
    match got.begins(1, want) {
        (false, _) => None,
        (true, false) => Some(Wait::HttpMethod),
        (true, true) if HTTP_VERSION.load(Ordering::Relaxed) == 0 => headers(got),
        (true, true) => version(got),
    }
}

/// The same for the version.
fn version(got: &Got<'_>) -> Option<Wait> {
    let (mut spaces, mut in_spaces) = (0, false);
    let mut piece = [0; 128];
    for from in (0..got.avail).step_by(piece.len()) {
        let n = got.data.copy_out(from, &mut piece);
        for (at, &b) in (from..got.avail).zip(&piece[..n]) {
            match b {
                b' ' => {
                    spaces += i32::from(!in_spaces);
                    in_spaces = true;
                }
                b'\r' | b'\n' => return None,
                _ if spaces != 2 => in_spaces = false,
                _ if got.avail - at < 8 => {
                    return got.begins(at, b"HTTP/1.").0.then_some(Wait::HttpVersion);
                }
                _ => {
                    let is = |v: &[u8]| got.begins(at, v).0;
                    return (is(b"HTTP/1.0") || is(b"HTTP/1.1"))
                        .then(|| headers(got))
                        .flatten();
                }
            }
        }
    }
    Some(Wait::HttpVersion)
}

/// The same for the empty line, which is looked for at the end of what came.
fn headers(got: &Got<'_>) -> Option<Wait> {
    let mut last = [0; 3];
    if got.avail >= 3 {
        got.data.copy_out(got.avail - 3, &mut last);
    }
    (!matches!(last, [b'\n', b'\r', b'\n'] | [_, b'\n', b'\n'])).then_some(Wait::HttpHeaders)
}
