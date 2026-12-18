// SPDX-License-Identifier: BSD-2-Clause

use alloc::vec;

use super::*;

fn vars(list: &[(&str, &str)]) -> Vars {
    list.iter()
        .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
        .collect()
}

/// As `nextboot -k kernel.test -o "-s -v" -e hw.physmem=2G` writes it.
const FILE: &[u8] = b"nextboot_enable=\"YES\"\nhw.physmem=\"2G\"\n\
    kernel_options=\"-s -v\"\nkernel=\"kernel.test\"\n";

#[test]
fn nextboots_file_is_read() {
    let want = vars(&[
        ("nextboot_enable", "YES"),
        ("hw.physmem", "2G"),
        ("kernel_options", "-s -v"),
        ("kernel", "kernel.test"),
    ]);
    assert_eq!(parse(FILE), (want, 0));
    assert!(FILE.starts_with(ENABLED));
}

#[test]
fn switching_off_changes_the_first_line_only() {
    let mut off = FILE.to_vec();
    off[..DISABLED.len()].copy_from_slice(DISABLED);
    let (got, malformed) = parse(&off);
    assert_eq!(malformed, 0);
    assert_eq!(got[0], ("nextboot_enable".into(), "NO".into()));
    assert_eq!(got[1..], parse(FILE).0[1..]);
}

#[test]
fn loader_conf_syntax() {
    let ok = |line: &str, name: &str, value: &str| {
        assert_eq!(
            parse(line.as_bytes()),
            (vars(&[(name, value)]), 0),
            "{line}"
        );
    };
    ok("a=b", "a", "b");
    ok("  a.b-c_1 = \"x y\"  # why", "a.b-c_1", "x y");
    ok("a=\"\"", "a", "");
    ok("a=\"C:\\\\x\\$y\"", "a", "C:\\x$y");
    ok("a=word # why", "a", "word");
    assert_eq!(parse(b"\n# a comment\n\t\n"), (Vars::new(), 0));
}

#[test]
fn what_is_not_a_setting_is_left_out() {
    for line in [
        &b"a"[..],
        b"=b",
        b"-a=b",
        b"a b=c",
        b"a=",
        b"a=\"open",
        b"a=\"b\" c",
        b"a=b c",
        b"a=\"$b\"",
        b"a=\"b\\\"",
        b"a=\"\x01\"",
        b"a=\"\xc3\xa9\"",
        b"a=\"\xff\"",
        b"\0\0\0\0",
    ] {
        let text = [line, b"\nok=1\n"].concat();
        assert_eq!(parse(&text), (vars(&[("ok", "1")]), 1), "{line:?}");
    }
}

#[test]
fn kernel_options_become_variables() {
    assert_eq!(
        options("-sv  -S115200 hw.x=3 abyss.y =z -q"),
        vars(&[
            ("boot_single", "YES"),
            ("boot_verbose", "YES"),
            ("comconsole_speed", "115200"),
            ("hw.x", "3"),
            ("abyss.y", "1"),
        ])
    );
}

#[test]
fn nextboots_settings_win_over_the_command_line() {
    let mut s = Settings::new(b" boot_serial=YES hw.physmem=8G kaslr=0\n");
    s.apply(&parse(FILE).0);
    assert_eq!(s.get("hw.physmem"), Some(&b"2G"[..]));
    assert_eq!(s.get("boot_single"), Some(&b"YES"[..]));
    assert_eq!(
        core::str::from_utf8(&s.cmdline).unwrap(),
        "boot_serial=YES kaslr=0 hw.physmem=2G kernel=kernel.test \
         boot_single=YES boot_verbose=YES"
    );
    // Two words cannot go on the command line.
    assert_eq!(s.env(), b"kernel_options=-s -v\0");
}

#[test]
fn a_name_is_set_in_one_place() {
    let mut s = Settings::new(b"flag a=1 ab=2");
    s.set("a", "two words");
    assert_eq!(s.cmdline, b"flag ab=2");
    s.set("a", "3");
    s.set("flag", "0");
    assert_eq!(s.cmdline, b"ab=2 a=3 flag=0");
    assert!(s.env().is_empty());
    assert_eq!(s.get("a"), Some(&b"3"[..]));
    assert_eq!(s.get("b"), None);
}

#[test]
fn modules_come_from_the_kernels_directory() {
    let mut s = Settings::new(b"");
    s.set_kernel("/boot/kernel.test/kernel", Some("/boot/kernel.test"));
    assert_eq!(
        s.env(),
        b"module_path=/boot/kernel.test;/boot/modules;/boot/firmware;/boot/dtb;\
          /boot/dtb/overlays\0kernelname=/boot/kernel.test/kernel\0"
    );
    let mut s = Settings::new(b"module_path=/mine");
    s.set_kernel("/boot/kernel/kernel", Some("/boot/kernel"));
    assert_eq!(s.get("module_path"), Some(&b"/boot/kernel;/mine"[..]));
    assert!(s.cmdline.is_empty());
}

#[test]
fn a_kernel_is_a_directory_in_boot_or_a_path() {
    let files: Vec<String> = kernel_paths("kernel.test")
        .into_iter()
        .map(|p| p.0)
        .collect();
    assert_eq!(
        files,
        vec![
            "/boot/kernel.test/kernel",
            "kernel.test/kernel",
            "kernel.test"
        ]
    );
}

#[test]
fn modules_asked_for() {
    let v = vars(&[
        ("zfs_load", "YES"),
        ("if_foo_load", "no"),
        ("autoboot_delay", "0"),
        ("if_bar_load", "yes"),
        ("if_foo_load", "YES"),
        ("zfs_load", "NO"),
        ("_load", "YES"),
    ]);
    assert_eq!(module_names(&v), ["if_foo", "if_bar"]);
    assert_eq!(
        module_files("zfs", "/boot/kernel;/boot/modules/;"),
        ["/boot/kernel/zfs.ko", "/boot/modules/zfs.ko"]
    );
    assert_eq!(module_files("a.ko", "/m"), ["/m/a.ko"]);
}
