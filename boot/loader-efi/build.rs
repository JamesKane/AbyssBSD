// SPDX-License-Identifier: BSD-2-Clause
//! Links the loader with its own script where Rust has no UEFI target
//! (riscv64).

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.starts_with("riscv64") {
        println!("cargo:rustc-link-arg-bins=-T{dir}/riscv64.ld");
    }
    println!("cargo:rerun-if-changed=riscv64.ld");
}
