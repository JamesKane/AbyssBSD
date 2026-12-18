// SPDX-License-Identifier: BSD-2-Clause
//! The loader's configuration: `nextboot(8)`'s file, in the syntax of
//! `loader.conf(5)`, and the settings the kernel is started with.
//!
//! `nextboot` writes `/boot/nextboot.conf`: the line
//! `nextboot_enable="YES"`, then one `name="value"` line per setting. The
//! loader overwrites the first line with [`DISABLED`] before it uses the
//! rest, so the settings last one boot.
//!
//! The file is untrusted: values are limited to printable ASCII, and a
//! line that is not a setting is counted and left out.
//!
//! Behavior reference: sbin/reboot/reboot.c (`write_nextboot`),
//! stand/lua/config.lua (`config.parse`, `checkNextboot`,
//! `config.loadKernel`), sys/kern/subr_boot.c (`boot_parse_cmdline`).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// The first bytes of a file that is on.
pub const ENABLED: &[u8; 21] = b"nextboot_enable=\"YES\"";
/// What replaces them: FreeBSD's loader's text, the space standing in for
/// the longer word's last character.
pub const DISABLED: &[u8; 21] = b"nextboot_enable=\"NO\" ";

/// `loader.conf`'s `module_path`, searched after the kernel's directory.
const MODULE_PATH: &str = "/boot/modules;/boot/firmware;/boot/dtb;/boot/dtb/overlays";

/// Names and their values, in the order set.
pub type Vars = Vec<(String, String)>;

/// The settings in `text`, and how many lines are not settings.
#[must_use]
pub fn parse(text: &[u8]) -> (Vars, usize) {
    let mut vars = Vars::new();
    let mut malformed = 0;
    for line in text.split(|&b| b == b'\n') {
        let line = line.trim_ascii();
        if line.is_empty() || line[0] == b'#' {
            continue;
        }
        match setting(line) {
            Some(v) => vars.push(v),
            None => malformed += 1,
        }
    }
    (vars, malformed)
}

/// `name="value"` or `name=word`, with a comment after it or nothing.
fn setting(line: &[u8]) -> Option<(String, String)> {
    let line = core::str::from_utf8(line).ok()?;
    let (name, rest) = line.split_once('=')?;
    let name = name.trim_ascii_end();
    let in_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) || !name.chars().all(in_name) {
        return None;
    }
    let rest = rest.trim_ascii_start();
    let (value, after) = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => {
            let end = rest.find(|c| !in_name(c)).unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            rest.split_at(end)
        }
    };
    let after = after.trim_ascii_start();
    if !after.is_empty() && !after.starts_with('#') {
        return None;
    }
    Some((name.to_string(), unescape(value)?))
}

/// The value with each `\x` made `x`. `None` for what cannot be handed to
/// the kernel, and for an unescaped `$`: FreeBSD's loader puts another
/// variable there, which nothing here needs.
fn unescape(value: &str) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        let c = match c {
            '$' => return None,
            '\\' => chars.next()?,
            c => c,
        };
        if c != ' ' && !c.is_ascii_graphic() {
            return None;
        }
        out.push(c);
    }
    Some(out)
}

/// The variables that kernel options (`-s -v`, or `name=value` words)
/// stand for.
#[must_use]
pub fn options(text: &str) -> Vars {
    let mut vars = Vars::new();
    let mut set = |name: &str, value: &str| vars.push((name.to_string(), value.to_string()));
    for word in text.split_ascii_whitespace() {
        let Some(letters) = word.strip_prefix('-') else {
            match word.split_once('=') {
                Some(("", _)) => {}
                Some((name, value)) => set(name, value),
                None => set(word, "1"),
            }
            continue;
        };
        for (i, letter) in letters.char_indices() {
            let name = match letter {
                'a' => "boot_askname",
                'C' => "boot_cdrom",
                'd' => "boot_ddb",
                'D' => "boot_multicons",
                'g' => "boot_gdb",
                'h' => "boot_serial",
                'm' => "boot_mute",
                'M' => "boot_mutemsgs",
                'p' => "boot_pause",
                'r' => "boot_dfltroot",
                's' => "boot_single",
                'v' => "boot_verbose",
                // The rest of the word is the speed.
                'S' => {
                    set("comconsole_speed", &letters[i + 1..]);
                    break;
                }
                _ => continue,
            };
            set(name, "YES");
        }
    }
    vars
}

/// The modules `loader.conf` asks for: each `name_load="YES"` (the last setting of a name
/// counts), in the order first set.
#[must_use]
pub fn module_names(vars: &Vars) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (var, _) in vars {
        let Some(module) = var.strip_suffix("_load").filter(|m| !m.is_empty()) else {
            continue;
        };
        let last = vars
            .iter()
            .rev()
            .find(|(n, _)| n == var)
            .map(|(_, v)| v.as_str());
        if last.is_some_and(|v| v.eq_ignore_ascii_case("yes")) && !out.iter().any(|m| m == module) {
            out.push(module.to_string());
        }
    }
    out
}

/// The files that may hold module `name`, in the order to try them: its file name (`zfs.ko`) in
/// each directory of `module_path`.
#[must_use]
pub fn module_files(name: &str, module_path: &str) -> Vec<String> {
    let file = if name.ends_with(".ko") {
        name.to_string()
    } else {
        format!("{name}.ko")
    };
    module_path
        .split(';')
        .filter(|d| !d.is_empty())
        .map(|d| format!("{}/{file}", d.trim_end_matches('/')))
        .collect()
}

/// The places `kernel` may name, in the order to try them: the file, and
/// the directory its modules are in, if it names one.
#[must_use]
pub fn kernel_paths(kernel: &str) -> [(String, Option<String>); 3] {
    let dir = |d: String| (format!("{d}/kernel"), Some(d));
    [
        dir(format!("/boot/{kernel}")),
        dir(kernel.to_string()),
        (kernel.to_string(), None),
    ]
}

/// What the kernel is started with: its command line, and the variables
/// that go to its environment only. A name is set in one of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Flags, and `name=value` words.
    pub cmdline: Vec<u8>,
    env: Vars,
}

impl Settings {
    /// Those of a command line.
    #[must_use]
    pub fn new(cmdline: &[u8]) -> Self {
        Self {
            cmdline: cmdline.trim_ascii().to_vec(),
            env: Vars::new(),
        }
    }

    /// The value of `name`. On the command line the first counts, as in
    /// the kernel (`boot::value`).
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        let env = self.env.iter().find(|(n, _)| n == name);
        env.map(|(_, v)| v.as_bytes()).or_else(|| {
            self.cmdline
                .split(u8::is_ascii_whitespace)
                .find_map(|w| w.strip_prefix(name.as_bytes())?.strip_prefix(b"="))
        })
    }

    /// Sets `name`, whatever it was. A value of one word goes on the
    /// command line, where the kernel looks for its tunables.
    pub fn set(&mut self, name: &str, value: &str) {
        if value.is_empty() || value.contains(|c: char| c.is_ascii_whitespace()) {
            self.set_env(name, value);
            return;
        }
        self.unset(name);
        if !self.cmdline.is_empty() {
            self.cmdline.push(b' ');
        }
        self.cmdline.extend_from_slice(name.as_bytes());
        self.cmdline.push(b'=');
        self.cmdline.extend_from_slice(value.as_bytes());
    }

    /// Sets `name` in the environment only.
    pub fn set_env(&mut self, name: &str, value: &str) {
        self.unset(name);
        self.env.push((name.to_string(), value.to_string()));
    }

    /// Sets each of a file's `vars`, and what a `kernel_options` among
    /// them asks.
    pub fn apply(&mut self, vars: &Vars) {
        for (name, value) in vars.iter().filter(|(n, _)| n != "nextboot_enable") {
            self.set(name, value);
        }
        let last = vars.iter().rev().find(|(n, _)| n == "kernel_options");
        for (name, value) in last.map(|(_, v)| options(v)).unwrap_or_default() {
            self.set(&name, &value);
        }
    }

    /// Records the kernel file taken, and has its modules looked for in
    /// `dir` first.
    pub fn set_kernel(&mut self, file: &str, dir: Option<&str>) {
        let rest = self
            .get("module_path")
            .map_or(MODULE_PATH.into(), String::from_utf8_lossy);
        let path = match dir {
            Some(dir) => format!("{dir};{rest}"),
            None => rest.into_owned(),
        };
        self.set_env("module_path", &path);
        self.set_env("kernelname", file);
    }

    /// The environment as the kernel takes it: `name=value` strings, each
    /// NUL-terminated.
    #[must_use]
    pub fn env(&self) -> Vec<u8> {
        self.env
            .iter()
            .flat_map(|(n, v)| format!("{n}={v}\0").into_bytes())
            .collect()
    }

    /// Takes `name` away: its settings, and the bare flag.
    fn unset(&mut self, name: &str) {
        self.env.retain(|(n, _)| n != name);
        let is_it = |w: &[u8]| {
            w.strip_prefix(name.as_bytes())
                .is_some_and(|r| r.is_empty() || r[0] == b'=')
        };
        let words: Vec<&[u8]> = self
            .cmdline
            .split(u8::is_ascii_whitespace)
            .filter(|w| !w.is_empty() && !is_it(w))
            .collect();
        self.cmdline = words.join(&b' ');
    }
}

#[cfg(test)]
mod tests;
