// SPDX-License-Identifier: BSD-2-Clause
//! The ACPI start method (TCG ACPI Specification, section 4): firmware that
//! wants to be told of a command, or that one was cancelled, has function 1
//! of a `_DSM` for it.
//!
//! Behavior reference: sys/dev/tpm/tpm_crb.c (FreeBSD 16-CURRENT).

use alloc::vec;
use alloc::vec::Vec;

use aml::host::Host;
use aml::{Interpreter, NodeId, Value};

/// 6BBF6CAB-5463-4714-B7CD-F0203C0368D4, as ACPI stores it.
const UUID: [u8; 16] = [
    0xab, 0x6c, 0xbf, 0x6b, 0x63, 0x54, 0x14, 0x47, 0xb7, 0xcd, 0xf0, 0x20, 0x3c, 0x03, 0x68, 0xd4,
];
const REVISION: u64 = 0;
/// Which functions there are, a bit for each.
const QUERY: u64 = 0;
const START: u64 = 1;

fn call(i: &mut Interpreter, h: &mut dyn Host, node: NodeId, function: u64) -> Option<Value> {
    let args = vec![
        Value::Buffer(UUID.to_vec()),
        Value::Integer(REVISION),
        Value::Integer(function),
        Value::Package(Vec::new()),
    ];
    i.evaluate_child(node, "_DSM", args, h).ok().flatten()
}

/// Whether the TPM at `node` has the start method.
pub fn present(i: &mut Interpreter, h: &mut dyn Host, node: NodeId) -> bool {
    let functions = match call(i, h, node, QUERY) {
        Some(Value::Buffer(b)) => b.first().copied().unwrap_or(0).into(),
        Some(Value::Integer(v)) => v,
        _ => 0,
    };
    functions & (1 << START) != 0
}

/// Tells firmware to look at the control area. Whether it did.
pub fn invoke(i: &mut Interpreter, h: &mut dyn Host, node: NodeId) -> bool {
    matches!(call(i, h, node, START), Some(Value::Integer(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The X870E's own AML.
    #[test]
    fn the_x870es_firmware_has_it() {
        let (mut i, mut h) = acpi_corpus::load("x870e");
        let tpm = i.lookup(&aml::AmlPath::parse("\\_SB.TPM").unwrap());
        let tpm = tpm.expect("the TPM");
        assert!(present(&mut i, &mut h, tpm));
        assert!(invoke(&mut i, &mut h, tpm));
        // Another device has no such method.
        let root = i.lookup(&aml::AmlPath::parse("\\_SB").unwrap()).unwrap();
        assert!(!present(&mut i, &mut h, root));
        assert!(!invoke(&mut i, &mut h, root));
    }
}
