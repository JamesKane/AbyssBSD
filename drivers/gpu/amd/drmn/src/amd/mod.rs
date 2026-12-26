// SPDX-License-Identifier: BSD-2-Clause
//! AMD behind `drmn`, by generation: [`rdna2`] (the Ryzen 7000 integrated
//! Radeon), [`navi`] (the Radeon RX 6750 XT) and [`si`] (Southern Islands: the Mac Pro's FirePro D700s). They
//! share nothing here; what they share is in `amdgpu`.

pub(crate) mod gate;
pub(crate) mod navi;
pub(crate) mod rdna2;
pub(crate) mod render;
pub(crate) mod si;
pub(crate) mod vram;

/// The GPU's video BIOS from the ACPI `VFCT` table, where the platform's
/// firmware put a copy.
pub(crate) fn video_bios(gpu: &vgapci::Aperture) -> Option<alloc::vec::Vec<u8>> {
    let vfct = bus::manager().acpi_table(*b"VFCT")?;
    let function = &gpu.pci().function;
    let (a, ident) = (function.addr, function.header.ident);
    amdgpu::vbios::vfct_image(
        &vfct,
        amdgpu::vbios::Function {
            vendor: ident.vendor,
            device: ident.device,
            bus: u32::from(a.bus),
            dev: u32::from(a.slot),
            func: u32::from(a.function),
        },
    )
    .ok()
}

/// Logs the state of an encoder's sound.
pub(crate) fn log_sound(
    encoder: u8,
    state: &[(&'static str, u32)],
    log: &dyn Fn(core::fmt::Arguments<'_>),
) {
    use core::fmt::Write as _;
    let mut line = alloc::string::String::new();
    for (name, value) in state {
        // Writing to a string does not fail.
        let _ = write!(line, " {name}={value:#x}");
    }
    log(format_args!("sound of encoder {encoder}:{line}"));
}

/// Logs a video BIOS in hex, 64 bytes a line, to keep a copy for tests.
pub(crate) fn log_video_bios(image: &[u8], log: &dyn Fn(core::fmt::Arguments<'_>)) {
    log(format_args!("VBIOS: {} bytes", image.len()));
    for (i, line) in image.chunks(64).enumerate() {
        let mut text = alloc::string::String::new();
        for b in line {
            use core::fmt::Write as _;
            let _ = write!(text, "{b:02x}");
        }
        log(format_args!("VBIOS: {:05x}: {text}", i * 64));
    }
}
