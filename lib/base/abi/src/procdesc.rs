// SPDX-License-Identifier: BSD-2-Clause
//! Process descriptors (`sys/procdesc.h`): `pdfork`'s flags.

use crate::layout::{Arches, ConstValue};

/// The process lives on when its last descriptor closes.
pub const PD_DAEMON: u32 = 0x1;
/// The descriptor is closed on exec.
pub const PD_CLOEXEC: u32 = 0x2;
/// The parent cannot collect it with `waitpid` (15.2).
pub const PD_NOWAITPID: u32 = 0x4;
/// The descriptor carries `CAP_PTRACE`, for `pdptrace` (15.2).
pub const PD_PTRACE_CAP: u32 = 0x8;
/// The flags `pdfork` takes.
pub const PD_ALLOWED_AT_FORK: u32 = PD_DAEMON | PD_CLOEXEC | PD_NOWAITPID | PD_PTRACE_CAP;
/// The flags `pdopenpid` takes.
pub const PD_ALLOWED_AT_OPENPID: u32 = PD_DAEMON | PD_CLOEXEC | PD_PTRACE_CAP;

pub(crate) const CONSTANTS: &[ConstValue] = &[
    c("PD_DAEMON", PD_DAEMON),
    c("PD_CLOEXEC", PD_CLOEXEC),
    c("PD_NOWAITPID", PD_NOWAITPID),
    c("PD_PTRACE_CAP", PD_PTRACE_CAP),
    c("PD_ALLOWED_AT_FORK", PD_ALLOWED_AT_FORK),
    c("PD_ALLOWED_AT_OPENPID", PD_ALLOWED_AT_OPENPID),
];

const fn c(c_name: &'static str, value: u32) -> ConstValue {
    ConstValue {
        c_name,
        header: "sys/procdesc.h",
        value: value as i64,
        arches: Arches::All,
    }
}
