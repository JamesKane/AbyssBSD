// SPDX-License-Identifier: BSD-2-Clause
//! Makes the kernel's own source ready for the models in `tests/`: its
//! atomics become the checker's, and nothing else changes. Copies with one
//! planted bug each show that a model would find it. A pattern that is no
//! longer in the source exactly once stops the build, so neither can
//! silently check something else.

use std::path::Path;
use std::{env, fs};

const ATOMIC: (&str, &str) = ("core::sync::atomic", "modelcheck::atomic");

/// `bus::gate`'s planted bugs: the module's name, what to replace, and by
/// what.
const GATE_BUGS: &[(&str, &str, &str)] = &[
    (
        "gate_enter_without_fence",
        "add_noting(1, Ordering::Relaxed);\n        fence(Ordering::SeqCst);",
        "add_noting(1, Ordering::Relaxed);",
    ),
    (
        "gate_revoke_without_fence",
        "store(true, Ordering::Relaxed);\n        fence(Ordering::SeqCst);",
        "store(true, Ordering::Relaxed);",
    ),
    (
        "gate_refused_leaves_elsewhere",
        "self.inside.add_to(slot, -1, Ordering::Release);",
        "self.inside.add(-1, Ordering::Release); let _ = slot;",
    ),
    (
        "gate_leaves_relaxed",
        "self.gate.inside.add(-1, Ordering::Release);",
        "self.gate.inside.add(-1, Ordering::Relaxed);",
    ),
    (
        "gate_drains_relaxed",
        "while self.inside.sum(Ordering::Acquire) != 0",
        "while self.inside.sum(Ordering::Relaxed) != 0",
    ),
];

/// `drm::fence`'s planted bugs.
const FENCE_BUGS: &[(&str, &str, &str)] = &[
    (
        "fence_finishes_relaxed",
        "self.state.store(state, Ordering::Release);",
        "self.state.store(state, Ordering::Relaxed);",
    ),
    (
        "fence_wakes_first",
        "self.state.store(state, Ordering::Release);\n        self.wake();",
        "self.wake();\n        self.state.store(state, Ordering::Release);",
    ),
    (
        "fence_registers_without_a_look",
        "if self.signaled() {\n            self.wake();\n        }",
        "",
    ),
];

/// `bus::holds`' planted bugs.
const HOLDS_BUGS: &[(&str, &str, &str)] = &[
    (
        "holds_drops_relaxed",
        "self.0.fetch_sub(1, Ordering::Release);",
        "self.0.fetch_sub(1, Ordering::Relaxed);",
    ),
    (
        "holds_falls_relaxed",
        "bits(Phase::Falling),\n                Ordering::Acquire,",
        "bits(Phase::Falling),\n                Ordering::Relaxed,",
    ),
    (
        "holds_takes_relaxed",
        ".compare_exchange(v, v + 1, Ordering::Acquire,",
        ".compare_exchange(v, v + 1, Ordering::Relaxed,",
    ),
    (
        "holds_counts_relaxed",
        "self.0.load(Ordering::Acquire) % PHASE",
        "self.0.load(Ordering::Relaxed) % PHASE",
    ),
];

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let gate = source("sys/bus/src/gate.rs");
    let gate = replace(&gate, "use sched::", "use crate::sched::");
    let gate = replace(&gate, " sched::yield_now", " crate::sched::yield_now");
    let gate = replace(&gate, "use sync::", "use crate::sync::");
    write("gate", &gate);
    for (name, from, to) in GATE_BUGS {
        write(name, &replace(&gate, from, to));
    }

    let holds = source("sys/bus/src/holds.rs");
    write("holds", &holds);
    for (name, from, to) in HOLDS_BUGS {
        write(name, &replace(&holds, from, to));
    }

    let fence = source("sys/drm/src/fence.rs");
    let fence = replace(&fence, "use abi::", "use crate::abi::");
    let fence = replace(&fence, "use sched::", "use crate::sched::");
    let fence = replace(&fence, "use sync::", "use crate::sync::");
    let fence = replace(&fence, "use vfs::", "use crate::vfs::");
    write("fence", &fence);
    for (name, from, to) in FENCE_BUGS {
        write(name, &replace(&fence, from, to));
    }

    let percpu = source("sys/sync/src/percpu.rs");
    // The counter only: the statistics above it are the file's other half.
    let counter = "/// One CPU's count, alone on its cache line.";
    let (_, percpu) = percpu.split_once(counter).expect("PerCpuCounter's slots");
    write(
        "percpu",
        &format!(
            "use {}::{{AtomicI64, Ordering}};\nuse crate::hal::{{self, MAX_CPUS}};\n{percpu}",
            ATOMIC.1
        ),
    );
}

/// A file of the kernel over the checker's atomics, without its own tests
/// and its module documentation (which `include!` does not take).
fn source(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join(path);
    println!("cargo::rerun-if-changed={}", path.display());
    let text =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let code = text
        .split_once("#[cfg(test)]\nmod tests")
        .map_or(text.as_str(), |(code, _)| code);
    let code: String = code
        .lines()
        .filter(|l| !l.starts_with("//!"))
        .flat_map(|l| [l, "\n"])
        .collect();
    replace(&code, ATOMIC.0, ATOMIC.1)
}

fn replace(text: &str, from: &str, to: &str) -> String {
    assert_eq!(
        text.matches(from).count(),
        1,
        "the source changed: `{from}` is not in it once; bring tools/modelcheck/build.rs along"
    );
    text.replacen(from, to, 1)
}

fn write(name: &str, text: &str) {
    let to = Path::new(&env::var_os("OUT_DIR").expect("cargo sets it")).join(format!("{name}.rs"));
    fs::write(&to, text).unwrap_or_else(|e| panic!("cannot write {}: {e}", to.display()));
}
