// SPDX-License-Identifier: BSD-2-Clause
//! Linux's error numbers as FreeBSD's, for daemons that run under Linux's system calls (the mount
//! option `linux_errnos`).
//!
//! Behavior reference: `linux_to_bsd_errtbl` of sys/compat/linux/linux_errno.inc (BSD-2-Clause),
//! release/15.2.0.

use abi::errno::Errno::{self, *};

/// By Linux's number; the first is no error.
const TABLE: [Errno; 133] = [
    EPERM,
    ENOENT,
    ESRCH,
    EINTR,
    EIO,
    ENXIO,
    E2BIG,
    ENOENT,
    EBADF, // 1
    ECHILD,
    EAGAIN,
    ENOMEM,
    EACCES,
    EFAULT,
    ENOTBLK,
    EBUSY,
    EEXIST,
    EXDEV,
    ENODEV, // 10
    ENOTDIR,
    EISDIR,
    EINVAL,
    ENFILE,
    EMFILE,
    ENOTTY,
    ETXTBSY,
    EFBIG,
    ENOSPC,
    ESPIPE, // 20
    EROFS,
    EMLINK,
    EPIPE,
    EDOM,
    ERANGE,
    EDEADLK,
    ENAMETOOLONG,
    ENOLCK,
    ENOSYS,
    ENOTEMPTY, // 30
    ELOOP,
    EINVAL,
    ENOMSG,
    EIDRM,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL, // 40
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL, // 50
    EINVAL,
    ENOATTR,
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EREMOTE,
    ENOLINK,
    EINVAL,
    EINVAL, // 60
    EINVAL,
    EPROTO,
    EMULTIHOP,
    EINVAL,
    EBADMSG,
    EOVERFLOW,
    EINVAL,
    EBADF,
    EINVAL,
    EINVAL, // 70
    EINVAL,
    EINVAL,
    EINVAL,
    EINVAL,
    EILSEQ,
    EAGAIN,
    EINVAL,
    EUSERS,
    ENOTSOCK,
    EDESTADDRREQ, // 80
    EMSGSIZE,
    EPROTOTYPE,
    ENOPROTOOPT,
    EPROTONOSUPPORT,
    EPROTONOSUPPORT,
    EOPNOTSUPP, // 90
    EPFNOSUPPORT,
    EAFNOSUPPORT,
    EADDRINUSE,
    EADDRNOTAVAIL, // 96
    ENETDOWN,
    ENETUNREACH,
    ENETRESET,
    ECONNABORTED,
    ECONNRESET,
    ENOBUFS,
    EISCONN,
    ENOTCONN, // 100
    ESHUTDOWN,
    ETOOMANYREFS, // 108
    ETIMEDOUT,
    ECONNREFUSED,
    EHOSTDOWN,
    EHOSTUNREACH,
    EALREADY,
    EINPROGRESS,
    ESTALE,
    EINVAL, // 110
    EINVAL,
    EINVAL, // 118
    EINVAL,
    EINVAL,
    EDQUOT,
    EIO,
    EIO,
    ECANCELED,
    EIO,
    EIO,
    EIO,
    EIO, // 120
    EOWNERDEAD,
    ENOTRECOVERABLE,
    ENETDOWN,
    EINVAL, // 130
];

/// FreeBSD's number for Linux's `n`; `None` if Linux has no such number.
#[must_use]
pub fn from_linux(n: i32) -> Option<Errno> {
    TABLE.get(usize::try_from(n).ok()?.checked_sub(1)?).copied()
}
