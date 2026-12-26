// SPDX-License-Identifier: BSD-2-Clause
//! `cargo xtask package`: the kernel, the loader and the Sway desktop as packages for `pkg(8)`
//! (docs/designs/pkgbase.md §3), in `build/<arch>/packages`:
//!
//! - `AbyssBSD-loader`: `/boot/abyss/loader.efi`, and the script that copies it to the EFI partition;
//! - `AbyssBSD-kernel`: the kernel, its modules and `linker.hints`, in [`bootproto::KERNEL_DIR`];
//! - `AbyssBSD-kernel-dbg`: their debug information, where FreeBSD puts it;
//! - `AbyssBSD-sway`: the Sway desktop's configuration and scripts (docs/designs/sway.md §3), from `desktop/sway`;
//! - `AbyssBSD-repository`: where the repository is public, and the key it is signed with, once there is one (§3.4).
//!
//! The files are staged and the manifests written on any host. Only `pkg` writes packages, so
//! `create.sh` beside them does the rest, here if this is FreeBSD.

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crypto::sha256;

use crate::arch::Arch;
use crate::build::{self, Images, Options};
use crate::cli::Args;
use crate::util::{self, Result};

/// Where a package's scripts are.
const SCRIPTS: &str = "tools/package";
const LOADER_DIR: &str = "/boot/abyss";
/// Where FreeBSD's `-dbg` packages put debug information.
const DEBUG_ROOT: &str = "/usr/lib/debug";
/// The repository's name, in `pkg`'s configuration and in what `pkg` notes of each package.
pub(crate) const REPOSITORY: &str = "AbyssBSD";
/// The public key of the published repository, in [`SCRIPTS`], once the owner has made one.
const PUBLIC_KEY: &str = "repository.pub";
/// Where the packages are published, one GitHub release for each major release and architecture
/// (`tools/package/publish.sh`). `pkg` puts the running system's major release in.
const PUBLISHED: &str =
    "https://github.com/JamesKane/AbyssBSD/releases/download/packages-${VERSION_MAJOR}-";
/// The directory of its keys on a system, as `pkg` wants it.
const KEYS: &str = "/usr/share/keys/abyssbsd";
/// The Sway desktop's files, and what of FreeBSD's it is made of (docs/designs/sway.md §2).
const SWAY: &str = "desktop/sway";
const SWAY_PACKAGES: &str = include_str!("../../desktop/sway/packages");

/// Makes the packages, and the repository, from what is beside it.
const CREATE: &str = r#"#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Makes the packages and their repository with pkg(8), on FreeBSD (cargo xtask package).
# usage: create.sh [KEY [DIR]]    KEY: the private RSA key that signs the repository
#                                 DIR: further packages to put in it
set -e
key=$(test -z "$1" || realpath "$1")
more=$(test -z "$2" || realpath "$2")
cd "$(dirname "$0")"
rm -rf repo
mkdir repo
for name in %NAMES%; do
	pkg -o ABI=%ABI% -o OSVERSION=%OSVERSION% create -M $name.manifest -p $name.plist -r $name -o repo
done
for p in ${more:+"$more"/*.pkg}; do
	# GitHub renames a file with a comma, which an epoch has.
	cp "$p" "repo/$(basename "$p" | tr , .)"
done
if [ -z "$key" ]; then
	pkg -o ABI=%ABI% -o OSVERSION=%OSVERSION% repo repo
	exit
fi
if [ -f repository.pub ] && ! openssl rsa -in "$key" -pubout 2> /dev/null | cmp -s - repository.pub; then
	echo "create.sh: $key is not the key that AbyssBSD-repository names" >&2
	exit 1
fi
pkg -o ABI=%ABI% -o OSVERSION=%OSVERSION% repo repo signing_command: sh sign.sh "$key"
"#;

pub(crate) fn cmd(mut args: Args) -> Result<()> {
    let arches = Arch::from_args(&mut args)?;
    let version = match args.take_value("--version")? {
        Some(v) if version_ok(&v) => v,
        Some(v) => return Err(format!("`{v}` is no version: digits, letters and dots").into()),
        None => next_version()?,
    };
    let key = args.take_value("--key")?;
    let more = args.take_value("--with")?;
    let public = args.take_value("--public")?.map(PathBuf::from);
    let url = args.take_value("--url")?;
    args.finish()?;
    let opts = Options {
        release: true,
        ktest: false,
    };
    for arch in arches {
        let mut published = Published::ours(arch);
        if let Some(key) = &public {
            published = Some(Published::with_key(arch, key.clone()));
        }
        if let (Some(p), Some(url)) = (&mut published, &url) {
            p.url.clone_from(url);
        }
        let dir = stage(arch, opts, &version, published.as_ref())?;
        if std::env::consts::OS == "freebsd" {
            create(&dir, key.as_deref(), more.as_deref())?;
            println!(
                "package: {} {version}: {}",
                arch,
                dir.join("repo").display()
            );
        } else {
            println!(
                "package: {} {version}: staged; run {} on FreeBSD",
                arch,
                dir.join("create.sh").display()
            );
        }
    }
    Ok(())
}

/// The packages of `arch` in an unsigned repository, on FreeBSD: its directory.
pub(crate) fn repository(arch: Arch, opts: Options) -> Result<PathBuf> {
    let dir = stage(arch, opts, &next_version()?, Published::ours(arch).as_ref())?;
    create(&dir, None, None)?;
    Ok(dir.join("repo"))
}

/// The same with the packages in `more`, signed with `key`, and with the package that names
/// `published`.
pub(crate) fn signed_repository(
    arch: Arch,
    opts: Options,
    published: &Published,
    key: &Path,
    more: &Path,
) -> Result<PathBuf> {
    let dir = stage(arch, opts, &next_version()?, Some(published))?;
    create(&dir, key.to_str(), more.to_str())?;
    Ok(dir.join("repo"))
}

fn create(dir: &Path, key: Option<&str>, more: Option<&str>) -> Result<()> {
    util::run(
        Command::new("sh")
            .arg(dir.join("create.sh"))
            .arg(key.unwrap_or(""))
            .arg(more.unwrap_or("")),
    )
}

/// The package that names the published repository, as a line for the installer's list; nothing
/// while there is no key.
pub(crate) fn public_package() -> &'static str {
    if util::root().join(SCRIPTS).join(PUBLIC_KEY).is_file() {
        "AbyssBSD-repository\n"
    } else {
        ""
    }
}

/// Where the repository is, for the systems that use it, and its public key.
pub(crate) struct Published {
    pub(crate) url: String,
    pub(crate) key: PathBuf,
}

impl Published {
    /// The project's own, once it has a key.
    fn ours(arch: Arch) -> Option<Self> {
        let key = util::root().join(SCRIPTS).join(PUBLIC_KEY);
        key.is_file().then(|| Self::with_key(arch, key))
    }

    fn with_key(arch: Arch, key: PathBuf) -> Self {
        Self {
            url: format!("{PUBLISHED}{}", arch.freebsd_name()),
            key,
        }
    }

    /// `pkg`'s configuration. The priority is above FreeBSD's repositories' (0): where both have a
    /// package `pkg` takes ours, also when FreeBSD's is newer.
    fn conf(&self) -> String {
        format!(
            "# AbyssBSD's packages. To change this, make /usr/local/etc/pkg/repos/{REPOSITORY}.conf, for example with\n\
             #   {REPOSITORY}: {{ enabled: no }}\n\
             {REPOSITORY}: {{\n  url: \"{}\",\n  mirror_type: \"none\",\n  signature_type: \"fingerprints\",\n  \
             fingerprints: \"{KEYS}\",\n  priority: 10,\n  enabled: yes\n}}\n",
            self.url
        )
    }

    /// The key as `pkg` keeps the ones it trusts.
    fn fingerprint(&self) -> Result<String> {
        let key = fs::read(&self.key).map_err(|e| format!("{}: {e}", self.key.display()))?;
        if !key.starts_with(b"-----BEGIN PUBLIC KEY-----\n") {
            return Err(format!("{} is no public key", self.key.display()).into());
        }
        let sum: String = sha256::digest(&key)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(format!("function: \"sha256\"\nfingerprint: \"{sum}\"\n"))
    }
}

/// The FreeBSD release, then the time in minutes: a later build is a later version.
fn next_version() -> Result<String> {
    let minutes = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs()
        / 60;
    Ok(format!("{}.{minutes}", abi::freebsd_release!()))
}

/// Whether `v` is a version `pkg` takes as one word, without its own signs (`-`, `_`, `,`).
fn version_ok(v: &str) -> bool {
    v.starts_with(|c: char| c.is_ascii_digit())
        && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
}

/// `FreeBSD:15:amd64`, the ABI of the release's packages.
pub(crate) fn abi_string(arch: Arch) -> String {
    let release = abi::freebsd_release!();
    let major = release.split_once('.').map_or(release, |(major, _)| major);
    format!("FreeBSD:{major}:{}", arch.freebsd_name())
}

/// One package: its files under a root of its own, and what its manifest says.
struct Package {
    name: &'static str,
    comment: &'static str,
    desc: &'static str,
    vital: bool,
    deps: &'static [&'static str],
    /// Packages of FreeBSD's ports it needs, any version: names and categories.
    ports: Vec<(&'static str, &'static str)>,
    /// `pkg`'s name for a script, and the file in [`SCRIPTS`].
    scripts: &'static [(&'static str, &'static str)],
    root: PathBuf,
    /// Paths on the installed system, and modes.
    files: Vec<(String, u32)>,
    /// Directories of ours alone.
    dirs: Vec<String>,
}

impl Package {
    fn add(&mut self, from: &Path, to: String, mode: u32) -> Result<()> {
        let at = self.root.join(to.trim_start_matches('/'));
        if let Some(parent) = at.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(from, &at).map_err(|e| format!("{}: {e}", from.display()))?;
        fs::set_permissions(&at, fs::Permissions::from_mode(mode))?;
        self.files.push((to, mode));
        Ok(())
    }

    /// The files below `from`, below `to`, in the order of their names.
    fn add_tree(&mut self, from: &Path, to: &str, mode: u32) -> Result<()> {
        let mut entries = fs::read_dir(from)
            .map_err(|e| format!("{}: {e}", from.display()))?
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for e in entries {
            let to = format!("{to}/{}", e.file_name().to_string_lossy());
            if e.file_type()?.is_dir() {
                self.add_tree(&e.path(), &to, mode)?;
            } else {
                self.add(&e.path(), to, mode)?;
            }
        }
        Ok(())
    }

    /// `pkg create`'s list of files.
    fn plist(&self) -> String {
        let mut out = String::new();
        for (path, mode) in &self.files {
            let _ = writeln!(out, "@(root,wheel,{mode:04o},) {path}");
        }
        for dir in &self.dirs {
            let _ = writeln!(out, "@dir(root,wheel,0755,) {dir}");
        }
        out
    }

    /// The manifest, in JSON, which is UCL too.
    fn manifest(&self, version: &str) -> Result<String> {
        let deps: Vec<String> = self
            .deps
            .iter()
            .map(|d| {
                format!(
                    "{}: {{ \"origin\": {}, \"version\": {} }}",
                    json(d),
                    json(&format!("base/{d}")),
                    json(version)
                )
            })
            .chain(self.ports.iter().map(|(name, category)| {
                format!(
                    "{}: {{ \"origin\": {}, \"version\": \"0\" }}",
                    json(name),
                    json(&format!("{category}/{name}"))
                )
            }))
            .collect();
        let mut scripts = Vec::new();
        for (when, file) in self.scripts {
            let path = util::root().join(SCRIPTS).join(file);
            let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            scripts.push(format!("{}: {}", json(when), json(&text)));
        }
        Ok(format!(
            "{{\n\"name\": {},\n\"origin\": {},\n\"version\": {},\n\"comment\": {},\n\
             \"desc\": {},\n\"maintainer\": \"root@localhost\",\n\"www\": \"https://www.freebsd.org\",\n\
             \"prefix\": \"/\",\n\"categories\": [ \"base\" ],\n\"licenselogic\": \"single\",\n\
             \"licenses\": [ \"BSD2CLAUSE\" ],\n\"vital\": {},\n\"deps\": {{ {} }},\n\
             \"scripts\": {{ {} }}\n}}\n",
            json(self.name),
            json(&format!("base/{}", self.name)),
            json(version),
            json(self.comment),
            json(self.desc),
            self.vital,
            deps.join(", "),
            scripts.join(",\n")
        ))
    }
}

/// `s` as a JSON string.
fn json(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Builds `arch` and lays the packages out; the directory they are in.
fn stage(
    arch: Arch,
    opts: Options,
    version: &str,
    published: Option<&Published>,
) -> Result<PathBuf> {
    let images = build::all(arch, opts)?;
    let dir = util::root()
        .join("build")
        .join(arch.to_string())
        .join("packages");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let mut packages = vec![
        loader(&dir, &images)?,
        kernel(&dir, &images)?,
        debug(&dir, &images)?,
        sway(&dir)?,
    ];
    if let Some(published) = published {
        packages.push(repository_package(&dir, published)?);
        fs::copy(&published.key, dir.join(PUBLIC_KEY))?;
    }
    fs::copy(
        util::root().join(SCRIPTS).join("sign.sh"),
        dir.join("sign.sh"),
    )?;
    for p in &packages {
        fs::write(
            dir.join(format!("{}.manifest", p.name)),
            p.manifest(version)?,
        )?;
        fs::write(dir.join(format!("{}.plist", p.name)), p.plist())?;
    }
    let names: Vec<&str> = packages.iter().map(|p| p.name).collect();
    let create = CREATE
        .replace("%NAMES%", &names.join(" "))
        .replace("%ABI%", &abi_string(arch))
        .replace("%OSVERSION%", &abi::sysctl::identity::OSRELDATE.to_string());
    fs::write(dir.join("create.sh"), create)?;
    Ok(dir)
}

fn loader(dir: &Path, images: &Images) -> Result<Package> {
    let mut p = Package {
        name: "AbyssBSD-loader",
        comment: "AbyssBSD boot loader",
        desc: "AbyssBSD's UEFI boot loader, and install-loader, which copies it to the EFI partition.",
        vital: true,
        deps: &[],
        ports: Vec::new(),
        scripts: &[("post-install", "loader-post-install.sh")],
        root: dir.join("AbyssBSD-loader"),
        files: Vec::new(),
        dirs: vec![LOADER_DIR.to_owned()],
    };
    p.add(&images.loader, format!("{LOADER_DIR}/loader.efi"), 0o555)?;
    let script = util::root().join(SCRIPTS).join("install-loader.sh");
    p.add(&script, format!("{LOADER_DIR}/install-loader"), 0o555)?;
    Ok(p)
}

fn kernel(dir: &Path, images: &Images) -> Result<Package> {
    let own = bootproto::KERNEL_DIR;
    let mut p = Package {
        name: "AbyssBSD-kernel",
        comment: "AbyssBSD kernel",
        desc: "AbyssBSD's kernel and its modules, beside whatever kernel of FreeBSD's is installed.",
        vital: true,
        deps: &["AbyssBSD-loader"],
        ports: Vec::new(),
        scripts: &[
            ("pre-install", "kernel-pre-install.sh"),
            ("post-install", "kernel-post-install.sh"),
        ],
        root: dir.join("AbyssBSD-kernel"),
        files: Vec::new(),
        dirs: vec![own.to_owned()],
    };
    let stripped = dir.join("kernel.stripped");
    util::run(
        Command::new(crate::module::tool("rust-objcopy")?)
            .arg("--strip-debug")
            .arg(&images.kernel)
            .arg(&stripped),
    )?;
    p.add(&stripped, format!("{own}/kernel"), 0o555)?;
    fs::remove_file(&stripped)?;
    for (module, path) in images.modules.iter().filter(|(m, _)| !m.test) {
        p.add(path, format!("{own}/{}.ko", module.name), 0o555)?;
    }
    let hints = crate::module::HINTS;
    p.add(
        &images.kernel.with_file_name(hints),
        format!("{own}/{hints}"),
        0o444,
    )?;
    Ok(p)
}

fn debug(dir: &Path, images: &Images) -> Result<Package> {
    let at = format!("{DEBUG_ROOT}{}", bootproto::KERNEL_DIR);
    let mut p = Package {
        name: "AbyssBSD-kernel-dbg",
        comment: "AbyssBSD kernel (debugging symbols)",
        desc: "The debug information of AbyssBSD's kernel and its modules.",
        vital: false,
        deps: &["AbyssBSD-kernel"],
        ports: Vec::new(),
        scripts: &[],
        root: dir.join("AbyssBSD-kernel-dbg"),
        files: Vec::new(),
        dirs: vec![at.clone()],
    };
    p.add(&images.kernel, format!("{at}/kernel.debug"), 0o444)?;
    for (module, path) in images.modules.iter().filter(|(m, _)| !m.test) {
        p.add(
            &path.with_extension("ko.debug"),
            format!("{at}/{}.ko.debug", module.name),
            0o444,
        )?;
    }
    Ok(p)
}

/// What makes a system use the published repository. A new key or place reaches it as an upgrade.
fn repository_package(dir: &Path, published: &Published) -> Result<Package> {
    let mut p = Package {
        name: "AbyssBSD-repository",
        comment: "AbyssBSD package repository: its place and its key",
        desc: "Has pkg take AbyssBSD's packages, and where FreeBSD has them too, ours before FreeBSD's.",
        vital: false,
        deps: &[],
        ports: Vec::new(),
        scripts: &[],
        root: dir.join("AbyssBSD-repository"),
        files: Vec::new(),
        dirs: vec![
            format!("{KEYS}/trusted"),
            format!("{KEYS}/revoked"),
            KEYS.to_owned(),
        ],
    };
    for d in &p.dirs {
        fs::create_dir_all(p.root.join(d.trim_start_matches('/')))?;
    }
    let text = dir.join("text");
    for (contents, to) in [
        (published.conf(), format!("/etc/pkg/{REPOSITORY}.conf")),
        (published.fingerprint()?, format!("{KEYS}/trusted/packages")),
    ] {
        fs::write(&text, contents)?;
        p.add(&text, to, 0o444)?;
    }
    fs::remove_file(&text)?;
    Ok(p)
}

/// The names and categories in [`SWAY_PACKAGES`].
fn sway_packages() -> impl Iterator<Item = (&'static str, &'static str)> {
    SWAY_PACKAGES
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('/'))
        .map(|(category, name)| (name, category))
}

/// The Sway desktop: the same files for each architecture, and for FreeBSD's kernel too.
fn sway(dir: &Path) -> Result<Package> {
    let share = "/usr/local/share/abyss-sway";
    let mut p = Package {
        name: "AbyssBSD-sway",
        comment: "Sway desktop: session, configuration and scripts",
        desc: "A Sway desktop from FreeBSD's packages. A login on ttyv0 starts it for a user in group video, \
               with seatd_enable=YES and sway_login_enable=YES in rc.conf. A user's own files in ~/.config are used \
               instead of those in /usr/local/share/abyss-sway.",
        vital: false,
        deps: &[],
        ports: sway_packages().collect(),
        scripts: &[],
        root: dir.join("AbyssBSD-sway"),
        files: Vec::new(),
        dirs: Vec::new(),
    };
    let from = util::root().join(SWAY);
    for (sub, to, mode) in [
        ("bin", "/usr/local/bin", 0o555),
        ("profile.d", "/usr/local/etc/profile.d", 0o444),
        ("share", share, 0o444),
    ] {
        p.add_tree(&from.join(sub), to, mode)?;
    }
    // `share`'s directories are ours alone, inner ones first.
    let mut dirs: Vec<String> = p
        .files
        .iter()
        .filter_map(|(f, _)| f.rsplit_once('/').map(|(d, _)| d.to_owned()))
        .filter(|d| d.starts_with(share))
        .chain([share.to_owned()])
        .collect();
    dirs.sort_unstable_by(|a, b| b.cmp(a));
    dirs.dedup();
    p.dirs = dirs;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_one_word_and_grow() {
        assert!(version_ok("15.2.29000000"));
        for bad in ["", "15.2-1", "15.2_1", "15.2,1", "v15", "15 2", "15;x"] {
            assert!(!version_ok(bad), "{bad}");
        }
        assert!(version_ok(&next_version().unwrap()));
    }

    #[test]
    fn manifest_carries_scripts_whole() {
        let p = Package {
            name: "AbyssBSD-kernel",
            comment: "a \"kernel\"",
            desc: "d",
            vital: true,
            deps: &["AbyssBSD-loader"],
            ports: vec![("sway", "x11-wm")],
            scripts: &[("pre-install", "kernel-pre-install.sh")],
            root: PathBuf::new(),
            files: vec![("/boot/kernel.ABYSSBSD/kernel".into(), 0o555)],
            dirs: vec!["/boot/kernel.ABYSSBSD".into()],
        };
        let m = p.manifest("15.2.1").unwrap();
        assert!(m.contains(r#""comment": "a \"kernel\"""#));
        assert!(m.contains(
            r#""AbyssBSD-loader": { "origin": "base/AbyssBSD-loader", "version": "15.2.1" }"#
        ));
        assert!(m.contains(r#""sway": { "origin": "x11-wm/sway", "version": "0" }"#));
        let script =
            fs::read_to_string(util::root().join(SCRIPTS).join("kernel-pre-install.sh")).unwrap();
        assert!(m.contains(&json(&script)));
        assert_eq!(json("a\tb\\\n\u{1}"), "\"a\\tb\\\\\\n\\u0001\"");
        assert_eq!(
            p.plist(),
            "@(root,wheel,0555,) /boot/kernel.ABYSSBSD/kernel\n@dir(root,wheel,0755,) /boot/kernel.ABYSSBSD\n"
        );
    }

    /// Its files are where the session looks for them, and only its own directories go with it.
    #[test]
    fn sway_is_whole() {
        let dir = util::root().join("build/tmp/package-sway-test");
        let _ = fs::remove_dir_all(&dir);
        let p = sway(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        let has = |f: &str, m: u32| p.files.contains(&(f.to_owned(), m));
        assert!(has("/usr/local/bin/abyss-sway", 0o555));
        assert!(has("/usr/local/etc/profile.d/abyss-sway.sh", 0o444));
        assert!(has("/usr/local/share/abyss-sway/sway/config", 0o444));
        assert!(p.ports.contains(&("firefox", "www")) && p.ports.len() == 23);
        assert_eq!(p.dirs.last().unwrap(), "/usr/local/share/abyss-sway");
        assert!(
            p.dirs
                .contains(&"/usr/local/share/abyss-sway/waybar".to_owned())
        );
        assert!(!p.dirs.iter().any(|d| d.ends_with("profile.d")));
    }

    /// `pkg` finds the place, the key and ours first.
    #[test]
    fn repository_is_named() {
        let dir = util::root().join("build/tmp/package-repository-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let key = dir.join("k.pub");
        fs::write(
            &key,
            "-----BEGIN PUBLIC KEY-----\nAA==\n-----END PUBLIC KEY-----\n",
        )
        .unwrap();
        let published = Published::with_key(Arch::X86_64, key.clone());
        let p = repository_package(&dir, &published).unwrap();
        let conf = fs::read_to_string(p.root.join("etc/pkg/AbyssBSD.conf")).unwrap();
        let print =
            fs::read_to_string(p.root.join("usr/share/keys/abyssbsd/trusted/packages")).unwrap();
        assert!(conf.contains("/download/packages-${VERSION_MAJOR}-amd64\",\n"));
        assert!(conf.contains("\n  priority: 10,\n") && conf.contains("\nAbyssBSD: {\n"));
        assert_eq!(
            print.len(),
            "function: \"sha256\"\nfingerprint: \"\"\n".len() + 64
        );
        assert_eq!(p.files.len(), 2);
        fs::write(&key, "-----BEGIN PRIVATE KEY-----\n").unwrap();
        assert!(repository_package(&dir, &published).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The scripts name the kernel's directory themselves.
    #[test]
    fn scripts_know_the_directory() {
        let dir = util::root().join(SCRIPTS);
        let pre = fs::read_to_string(dir.join("kernel-pre-install.sh")).unwrap();
        assert!(pre.contains(&format!(
            "own={}\n",
            &bootproto::KERNEL_DIR["/boot/".len()..]
        )));
    }
}
