// SPDX-License-Identifier: BSD-2-Clause
//! `cargo xtask fetch-base --packages`: FreeBSD's base system from its packages
//! (docs/designs/pkgbase.md §4), on any host.
//!
//! `packages/repo` beside `base.txz` is a mirror, of the sets asked for, that `pkg` can use by
//! itself: the catalogue as signed, and the packages. The signature is checked against FreeBSD's
//! key, and each package against the catalogue. `packages/root` has their files, and
//! `packages/root.mtree` the owners, modes and flags that an unprivileged unpacking loses.
//!
//! No install script has run on that tree: it lacks what they make (`/etc/pwd.db`, the links in
//! `/etc/ssl/certs`, `pkg`'s own database). [`install`] has `pkg` install the mirror's packages.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use crypto::sha256;

use crate::arch::Arch;
use crate::image::mtree_name;
use crate::json::{self, Value};
use crate::util::{self, Result};

/// What `base.txz` has but for FreeBSD's tests, and `pkg`, which a system of packages needs to
/// change itself (as in FreeBSD's own images, `release/tools/vmimage.subr`).
pub(crate) const BASE: &str = "FreeBSD-set-minimal,FreeBSD-set-base,pkg";

/// One release's packages, and the directory beside `base.txz` they are kept in.
pub(crate) struct Mirror {
    dir: &'static str,
    release: &'static str,
    osreldate: i32,
    /// Packages the mirror has besides the sets, and the unpacked root has not.
    carried: &'static [&'static str],
}

/// The release this tree is for. It carries what `pkg` has to find when a port needs it:
/// `llvm19`, which Mesa brings, has sanitizer libraries that need the 32-bit C library.
pub(crate) const THIS: Mirror = Mirror {
    dir: "packages",
    release: abi::freebsd_release!(),
    osreldate: abi::sysctl::identity::OSRELDATE,
    carried: &["FreeBSD-clibs-lib32"],
};

/// FreeBSD's kernel, which a system may have beside ours.
pub(crate) const FREEBSD_KERNEL: &str = "FreeBSD-kernel-generic";

/// The release before it, for the upgrade cases to start from.
pub(crate) const BEFORE: Mirror = Mirror {
    dir: "packages-before",
    release: "15.1",
    osreldate: 1_501_000,
    carried: &[FREEBSD_KERNEL],
};

/// [`THIS`] release again, with what an upgrade from [`BEFORE`] may ask for.
pub(crate) const AFTER: Mirror = Mirror {
    dir: "packages-after",
    carried: &[FREEBSD_KERNEL],
    ..THIS
};

/// SHA-256 of the public keys that may sign: `share/keys/pkgbase-15/trusted` of FreeBSD 15.2
/// (`awskms-15`, `backup-signing-15`).
const TRUSTED: [&str; 2] = [
    "1d7b45d20fa8d6ed26f9b4a13ac81a6b5df860b9fe644d07b87e92298ba72595",
    "56a77bdcb6c3cf7984729c6138bd5617c24aa0d466b3b604c96205b2c5629f3c",
];
/// What `pkg` puts before a key and a signature, to say of which kind they are.
const RSA: &[u8] = b"$PKGSIGN:rsa$";

const CATALOGUE: &str = "packagesite.pkg";
/// Files `pkg` asks a repository for first. `data.pkg` is the same catalogue, signed too.
const OTHERS: [&str; 2] = ["meta.conf", "data.pkg"];
/// The most a catalogue may unpack to: it is unpacked before its signature is known.
const CATALOGUE_MAX: u64 = 1 << 30;
/// What `root` was made of: the sets on a line, then the packages' digests.
const MADE_OF: &str = "root.of";
/// Where FreeBSD keeps the keys of [`TRUSTED`], below `/usr/share/keys`.
const KEYS: &str = "pkgbase-15";
const DOWNLOADS: usize = 8;
/// `SF_IMMUTABLE`, the one file flag base has.
const SCHG: u64 = 0x2_0000;

impl Mirror {
    /// The release's repository.
    fn url(&self, arch: Arch) -> String {
        let minor = self.release.split_once('.').map_or("0", |(_, minor)| minor);
        format!(
            "https://pkg.freebsd.org/{}/base_release_{minor}",
            crate::package::abi_string(arch)
        )
    }

    /// The repository of [`BASE`], for a disk to carry.
    pub(crate) fn repository(&self, arch: Arch) -> Result<PathBuf> {
        Ok(self.base(arch)?.join("repo"))
    }

    /// [`fetch`]'s directory for [`BASE`], fetched on first use.
    fn base(&self, arch: Arch) -> Result<PathBuf> {
        let dir = crate::base::kept(arch).join(self.dir);
        match fs::read_to_string(dir.join(MADE_OF)) {
            Ok(of) if of.starts_with(&self.made_of(BASE)) => Ok(dir),
            _ => fetch(self, arch, BASE),
        }
    }

    /// What [`MADE_OF`] starts with: the sets, and what the mirror carries besides.
    fn made_of(&self, sets: &str) -> String {
        format!("{sets}\ncarried: {}\n", self.carried.join(","))
    }
}

/// The configuration of a system's two repositories, as `pkg` reads it. It looks for the keys
/// below the root it installs.
pub(crate) fn repositories(base: &Path, ours: &Path) -> String {
    format!(
        "FreeBSD-base: {{ url: \"file://{}\", signature_type: \"fingerprints\", \
         fingerprints: \"/usr/share/keys/{KEYS}\", enabled: yes }}\n\
         {}: {{ url: \"file://{}\", signature_type: \"none\", enabled: yes }}\n",
        base.display(),
        crate::package::REPOSITORY,
        ours.display()
    )
}

/// Has `pkg`, on a FreeBSD host, install [`BASE`] and `extra` of `mirror`, and our kernel and
/// loader from repository `ours`, in a new `root`. Returns the mtree specification of [`BASE`]'s
/// part. `pkg` checks the mirror's signature itself.
pub(crate) fn install(
    mirror: &Mirror,
    extra: &[&str],
    arch: Arch,
    ours: &Path,
    root: &Path,
) -> Result<String> {
    if !cfg!(target_os = "freebsd") {
        return Err(
            "a root from packages is made by pkg on the build server (use --remote)".into(),
        );
    }
    let from = mirror.base(arch)?;
    remove_tree(root)?;
    // `pkg` looks for the keys below the root it installs.
    let keys = "usr/share/keys";
    fs::create_dir_all(root.join(keys))?;
    util::run(
        Command::new("cp")
            .arg("-R")
            .arg(from.join("root").join(keys).join(KEYS))
            .arg(root.join(keys)),
    )?;
    let work = root.with_extension("work");
    remove_tree(&work)?;
    let (conf, tmp) = (work.join("repos"), work.join("tmp"));
    fs::create_dir_all(&conf)?;
    fs::create_dir_all(&tmp)?;
    fs::write(
        conf.join("base.conf"),
        repositories(&from.join("repo"), ours),
    )?;
    let pkg = |args: &[&str]| {
        let mut c = Command::new("pkg");
        c.env("TMPDIR", &tmp).arg("--rootdir").arg(root);
        c.arg("--repo-conf-dir").arg(&conf);
        for option in [
            format!("ABI={}", crate::package::abi_string(arch)),
            format!("OSVERSION={}", mirror.osreldate),
            "IGNORE_OSVERSION=yes".into(),
            // Owners and flags are left to the specification.
            "INSTALL_AS_USER=yes".into(),
        ] {
            c.arg("-o").arg(option);
        }
        util::output(c.args(args))
    };
    pkg(&["update"])?;
    let mut args = vec!["install", "--no-repo-update", "--yes"];
    args.extend(BASE.split(','));
    args.extend(extra);
    args.push("AbyssBSD-kernel");
    pkg(&args)?;
    // The catalogues: of this host's files, and out of date when the machine asks for them.
    remove_tree(&root.join("var/db/pkg/repos"))?;
    remove_tree(&work)?;
    Ok(fs::read_to_string(from.join("root.mtree"))?)
}

/// Fetches, checks and unpacks `mirror`'s `sets` (names with commas) for `arch`; the directory
/// with `repo`, `root` and `root.mtree`.
pub(crate) fn fetch(mirror: &Mirror, arch: Arch, sets: &str) -> Result<PathBuf> {
    let dir = crate::base::kept(arch).join(mirror.dir);
    let repo = dir.join("repo");
    fs::create_dir_all(&repo)?;
    let url = mirror.url(arch);
    for name in OTHERS.iter().chain([&CATALOGUE]) {
        download(&format!("{url}/{name}"), &repo.join(name))?;
    }
    let text = catalogue(&repo.join(CATALOGUE))?;
    let mut all = packages(&text, &crate::package::abi_string(arch), mirror.osreldate)?;
    let names: Vec<&str> = sets.split(',').collect();
    let mirrored = closure(&all, &[names.as_slice(), mirror.carried].concat())?;
    let bytes: u64 = mirrored.iter().map(|p| p.size).sum();
    println!(
        "fetch-base: {arch}: {} packages, {} MiB, from {url}",
        mirrored.len(),
        bytes >> 20
    );
    fetch_all(&url, &repo, &mirrored)?;
    if all.values().all(|p| p.files.is_empty()) {
        // 15.1's catalogue has no lists of files. Each package has its own, and that was checked
        // with the package.
        let wanted: Vec<String> = closure(&all, &names)?
            .iter()
            .map(|p| p.name.clone())
            .collect();
        for name in wanted {
            let p = all.get_mut(&name).ok_or("a package went away")?;
            let manifest = util::output(
                Command::new("tar")
                    .arg("-xOf")
                    .arg(repo.join(&p.path))
                    .arg("+MANIFEST"),
            )?;
            let v = json::parse(&manifest)?;
            p.files = entries(&v, "files", &name)?;
            p.dirs = entries(&v, "directories", &name)?;
        }
    }
    let wanted = closure(&all, &names)?;
    let id = format!(
        "{}{}\n",
        mirror.made_of(sets),
        wanted
            .iter()
            .map(|p| p.sum.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    let record = dir.join(MADE_OF);
    if fs::read_to_string(&record).is_ok_and(|old| old == id) {
        return Ok(dir);
    }
    let _ = fs::remove_file(&record);
    let root = dir.join("root");
    unpack(&repo, &wanted, &root)?;
    fs::write(dir.join("root.mtree"), spec(&wanted, &root)?)?;
    fs::write(&record, id)?;
    Ok(dir)
}

fn download(url: &str, to: &Path) -> Result<()> {
    let tmp = to.with_extension("tmp");
    let mut c = if cfg!(target_os = "freebsd") {
        let mut c = Command::new("fetch");
        c.arg("-q");
        c
    } else {
        let mut c = Command::new("curl");
        c.args(["--silent", "--show-error", "--fail", "--location"]);
        c
    };
    util::run(c.arg("-o").arg(&tmp).arg(url))?;
    fs::rename(&tmp, to)?;
    Ok(())
}

/// The catalogue in archive `file`, whose signature is a trusted key's.
fn catalogue(file: &Path) -> Result<String> {
    let mut zstd = Command::new("zstd")
        .arg("-dqc")
        .arg(file)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("zstd: {e}"))?;
    let mut tar = Vec::new();
    zstd.stdout
        .take()
        .ok_or("no output of zstd")?
        .take(CATALOGUE_MAX)
        .read_to_end(&mut tar)?;
    if !zstd.wait()?.success() {
        return Err(format!("{}: not unpacked, or too large", file.display()).into());
    }
    let archive = ustar::Archive::new(&tar);
    let member = |name: &str| -> Result<&[u8]> {
        archive
            .find(name.as_bytes())
            .map_err(|e| format!("{}: {e:?}", file.display()))?
            .map(|e| e.data)
            .ok_or_else(|| format!("{}: no {name}", file.display()).into())
    };
    let text = member("packagesite.yaml")?;
    let scratch = file.with_extension("check");
    let checked = signed(
        text,
        member("packagesite.yaml.pub")?,
        member("packagesite.yaml.sig")?,
        &TRUSTED,
        &scratch,
    );
    let _ = fs::remove_dir_all(&scratch);
    checked.map_err(|e| format!("{}: {e}", file.display()))?;
    String::from_utf8(text.to_vec()).map_err(|_| format!("{}: not UTF-8", file.display()).into())
}

/// Whether `signature` is one of `text` by `key`, and that is one of `trusted`. `pkg` signs the
/// SHA-256 of a file as hexadecimal text; a key's fingerprint is that of its PEM.
fn signed(
    text: &[u8],
    key: &[u8],
    signature: &[u8],
    trusted: &[&str],
    scratch: &Path,
) -> Result<()> {
    let (Some(key), Some(signature)) = (key.strip_prefix(RSA), signature.strip_prefix(RSA)) else {
        return Err("signed in a way not known here".into());
    };
    let fingerprint = hex(&sha256::digest(key));
    if !trusted.contains(&fingerprint.as_str()) {
        return Err(format!("signed by a key that is not trusted ({fingerprint})").into());
    }
    fs::create_dir_all(scratch)?;
    let [pem, sig, message] = ["key.pem", "signature", "message"].map(|n| scratch.join(n));
    fs::write(&pem, key)?;
    fs::write(&sig, signature)?;
    fs::write(&message, hex(&sha256::digest(text)))?;
    util::output(
        Command::new("openssl")
            .args(["dgst", "-sha256", "-verify"])
            .arg(&pem)
            .arg("-signature")
            .arg(&sig)
            .arg(&message),
    )
    .map_err(|_| "the signature is not the key's")?;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// What an entry of a package is besides its contents.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Attributes {
    user: String,
    group: String,
    mode: u32,
    flags: u64,
    /// A symbolic link's target.
    link: Option<String>,
}

#[derive(Debug)]
struct Package {
    name: String,
    /// Below the repository.
    path: String,
    /// SHA-256 of the package's file.
    sum: String,
    size: u64,
    deps: Vec<String>,
    files: Vec<(String, Attributes)>,
    dirs: Vec<(String, Attributes)>,
}

/// The files or directories, as `key` says, that package `name`'s manifest `v` lists.
fn entries(v: &Value, key: &str, name: &str) -> Result<Vec<(String, Attributes)>> {
    v.get(key)
        .map_or(&[][..], Value::members)
        .iter()
        .map(|(written, a)| {
            let path =
                decoded(written).filter(|p| p.starts_with('/') && !p.split('/').any(|c| c == ".."));
            path.zip(attributes(a))
                .ok_or_else(|| format!("{name}: the entry `{written}`").into())
        })
        .collect()
}

/// The packages of a catalogue: one JSON object a line. All are to be for `abi` and the release
/// of `osreldate`: the same key signs the other architectures' and releases' catalogues.
fn packages(text: &str, abi: &str, osreldate: i32) -> Result<BTreeMap<String, Package>> {
    let release = osreldate.to_string();
    let mut all = BTreeMap::new();
    for line in text.lines() {
        let v = json::parse(line)?;
        let field = |key: &str| -> Result<String> {
            v.get(key)
                .and_then(Value::text)
                .map(str::to_owned)
                .ok_or_else(|| format!("a package without `{key}`").into())
        };
        let name = field("name")?;
        let built_for = v
            .get("annotations")
            .and_then(|a| a.get("FreeBSD_version")?.text());
        if field("abi")? != abi || built_for != Some(&release) {
            return Err(format!("{name}: not of {abi} {release}").into());
        }
        let path = field("repopath")?;
        let path = path.strip_prefix("./").unwrap_or(&path).to_owned();
        if !plain(&path) {
            return Err(format!("{name}: the path `{path}`").into());
        }
        let p = Package {
            path,
            sum: field("sum")?,
            size: v
                .get("pkgsize")
                .and_then(Value::number)
                .ok_or_else(|| format!("{name}: no size"))?,
            deps: v
                .get("deps")
                .map_or(&[][..], Value::members)
                .iter()
                .map(|(n, _)| n.clone())
                .collect(),
            files: entries(&v, "files", &name)?,
            dirs: entries(&v, "directories", &name)?,
            name: name.clone(),
        };
        all.insert(name, p);
    }
    Ok(all)
}

/// Whether `path` stays below where it starts, and is one word to a shell and in a URL but for
/// the `~` in the packages' names.
fn plain(path: &str) -> bool {
    path.split('/').all(|c| {
        !c.is_empty()
            && !c.starts_with(['.', '-'])
            && c.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-+~,".contains(&b))
    })
}

/// A path as `pkg` writes it: a `%` and what is not printable as in URLs.
fn decoded(path: &str) -> Option<String> {
    let mut parts = path.split('%');
    let mut out = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (code, rest) = part.split_at_checked(2)?;
        if !code.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        out.push(u8::from_str_radix(code, 16).ok()?);
        out.extend(rest.as_bytes());
    }
    String::from_utf8(out).ok()
}

fn attributes(v: &Value) -> Option<Attributes> {
    Some(Attributes {
        user: v.get("uname")?.text()?.to_owned(),
        group: v.get("gname")?.text()?.to_owned(),
        mode: u32::from_str_radix(v.get("perm")?.text()?, 8)
            .ok()
            .filter(|m| *m <= 0o7777)?,
        flags: v.get("fflags").map_or(Some(0), Value::number)?,
        link: match v.get("symlink_target") {
            Some(to) => Some(to.text()?.to_owned()),
            None => None,
        },
    })
}

/// `names` and all they depend on, by name.
fn closure<'a>(all: &'a BTreeMap<String, Package>, names: &[&str]) -> Result<Vec<&'a Package>> {
    let mut found = BTreeMap::new();
    let mut left: Vec<&str> = names.to_vec();
    while let Some(name) = left.pop() {
        if found.contains_key(name) {
            continue;
        }
        let p = all
            .get(name)
            .ok_or_else(|| format!("no package {name} in the repository"))?;
        found.insert(p.name.as_str(), p);
        left.extend(p.deps.iter().map(String::as_str));
    }
    Ok(found.into_values().collect())
}

/// Has every package of `wanted` in `repo`, checked, and none of an older catalogue.
fn fetch_all(url: &str, repo: &Path, wanted: &[&Package]) -> Result<()> {
    let left = Mutex::new(wanted.iter());
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..DOWNLOADS)
            .map(|_| {
                s.spawn(|| -> Result<()> {
                    loop {
                        let next = left.lock().map_err(|_| "a download panicked")?.next();
                        let Some(p) = next else { return Ok(()) };
                        fetch_one(url, repo, p)?;
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .try_for_each(|w| w.join().map_err(|_| "a download panicked")?)
    })?;
    let keep: BTreeSet<PathBuf> = wanted.iter().map(|p| repo.join(&p.path)).collect();
    let mut have = Vec::new();
    util::walk(repo, &mut have)?;
    for file in have {
        if file.parent() != Some(repo) && !keep.contains(&file) {
            fs::remove_file(file)?;
        }
    }
    Ok(())
}

fn fetch_one(url: &str, repo: &Path, p: &Package) -> Result<()> {
    let file = repo.join(&p.path);
    let good = |file: &Path| {
        fs::read(file).is_ok_and(|b| b.len() as u64 == p.size && hex(&sha256::digest(&b)) == p.sum)
    };
    if good(&file) {
        return Ok(());
    }
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    // `~` needs no escape in a URL (RFC 3986 §2.3).
    download(&format!("{url}/{}", p.path), &file)?;
    if !good(&file) {
        // A bad download is not kept: the next run fetches it again.
        fs::remove_file(&file)?;
        return Err(format!("{}: not the package the catalogue names (removed)", p.path).into());
    }
    Ok(())
}

/// The files of `wanted` in a new `root`: all of them, and nothing else.
fn unpack(repo: &Path, wanted: &[&Package], root: &Path) -> Result<()> {
    let tmp = root.with_extension("tmp");
    remove_tree(&tmp)?;
    fs::create_dir_all(&tmp)?;
    for p in wanted
        .iter()
        .filter(|p| !p.files.is_empty() || !p.dirs.is_empty())
    {
        let mut tar = Command::new("tar");
        if !cfg!(target_os = "freebsd") {
            // GNU tar says so for each file with flags.
            tar.arg("--warning=no-unknown-keyword");
        }
        let out = tar
            .arg("-xf")
            .arg(repo.join(&p.path))
            .arg("-C")
            .arg(&tmp)
            .args(["--exclude", "+*"])
            .output()?;
        if !out.status.success() {
            return Err(format!("{}: {}", p.name, String::from_utf8_lossy(&out.stderr)).into());
        }
    }
    let mut have = Vec::new();
    util::walk(&tmp, &mut have)?;
    let mut extra: BTreeSet<PathBuf> = have.into_iter().collect();
    for (p, (path, _)) in wanted
        .iter()
        .flat_map(|p| p.files.iter().map(move |f| (p, f)))
    {
        if !extra.remove(&tmp.join(&path[1..])) {
            return Err(format!("{}: {path} is not in the package", p.name).into());
        }
    }
    if let Some(file) = extra.first() {
        return Err(format!("{}: in no package's list", file.display()).into());
    }
    remove_tree(root)?;
    fs::rename(&tmp, root)?;
    Ok(())
}

/// Removes `dir`, which has directories nobody may write (`/var/empty`).
fn remove_tree(dir: &Path) -> Result<()> {
    if dir.exists() {
        util::run(Command::new("chmod").args(["-R", "u+rwX"]).arg(dir))?;
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// An mtree specification of `wanted`'s files for `makefs -F`, with the numbers that `root`'s
/// own user database has for the names.
fn spec(wanted: &[&Package], root: &Path) -> Result<String> {
    let ids = |file: &str| -> Result<BTreeMap<String, String>> {
        let text = fs::read_to_string(root.join(file)).map_err(|e| format!("{file}: {e}"))?;
        Ok(ids(&text))
    };
    let users = ids("etc/master.passwd")?;
    let groups = ids("etc/group")?;
    let plain = Attributes {
        user: "root".into(),
        group: "wheel".into(),
        mode: 0o755,
        flags: 0,
        link: None,
    };
    let mut entries: BTreeMap<&str, (bool, &Attributes)> = BTreeMap::new();
    for p in wanted {
        entries.extend(p.files.iter().map(|(f, a)| (f.as_str(), (false, a))));
        entries.extend(p.dirs.iter().map(|(d, a)| (d.as_str(), (true, a))));
    }
    // `pkg` makes a directory that is in no list as root's, 0755.
    let named: Vec<&str> = entries.keys().copied().collect();
    for mut path in named {
        while let Some((parent, _)) = path.rsplit_once('/').filter(|(p, _)| !p.is_empty()) {
            entries.entry(parent).or_insert((true, &plain));
            path = parent;
        }
    }
    let mut out = String::from("#mtree\n. type=dir mode=0755 uid=0 gid=0 flags=none\n");
    for (path, (dir, a)) in entries.iter().filter(|(p, _)| **p != "/") {
        let id = |ids: &BTreeMap<String, String>, name: &str| {
            ids.get(name)
                .cloned()
                .ok_or_else(|| format!("{path}: nobody called {name}"))
        };
        let kind = match &a.link {
            _ if *dir => "dir".to_owned(),
            Some(to) => format!("link link={}", mtree_name(to.as_bytes())),
            None => "file".to_owned(),
        };
        let flags = match a.flags {
            0 => "none",
            SCHG => "schg",
            other => return Err(format!("{path}: the file flags {other:#x}").into()),
        };
        let _ = writeln!(
            out,
            ".{} type={kind} mode={:04o} uid={} gid={} flags={flags}",
            mtree_name(path.as_bytes()),
            a.mode,
            id(&users, &a.user)?,
            id(&groups, &a.group)?,
        );
    }
    Ok(out)
}

/// The number for each name of a `passwd(5)` or `group(5)` file.
fn ids(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            let id = f.nth(1)?;
            id.parse::<u32>().ok()?;
            Some((name.to_owned(), id.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABI: &str = "FreeBSD:15:amd64";
    const NOW: i32 = abi::sysctl::identity::OSRELDATE;

    fn line(name: &str, extra: &str) -> String {
        format!(
            r#"{{"name":"{name}","abi":"{ABI}","repopath":"./Hashed/{name}-15.2~ab.pkg","sum":"00","pkgsize":7,"annotations":{{"FreeBSD_version":"{}"}}{extra}}}"#,
            abi::sysctl::identity::OSRELDATE
        )
    }

    #[test]
    fn a_set_brings_what_it_depends_on() {
        let text = [
            line("set", r#","deps":{"b":{},"c":{}}"#),
            line("b", r#","deps":{"c":{}}"#),
            line("c", r#","deps":{"b":{}}"#),
            line("other", ""),
        ]
        .join("\n");
        let all = packages(&text, ABI, NOW).unwrap();
        let names: Vec<&str> = closure(&all, &["set"])
            .unwrap()
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(names, ["b", "c", "set"]);
        assert_eq!(all["b"].path, "Hashed/b-15.2~ab.pkg");
        assert!(closure(&all, &["none"]).is_err());
    }

    #[test]
    fn refuses_other_systems_and_paths_elsewhere() {
        let good = line("a", "");
        assert!(packages(&good, ABI, NOW).is_ok());
        assert!(packages(&good, "FreeBSD:15:aarch64", NOW).is_err());
        let release = abi::sysctl::identity::OSRELDATE.to_string();
        assert!(packages(&good.replace(&release, "1501000"), ABI, NOW).is_err());
        for bad in [
            "../x.pkg",
            "/x.pkg",
            "Hashed/../../x.pkg",
            "a b.pkg",
            "a//b",
            "-o",
        ] {
            let text = good.replace("./Hashed/a-15.2~ab.pkg", bad);
            assert!(packages(&text, ABI, NOW).is_err(), "{bad}");
        }
        let up = line(
            "a",
            r#","files":{"/etc/../../x":{"uname":"root","gname":"wheel","perm":"0644"}}"#,
        );
        assert!(packages(&up, ABI, NOW).is_err());
    }

    #[test]
    fn paths_are_decoded_before_they_are_checked() {
        assert_eq!(decoded("/a%25b%20").as_deref(), Some("/a%b "));
        assert_eq!(decoded("/caf%C3%A9").as_deref(), Some("/café"));
        for bad in ["/a%", "/a%2", "/a%+1", "/a%zz", "/a%ff"] {
            assert_eq!(decoded(bad), None, "{bad}");
        }
        let up = line(
            "a",
            r#","files":{"/etc/%2e%2e/x":{"uname":"root","gname":"wheel","perm":"0644"}}"#,
        );
        assert!(packages(&up, ABI, NOW).is_err());
    }

    #[test]
    fn specification_has_owners_flags_and_every_directory() {
        let text = line(
            "a",
            r#","files":{"/lib/libc.so.7":{"uname":"root","gname":"wheel","perm":"0444","fflags":131072},"/var/x y/l":{"uname":"games","gname":"games","perm":"0755","fflags":0,"symlink_target":"../t"}},"directories":{"/var":{"uname":"root","gname":"games","perm":"01775","fflags":0}}"#,
        );
        let all = packages(&text, ABI, NOW).unwrap();
        let root = scratch("spec");
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(
            root.join("etc/master.passwd"),
            "# x\nroot:*:0:0::\ngames:*:7:13::\n",
        )
        .unwrap();
        fs::write(root.join("etc/group"), "wheel:*:0:root\ngames:*:13:\n").unwrap();
        let got = spec(&closure(&all, &["a"]).unwrap(), &root).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            got,
            "#mtree\n. type=dir mode=0755 uid=0 gid=0 flags=none\n\
             ./lib type=dir mode=0755 uid=0 gid=0 flags=none\n\
             ./lib/libc.so.7 type=file mode=0444 uid=0 gid=0 flags=schg\n\
             ./var type=dir mode=1775 uid=0 gid=13 flags=none\n\
             ./var/x\\040y type=dir mode=0755 uid=0 gid=0 flags=none\n\
             ./var/x\\040y/l type=link link=../t mode=0755 uid=7 gid=13 flags=none\n"
        );
    }

    fn scratch(name: &str) -> PathBuf {
        util::root()
            .join("build/tmp")
            .join(format!("pkgrepo-{name}-{}", std::process::id()))
    }

    /// A signature made as `pkg` makes one, then each part changed.
    #[test]
    fn signature_is_of_a_trusted_key_and_this_text() {
        let dir = scratch("sign");
        fs::create_dir_all(&dir).unwrap();
        let run = |script: &str| {
            util::run(
                Command::new("sh")
                    .arg("-c")
                    .arg(script)
                    .current_dir(&dir)
                    .stderr(Stdio::null()),
            )
            .unwrap();
        };
        let text = b"{\"name\":\"a\"}\n";
        fs::write(dir.join("m"), hex(&sha256::digest(text))).unwrap();
        run(
            "openssl genrsa -out k 2048 && openssl rsa -in k -pubout -out p && openssl dgst -sha256 -sign k -out s m",
        );
        let framed = |f: &str| [RSA, &fs::read(dir.join(f)).unwrap()].concat();
        let (key, sig) = (framed("p"), framed("s"));
        let print = hex(&sha256::digest(&key[RSA.len()..]));
        let trusted = [print.as_str()];
        let check = |t: &[u8], k: &[u8], s: &[u8], trusted: &[&str]| {
            signed(t, k, s, trusted, &dir.join("c"))
        };
        assert!(check(text, &key, &sig, &trusted).is_ok());
        assert!(check(b"{}", &key, &sig, &trusted).is_err());
        assert!(check(text, &key, &sig, &TRUSTED).is_err());
        assert!(check(text, &key[RSA.len()..], &sig, &trusted).is_err());
        let mut bent = sig.clone();
        *bent.last_mut().unwrap() ^= 1;
        assert!(check(text, &key, &bent, &trusted).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
