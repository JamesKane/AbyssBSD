// SPDX-License-Identifier: BSD-2-Clause
//! `cargo xtask loc`: lines of code by component, and where they came from.
//!
//! The files are those of one commit (`--rev`, `HEAD` by default), read
//! from git, so build outputs and other worktrees never count. Only source
//! is counted (`.rs`, `.c`, `.h`, `.S`, `.sh`, `.py`, `.ld`, `.patch`);
//! documentation, manifests, captures and other data are not, and neither
//! is anything under `tests/corpus`. A counted line is one that is neither
//! blank nor wholly a comment.
//!
//! Each file has one [`Provenance`]:
//!
//! - imported: another project's files under `contrib/`, unchanged;
//! - generated: the file's header says a program wrote it;
//! - derived: the header keeps another party's copyright notice;
//! - original: written for AbyssBSD (BSD-2-Clause or MIT, no notice
//!   but the project's).
//!
//! A file that none of these fits is an error, never counted as ours by
//! default: add the rule here.
//!
//! ```text
//! cargo xtask loc                      # a table
//! cargo xtask loc --files              # every file and how it was classed
//! cargo xtask loc --rev v1.0 --json    # the same figures for tools
//! cargo xtask loc --html               # the fragment abyssbsd.org shows
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::cli::Args;
use crate::util::{self, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Provenance {
    Original,
    Derived,
    Generated,
    Imported,
}

impl Provenance {
    const ALL: [Self; 4] = [
        Self::Original,
        Self::Derived,
        Self::Generated,
        Self::Imported,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Derived => "derived",
            Self::Generated => "generated",
            Self::Imported => "imported",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Original => "Written for AbyssBSD",
            Self::Derived => "Derived",
            Self::Generated => "Generated",
            Self::Imported => "Imported",
        }
    }
}

/// The components, in the order they are shown: the first rule whose
/// prefix starts the path wins.
const COMPONENTS: &[(&str, &str)] = &[
    ("kernel/", "Kernel core"),
    ("sys/", "Kernel subsystems"),
    ("drivers/", "Drivers"),
    ("arch/", "Architecture (amd64, arm64)"),
    ("platform/", "Platform (SoC, vendor)"),
    ("lib/", "Libraries (formats, protocols, ABI)"),
    ("boot/", "Boot loader"),
    ("modules/", "Loadable modules"),
    ("desktop/otorongo/", "Desktop (Otorongo)"),
    ("installer/", "Installer"),
    ("ports/", "Ports (patches to other projects)"),
    ("docs/hardware/", "Board notes (bring-up scripts)"),
    ("contrib/openzfs-abyss/", "OpenZFS porting headers"),
    ("contrib/openzfs/", "OpenZFS"),
    ("contrib/freebsd/", "FreeBSD C"),
    ("xtask/", "Build and test tooling"),
    ("tools/", "Build and test tooling"),
    ("tests/", "Test programs and scripts"),
];

/// What the file in `contrib/` came from, for imported files.
const IMPORTS: &[(&str, &str)] = &[
    ("contrib/openzfs/", "OpenZFS"),
    ("contrib/freebsd/", "FreeBSD"),
];

/// What the generated files were generated from. A generated file that is
/// not here is an error, so that no source goes uncredited.
const GENERATORS: &[(&str, &str)] = &[
    (
        "drivers/gpu/amd/amdgpu/src/rdna2/gc_tables.rs",
        "The project's GC 10.3.6 specification",
    ),
    (
        "drivers/gpu/amd/amdgpu/src/si/activity.rs",
        "AMD's si_dpm.c (reference)",
    ),
    (
        "drivers/gpu/amd/amdgpu/src/si/golden_tables.rs",
        "AMD's si.c (reference)",
    ),
    (
        "drivers/net/rge/src/generated.rs",
        "Realtek register programs of if_rge (K. Lo, A. Chadd)",
    ),
    (
        "lib/base/abi/src/syscall/generated.rs",
        "FreeBSD 15.1 syscalls.master",
    ),
];

/// Files with no licence header that need one rule each. Shell and Python
/// scripts under `tests/` and `tools/` need none.
const UNHEADED: &[(&str, Provenance, &str)] = &[
    (
        "tools/swift-cross/0001-freebsd-cross-arch.patch",
        Provenance::Derived,
        "Swift",
    ),
    (
        "tools/swift-cross/0002-libdispatch-freebsd-timers.patch",
        Provenance::Derived,
        "Swift (libdispatch)",
    ),
    (
        "tools/swift-cross/extra-swift-wchar.h",
        Provenance::Derived,
        "FreeBSD ports (lang/swift6)",
    ),
    (
        "desktop/otorongo/docs/d3/amd64/chord.py",
        Provenance::Original,
        "",
    ),
    (
        "desktop/otorongo/docs/d3/amd64/qmp.py",
        Provenance::Original,
        "",
    ),
    (
        "tests/graphics/venus/compute_spv.h",
        Provenance::Generated,
        "SPIR-V of compute.comp",
    ),
    (
        "tests/graphics/panthor/libdrm-platform/patch-xf86drm.c",
        Provenance::Derived,
        "libdrm",
    ),
    (
        "desktop/otorongo/Packages/otorongo-text/Sources/OtoTextModel/BidiData.swift",
        Provenance::Generated,
        "The Unicode Character Database (gen-bidi-tables.py)",
    ),
    (
        "desktop/otorongo/Packages/otorongo-appkit/Sources/AppKit/NSApplication.swift",
        Provenance::Original,
        "",
    ),
    (
        "desktop/otorongo/spikes/objc-interop/native/main.swift",
        Provenance::Original,
        "",
    ),
    (
        "ports/graphics/libdrm/files/patch-libsync.h",
        Provenance::Derived,
        "libdrm",
    ),
    (
        "ports/graphics/libdrm/files/patch-symbols-check.py",
        Provenance::Derived,
        "libdrm",
    ),
    (
        "ports/graphics/libdrm/files/patch-xf86drm.c",
        Provenance::Derived,
        "libdrm",
    ),
    (
        "tests/perf/board/rge-transmit-leak.patch",
        Provenance::Derived,
        "FreeBSD",
    ),
    (
        "contrib/openzfs-abyss/include/os/abyss/zfs_gitrev.h",
        Provenance::Generated,
        "OpenZFS version stamp",
    ),
];

const EXTENSIONS: &[&str] = &["rs", "c", "h", "S", "sh", "py", "ld", "patch", "swift"];

#[derive(Debug, PartialEq, Eq)]
struct Class {
    provenance: Provenance,
    /// Where derived or imported code came from; empty otherwise.
    origin: String,
}

#[derive(Clone, Copy, Default, Debug)]
struct Count {
    files: usize,
    lines: usize,
    /// Of `lines`, those in files that are tests.
    test_lines: usize,
}

impl Count {
    fn add(&mut self, lines: usize, test: bool) {
        self.files += 1;
        self.lines += lines;
        if test {
            self.test_lines += lines;
        }
    }
}

struct File {
    path: String,
    component: &'static str,
    class: Class,
    lines: usize,
}

struct Report {
    commit: String,
    date: String,
    files: Vec<File>,
}

pub(crate) fn cmd(mut args: Args) -> Result<()> {
    let rev = args.take_value("--rev")?.unwrap_or_else(|| "HEAD".into());
    let json = args.take_flag("--json");
    let html = args.take_flag("--html");
    let list = args.take_flag("--files");
    args.finish()?;
    let report = scan(&util::root(), &rev)?;
    if json {
        print!("{}", render_json(&report));
    } else if html {
        print!("{}", render_html(&report));
    } else if list {
        for f in &report.files {
            println!(
                "{}\t{}\t{}\t{}\t{}",
                f.path,
                f.component,
                f.class.provenance.key(),
                f.class.origin,
                f.lines
            );
        }
    } else {
        print!("{}", render_table(&report));
    }
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )
        .into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn counted(path: &str) -> bool {
    !path.starts_with("tests/corpus/")
        && path
            .rsplit_once('.')
            .is_some_and(|(_, e)| EXTENSIONS.contains(&e))
}

fn scan(root: &Path, rev: &str) -> Result<Report> {
    let stamp = git(
        root,
        &["log", "-1", "--format=%h %cs", "--abbrev=8", rev, "--"],
    )?;
    let (commit, date) = stamp.trim().split_once(' ').ok_or("loc: no commit")?;
    let tree = git(root, &["ls-tree", "-r", "-z", "--full-tree", rev])?;
    // `<mode> <type> <object>\t<path>`; symbolic links are mode 120000.
    let wanted: Vec<(&str, &str)> = tree
        .split('\0')
        .filter_map(|entry| {
            let (meta, path) = entry.split_once('\t')?;
            let mut meta = meta.split(' ');
            let mode = meta.next()?;
            let object = meta.nth(1)?;
            (mode.starts_with("100") && counted(path)).then_some((object, path))
        })
        .collect();

    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().ok_or("loc: no stdin")?;
    let mut stdout = BufReader::new(child.stdout.take().ok_or("loc: no stdout")?);

    let mut files = Vec::new();
    let mut unplaced = Vec::new();
    // One object asked for and read at a time, so neither pipe can fill.
    for (object, path) in wanted {
        writeln!(stdin, "{object}")?;
        stdin.flush()?;
        let mut header = String::new();
        stdout.read_line(&mut header)?;
        let size: usize = header
            .split_whitespace()
            .nth(2)
            .ok_or_else(|| format!("loc: {path}: {}", header.trim()))?
            .parse()
            .map_err(|e| format!("loc: {path}: {e}"))?;
        let mut blob = vec![0; size + 1];
        stdout.read_exact(&mut blob)?;
        blob.truncate(size);
        let text = String::from_utf8_lossy(&blob);
        match (component(path), classify(path, &text)) {
            (Some(component), Some(class)) => files.push(File {
                path: path.to_owned(),
                component,
                class,
                lines: code_lines(path, &text),
            }),
            _ => unplaced.push(path.to_owned()),
        }
    }
    drop(stdin);
    child.wait()?;

    if !unplaced.is_empty() {
        for p in &unplaced {
            eprintln!("loc: cannot place {p}");
        }
        return Err(format!(
            "loc: {} file(s) with no component or provenance (xtask/src/loc.rs)",
            unplaced.len()
        )
        .into());
    }
    Ok(Report {
        commit: commit.to_owned(),
        date: date.to_owned(),
        files,
    })
}

fn component(path: &str) -> Option<&'static str> {
    COMPONENTS
        .iter()
        .find(|(prefix, _)| path.starts_with(prefix))
        .map(|&(_, name)| name)
}

fn is_test(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.starts_with("tests/")
        || path.contains("/tests/")
        || name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.ends_with("_corpus.rs")
}

/// The comment lines that open a file, with the comment marks removed.
fn header(text: &str) -> Vec<&str> {
    text.lines()
        .take(60)
        .map(str::trim)
        .take_while(|l| {
            l.is_empty() || ["//", "/*", "*", "#", "$"].iter().any(|m| l.starts_with(m))
        })
        .map(|l| l.trim_start_matches(['/', '*', '#', '!', '-', ' ']))
        .map(|l| l.trim_end_matches("*/").trim_end())
        .collect()
}

/// The holder a copyright line names, when it is not the project.
fn third_party(line: &str) -> Option<String> {
    let rest = line.strip_prefix("Copyright")?;
    if rest.contains("AbyssBSD") {
        return None;
    }
    // Drop "(c)", years and their punctuation, then an address.
    let rest = rest.replace("(c)", "").replace("(C)", "").replace('©', "");
    let holder = rest.trim_start_matches(|c: char| c.is_ascii_digit() || " ,-".contains(c));
    let holder = holder.split(['<', ',']).next().unwrap_or(holder);
    let holder = holder.split(". All rights").next().unwrap_or(holder);
    let holder = holder.trim().trim_end_matches('.');
    // A licence's own prose ("Copyright notice and ...") names no year.
    (line.chars().any(|c| c.is_ascii_digit()) && !holder.is_empty()).then(|| holder.to_owned())
}

/// Whether a header line says a program wrote the file.
fn says_generated(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    l.starts_with("@generated")
        // `header` has taken the leading stars of "**Generated**".
        || l.starts_with("generated**")
        || l.starts_with("generated by ")
        || l.contains(", generated by")
        || l.contains(", generated from")
}

fn classify(path: &str, text: &str) -> Option<Class> {
    let class = |provenance, origin: &str| {
        Some(Class {
            provenance,
            origin: origin.to_owned(),
        })
    };
    if let Some((_, from)) = IMPORTS.iter().find(|(p, _)| path.starts_with(p)) {
        return class(Provenance::Imported, from);
    }
    if let Some((_, p, origin)) = UNHEADED.iter().find(|(f, ..)| *f == path) {
        return class(*p, origin);
    }
    let header = header(text);
    let licence = header
        .iter()
        .find_map(|l| l.strip_prefix("SPDX-License-Identifier:"))
        .map(str::trim);
    if header.iter().any(|l| says_generated(l)) {
        if header
            .iter()
            .any(|l| l.starts_with("Generated by wayland-scanner"))
        {
            return class(Provenance::Generated, "wayland-scanner (protocol headers)");
        }
        let (_, from) = GENERATORS.iter().find(|(f, _)| *f == path)?;
        return class(Provenance::Generated, from);
    }
    if let Some(holder) = header.iter().find_map(|l| third_party(l)) {
        return class(Provenance::Derived, &holder);
    }
    match licence {
        Some("BSD-2-Clause" | "MIT") => class(Provenance::Original, ""),
        // The OpenZFS platform half in C, written against OpenZFS's own headers.
        Some("CDDL-1.0") => class(Provenance::Derived, "OpenZFS"),
        Some(_) => None,
        None => {
            let script = path.ends_with(".sh") || path.ends_with(".py");
            let ours = path.starts_with("tests/")
                || path.starts_with("tools/")
                || path.starts_with("docs/hardware/");
            if script && ours {
                class(Provenance::Original, "")
            } else {
                None
            }
        }
    }
}

/// Lines that are neither blank nor wholly a comment.
fn code_lines(path: &str, text: &str) -> usize {
    let ext = path.rsplit('.').next().unwrap_or("");
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    match ext {
        "sh" | "py" => lines.filter(|l| !l.starts_with('#')).count(),
        // A patch is counted whole: its context is part of it.
        "patch" => lines.count(),
        _ => {
            let mut inside = false;
            let mut n = 0;
            for line in lines {
                let mut rest = line;
                let mut code = false;
                while !rest.is_empty() {
                    if inside {
                        let Some(end) = rest.find("*/") else { break };
                        inside = false;
                        rest = rest[end + 2..].trim_start();
                    } else if rest.starts_with("//") {
                        break;
                    } else if let Some(after) = rest.strip_prefix("/*") {
                        inside = true;
                        rest = after;
                    } else {
                        code = true;
                        // Only C leaves a comment open behind code; in
                        // Rust a "/*" there is most often in a string.
                        inside = matches!(ext, "c" | "h")
                            && rest
                                .rfind("/*")
                                .is_some_and(|at| !rest[at..].contains("*/"));
                        break;
                    }
                }
                n += usize::from(code);
            }
            n
        }
    }
}

type Totals = [Count; 4];

/// Components in [`COMPONENTS`]' order, each with a count per provenance.
fn by_component(report: &Report) -> Vec<(&'static str, Totals)> {
    let mut out: Vec<(&'static str, Totals)> = Vec::new();
    for &(_, name) in COMPONENTS {
        if out.iter().any(|(n, _)| *n == name) {
            continue;
        }
        let mut totals = Totals::default();
        for f in report.files.iter().filter(|f| f.component == name) {
            totals[f.class.provenance as usize].add(f.lines, is_test(&f.path));
        }
        if totals.iter().any(|c| c.files > 0) {
            out.push((name, totals));
        }
    }
    out
}

fn totals(report: &Report) -> Totals {
    let mut totals = Totals::default();
    for f in &report.files {
        totals[f.class.provenance as usize].add(f.lines, is_test(&f.path));
    }
    totals
}

/// Lines that are not original, by where they came from, largest first.
fn origins(report: &Report) -> Vec<(Provenance, &str, Count)> {
    let mut map: BTreeMap<(Provenance, &str), Count> = BTreeMap::new();
    for f in report.files.iter().filter(|f| !f.class.origin.is_empty()) {
        map.entry((f.class.provenance, f.class.origin.as_str()))
            .or_default()
            .add(f.lines, is_test(&f.path));
    }
    let mut out: Vec<_> = map.into_iter().map(|((p, o), c)| (p, o, c)).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0).then(b.2.lines.cmp(&a.2.lines)));
    out
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn render_table(report: &Report) -> String {
    let mut o = format!(
        "lines of code at {} ({})\n\n{:<38}",
        report.commit, report.date, "component"
    );
    for p in Provenance::ALL {
        let _ = write!(o, "{:>11}", p.key());
    }
    o.push_str("      total\n");
    let mut row = |name: &str, t: &Totals| {
        let _ = write!(o, "{name:<38}");
        for c in t {
            let _ = write!(o, "{:>11}", thousands(c.lines));
        }
        let _ = writeln!(o, "{:>11}", thousands(t.iter().map(|c| c.lines).sum()));
    };
    for (name, t) in by_component(report) {
        row(name, &t);
    }
    row("total", &totals(report));
    o.push_str("\nderived and imported, by origin\n");
    for (p, origin, c) in origins(report) {
        let _ = writeln!(o, "  {:<10}{origin:<40}{:>9}", p.key(), thousands(c.lines));
    }
    o
}

fn render_json(report: &Report) -> String {
    let counts = |t: &Totals| {
        Provenance::ALL
            .iter()
            .map(|&p| {
                let c = t[p as usize];
                format!(
                    "\"{}\": {{\"files\": {}, \"lines\": {}, \"test_lines\": {}}}",
                    p.key(),
                    c.files,
                    c.lines,
                    c.test_lines
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let components: Vec<String> = by_component(report)
        .iter()
        .map(|(name, t)| format!("    {{\"name\": \"{name}\", {}}}", counts(t)))
        .collect();
    let origins: Vec<String> = origins(report)
        .iter()
        .map(|(p, o, c)| {
            format!(
                "    {{\"provenance\": \"{}\", \"origin\": \"{}\", \"files\": {}, \"lines\": {}}}",
                p.key(),
                o.replace('\\', "\\\\").replace('"', "\\\""),
                c.files,
                c.lines
            )
        })
        .collect();
    format!(
        "{{\n  \"commit\": \"{}\",\n  \"date\": \"{}\",\n  \"total\": {{{}}},\n  \
         \"components\": [\n{}\n  ],\n  \"origins\": [\n{}\n  ]\n}}\n",
        report.commit,
        report.date,
        counts(&totals(report)),
        components.join(",\n"),
        origins.join(",\n")
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `part` of `whole` as a percentage.
fn percent(part: usize, whole: usize) -> f64 {
    // Line counts are far below 2^52.
    part as f64 * 100.0 / whole.max(1) as f64
}

/// The fragment abyssbsd.org's source page holds between its markers:
/// static HTML, styled by the site.
fn render_html(report: &Report) -> String {
    let all = totals(report);
    let sum = |t: &Totals| t.iter().map(|c| c.lines).sum::<usize>();
    let total = sum(&all);
    let components = by_component(report);
    let widest = components.iter().map(|(_, t)| sum(t)).max().unwrap_or(0);
    let segments = |t: &Totals, scale: usize| {
        let mut s = String::new();
        for p in Provenance::ALL {
            let n = t[p as usize].lines;
            if n > 0 {
                let _ = write!(
                    s,
                    "<span class=\"loc-{}\" style=\"width:{:.2}%\" title=\"{}: {} lines\"></span>",
                    p.key(),
                    percent(n, scale),
                    p.label(),
                    thousands(n)
                );
            }
        }
        s
    };

    let mut o = format!(
        "<p class=\"loc-stamp\">Commit <code>{}</code>, {}. {} lines of code in {} files.</p>\n",
        report.commit,
        report.date,
        thousands(total),
        thousands(all.iter().map(|c| c.files).sum())
    );
    o.push_str("<div class=\"loc-tiles\">\n");
    for p in Provenance::ALL {
        let c = all[p as usize];
        let _ = writeln!(
            o,
            "  <div class=\"loc-tile\"><span class=\"loc-key loc-{}\"></span><b>{}</b>\
             <span>{} &middot; {:.1}% &middot; {} files</span></div>",
            p.key(),
            thousands(c.lines),
            p.label(),
            percent(c.lines, total),
            thousands(c.files)
        );
    }
    o.push_str("</div>\n");
    let _ = writeln!(
        o,
        "<div class=\"loc-bar loc-whole\" aria-hidden=\"true\">{}</div>",
        segments(&all, total)
    );

    o.push_str(
        "<div class=\"table-wrap\">\n<table class=\"loc-table\">\n<thead><tr><th>Component</th>",
    );
    for p in Provenance::ALL {
        let _ = write!(
            o,
            "<th class=\"num\"><span class=\"loc-key loc-{}\"></span>{}</th>",
            p.key(),
            p.label()
        );
    }
    o.push_str(
        "<th class=\"num\">Total</th><th class=\"num\">In test files</th></tr></thead>\n<tbody>\n",
    );
    let cells = |t: &Totals| {
        let mut s = String::new();
        for c in t {
            let v = if c.lines == 0 {
                "&mdash;".to_owned()
            } else {
                thousands(c.lines)
            };
            let _ = write!(s, "<td class=\"num\">{v}</td>");
        }
        let test: usize = t.iter().map(|c| c.test_lines).sum();
        let _ = write!(
            s,
            "<td class=\"num\">{}</td><td class=\"num\">{}</td>",
            thousands(sum(t)),
            thousands(test)
        );
        s
    };
    for (name, t) in &components {
        let _ = writeln!(
            o,
            "<tr><th scope=\"row\">{}<span class=\"loc-bar\" aria-hidden=\"true\">{}</span></th>{}</tr>",
            escape(name),
            segments(t, widest),
            cells(t)
        );
    }
    let _ = writeln!(
        o,
        "</tbody>\n<tfoot><tr><th scope=\"row\">All</th>{}</tr></tfoot>\n</table>\n</div>",
        cells(&all)
    );

    o.push_str(
        "<h3>Where code that is not ours alone came from</h3>\n<div class=\"table-wrap\">\n\
         <table class=\"loc-table loc-origins\">\n<thead><tr><th>Origin</th><th>How</th>\
         <th class=\"num\">Lines</th><th class=\"num\">Files</th></tr></thead>\n<tbody>\n",
    );
    for (p, origin, c) in origins(report) {
        let _ = writeln!(
            o,
            "<tr><th scope=\"row\">{}</th><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
            escape(origin),
            p.label(),
            thousands(c.lines),
            thousands(c.files)
        );
    }
    o.push_str("</tbody>\n</table>\n</div>\n");
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(path: &str, text: &str) -> Option<(Provenance, String)> {
        classify(path, text).map(|c| (c.provenance, c.origin))
    }

    #[test]
    fn provenance() {
        let ours = "// SPDX-License-Identifier: BSD-2-Clause\n//! x\n";
        assert_eq!(
            class("sys/vm/src/a.rs", ours),
            Some((Provenance::Original, String::new()))
        );
        assert_eq!(
            class("contrib/openzfs/module/a.c", ours),
            Some((Provenance::Imported, "OpenZFS".into()))
        );
        let mit = "// SPDX-License-Identifier: MIT\n// Copyright 2013 Advanced Micro Devices, Inc.\n\
                   // Copyright (c) 2026 The AbyssBSD Project\n";
        assert_eq!(
            class("drivers/a.rs", mit),
            Some((Provenance::Derived, "Advanced Micro Devices".into()))
        );
        let generated = "// SPDX-License-Identifier: BSD-2-Clause\n// @generated by x\n";
        assert_eq!(
            class("lib/base/abi/src/syscall/generated.rs", generated),
            Some((Provenance::Generated, "FreeBSD 15.1 syscalls.master".into()))
        );
        // A generated file must say what it came from.
        assert_eq!(class("lib/a.rs", generated), None);
        // A file that only speaks of generated code is not generated.
        let about = "// SPDX-License-Identifier: BSD-2-Clause\n//! Generated code runs here.\n";
        assert_eq!(
            class("lib/a.rs", about),
            Some((Provenance::Original, String::new()))
        );
        assert_eq!(
            class(
                "lib/a.h",
                "/* SPDX-License-Identifier: BSD-2-Clause */\nint x;\n"
            ),
            Some((Provenance::Original, String::new()))
        );
        // Nothing unknown is ours by default.
        assert_eq!(class("lib/a.c", "int x;\n"), None);
        assert_eq!(
            class("lib/a.c", "/* SPDX-License-Identifier: Apache-2.0 */\n"),
            None
        );
    }

    #[test]
    fn comments_do_not_count() {
        let c = "/*\n * a\n */\nint x; /* b\n c */\n\n// d\n/* e */ int y;\n";
        assert_eq!(code_lines("a.c", c), 2);
        assert_eq!(code_lines("a.rs", "let s = \"/*\";\nlet t = 1;\n"), 2);
        assert_eq!(code_lines("a.sh", "#!/bin/sh\n# x\necho\n"), 1);
    }

    #[test]
    fn grouping() {
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(
            component("contrib/openzfs-abyss/include/a.h"),
            Some("OpenZFS porting headers")
        );
        assert!(is_test("sys/drm/src/tests.rs"));
        assert!(!is_test("sys/drm/src/card.rs"));
    }
}
