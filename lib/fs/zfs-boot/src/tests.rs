// SPDX-License-Identifier: BSD-2-Clause
//! Tests against pools FreeBSD made (`tests/corpus/zfs`, compressed with zstd: the tests run
//! `zstd` and are skipped without it).

extern crate std;

use crate::{Device, Error, Kind, Pool};
use alloc::boxed::Box;
use alloc::vec::Vec;
use std::process::Command;
use std::string::String;
use std::vec;

struct Image(Vec<u8>);

impl Device for Image {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }
    fn read(&self, offset: u64, buf: &mut [u8]) -> Result<(), Error> {
        let at = usize::try_from(offset).map_err(|_| Error::Io)?;
        let end = at.checked_add(buf.len()).ok_or(Error::Io)?;
        buf.copy_from_slice(self.0.get(at..end).ok_or(Error::Io)?);
        Ok(())
    }
}

fn corpus(name: &str) -> Option<Vec<u8>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/corpus/zfs")
        .join(name);
    let out = Command::new("zstd").arg("-dcq").arg(&path).output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn open(img: Vec<u8>) -> Pool<'static> {
    Pool::open(vec![Box::new(Image(img)) as Box<dyn Device>]).expect("pool opens")
}

fn sha256_hex(data: &[u8]) -> String {
    use std::fmt::Write;
    let d = crypto::sha256::digest(data);
    let mut s = String::new();
    for b in d {
        write!(s, "{b:02x}").unwrap();
    }
    s
}

#[test]
fn ordinary_pool_lists_and_reads() {
    let Some(img) = corpus("abz1ord.img.zst") else {
        return;
    };
    let pool = open(img);
    assert_eq!(pool.name(), "abz1ord");
    let sums = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/corpus/zfs/ord-sha256.txt"),
    )
    .unwrap();
    assert_eq!(pool.children("abz1ord").unwrap(), ["data"]);
    for line in sums.lines() {
        let (sum, path) = line.split_once(' ').unwrap();
        // `data/...` is the child dataset's own file system.
        let (ds, path) = match path.strip_prefix("data/") {
            Some(rest) => ("abz1ord/data", rest),
            None => ("abz1ord", path),
        };
        let fs = pool.fs(ds).expect("dataset");
        let data = fs
            .read_file(path)
            .unwrap_or_else(|e| panic!("{path}: {e:?}"));
        assert_eq!(sha256_hex(&data), sum, "{path}");
    }
}

fn listing(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/corpus/zfs")
            .join(name),
    )
    .unwrap()
}

#[test]
fn populated_pool_files_links_holes() {
    let Some(img) = corpus("z2/abz2pop.img.zst") else {
        return;
    };
    let pool = open(img);
    assert_eq!(pool.name(), "abz2pop");
    let fs = pool.fs("abz2pop").unwrap();
    let kids = pool.children("abz2pop").unwrap();
    assert!(kids.iter().any(|k| k == "gz"), "{kids:?}");
    let text = listing("z2/abz2pop-listing.txt");
    let sums = text
        .split("# sha256\n")
        .nth(1)
        .unwrap()
        .split("# getconf")
        .next()
        .unwrap();
    let mut checked = 0;
    for line in sums.lines() {
        let (sum, path) = line.split_once(' ').unwrap();
        let path = path.trim_start_matches("./");
        // A path into a child dataset is read in that dataset's own file system.
        let first = path.split('/').next().unwrap();
        let (fs_use, path) = if kids.iter().any(|k| k == first) {
            (
                pool.fs(&std::format!("abz2pop/{first}")).unwrap(),
                path.split_once('/').unwrap().1,
            )
        } else {
            (pool.fs("abz2pop").unwrap(), path)
        };
        match fs_use.read_file(path) {
            Ok(data) => {
                assert_eq!(sha256_hex(&data), sum, "{path}");
                checked += 1;
            }
            // The child with `gzip` compression: refused, by name.
            Err(Error::Unsupported("gzip blocks")) => assert!(first == "gz", "{path}"),
            Err(e) => panic!("{path}: {e:?}"),
        }
    }
    assert!(checked >= 8, "{checked} files");
    // A symbolic link, a directory's entries, kinds and sizes.
    let link = fs.lookup_in(&fs.lookup("dir").unwrap(), "link").unwrap();
    assert_eq!(link.kind, Kind::Symlink);
    assert_eq!(fs.readlink(&link).unwrap(), b"../random");
    assert_eq!(fs.lookup("dir/link").unwrap().size, 524288);
    let names: Vec<_> = fs
        .readdir(&fs.lookup("dir").unwrap())
        .unwrap()
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert_eq!(
        names,
        ["fifo", "hard", "inherited", "inheriteddir", "link", "sub"]
    );
    assert_eq!(fs.lookup("dir/fifo").unwrap().kind, Kind::Other);
    assert!(matches!(fs.lookup("nope"), Err(Error::NotFound)));
    assert!(matches!(fs.lookup("random/x"), Err(Error::NotDir)));
    // The size of the file with holes, and reads in pieces.
    let holes = fs.lookup("holes").unwrap();
    assert_eq!(holes.size, 4 << 20);
    let mut b = vec![0xffu8; 100];
    assert_eq!(fs.read(&holes, (4 << 20) - 50, &mut b).unwrap(), 50);
}

#[test]
fn gzip_pool_is_refused_by_name() {
    let Some(img) = corpus("abz2gz.img.zst") else {
        return;
    };
    let pool = open(img);
    let fs = pool.fs("abz2gz").unwrap();
    let n = fs.root().unwrap();
    let ents = fs.readdir(&n).unwrap();
    let (_, f) = ents
        .iter()
        .find(|(_, n)| n.kind == Kind::File)
        .expect("a file");
    let mut buf = vec![0u8; 16];
    assert!(matches!(
        fs.read(f, 0, &mut buf),
        Err(Error::Unsupported("gzip blocks"))
    ));
}

#[test]
fn encrypted_datasets_are_refused_by_name() {
    let Some(img) = corpus("z3/abz3enc.img.zst") else {
        return;
    };
    let pool = open(img);
    let kids = pool.children("abz3enc").unwrap();
    assert!(kids.iter().any(|k| k == "gcm"), "{kids:?}");
    let r = pool.fs("abz3enc/gcm");
    assert!(
        matches!(r, Err(Error::Unsupported("encrypted blocks"))),
        "{:?}",
        r.err()
    );
}

#[test]
fn snapshot_pool_reads() {
    let Some(img) = corpus("z3/abz3snap.img.zst") else {
        return;
    };
    let pool = open(img);
    let name = String::from(pool.name());
    let fs = pool.fs(&name).unwrap();
    assert!(!fs.readdir(&fs.root().unwrap()).unwrap().is_empty());
}

/// Damaged pools: reads end in errors, never in a panic.
#[test]
fn damaged_pool_never_panics() {
    let Some(img) = corpus("z2/abz2pop.img.zst") else {
        return;
    };
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let len = img.len();
    for round in 0..120 {
        let mut copy = img.clone();
        for _ in 0..(1 + round % 12) {
            // Mostly near the front (labels, the first blocks), sometimes anywhere.
            let at = if next() % 4 == 0 {
                (next() % len as u64) as usize
            } else {
                (next() % (6 << 20)) as usize + (4 << 20) - (2 << 20)
            };
            let at = at.min(len - 1);
            copy[at] ^= (next() & 0xff) as u8 | 1;
        }
        let Ok(pool) = Pool::open(vec![Box::new(Image(copy)) as Box<dyn Device>]) else {
            continue;
        };
        let _ = pool.bootfs();
        let _ = pool.children("abz2pop");
        if let Ok(fs) = pool.fs("abz2pop")
            && let Ok(root) = fs.root()
            && let Ok(ents) = fs.readdir(&root)
        {
            for (n, node) in ents {
                let mut buf = vec![0u8; 4096];
                let _ = fs.read(&node, 0, &mut buf);
                let _ = fs.lookup(&n);
            }
        }
    }
}

/// A two-way mirror FreeBSD 15.2 made: the pool opens with both devices, and with either one
/// alone (the loader opens the one disk it booted from).
#[test]
fn mirror_pool_reads_from_either_side() {
    let (Some(a), Some(b)) = (corpus("abz4mir-1.img.zst"), corpus("abz4mir-2.img.zst")) else {
        return;
    };
    let sums = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/corpus/zfs/abz4mir-sha256.txt"),
    )
    .unwrap();
    let both = |devices: Vec<Vec<u8>>| {
        let devices = devices
            .into_iter()
            .map(|d| Box::new(Image(d)) as Box<dyn Device>)
            .collect();
        Pool::open(devices).expect("mirror opens")
    };
    for pool in [
        both(vec![a.clone(), b.clone()]),
        both(vec![a.clone()]),
        both(vec![b.clone()]),
    ] {
        assert_eq!(pool.name(), "abz4mir");
        let fs = pool.fs("abz4mir").expect("dataset");
        for line in sums.lines() {
            let (sum, path) = line.split_once(' ').unwrap();
            let data = fs
                .read_file(path)
                .unwrap_or_else(|e| panic!("{path}: {e:?}"));
            assert_eq!(sha256_hex(&data), sum, "{path}");
        }
    }
}
