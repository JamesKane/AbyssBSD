// SPDX-License-Identifier: BSD-2-Clause
//! Suite `p7` (docs/net/networking.md §17, tests/perf/README.md): the network
//! components, over loopback and over virtio-net to the build server, which
//! runs the far end of each benchmark on the test bridge.
//!
//! Each run boots the installed root with a DHCP `vtnet0` on a tap of the
//! bridge, logs in on the serial console, and runs the bench disk's
//! [`RUN`]: `ubench p7`, then `iperf3`. The server's side, `iperf3 -s` and
//! `ubench p7.peer`, runs for the whole command ([`Peers`]).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use super::{Dirs, doas, parse};
use crate::arch::Arch;
use crate::expect::Session;
use crate::qemu::{Net, Tap, Vm, Vmm};
use crate::util::{self, Result};

/// `iperf3` from FreeBSD's packages, the same build on both guests and as
/// the server's peer: not part of base, so kept, checked, in the
/// distribution directory.
const IPERF3: &str = "iperf3-3.22";
const IPERF3_SHA256: &str = "b8cc467ebe58ff020a95515e0c8eb9d53e3ad0a0cd6c5a232b11aaeb6885666e";

/// The test bridge's address, where the peers listen.
const PEER: &str = "10.77.0.1";
/// The guest's vCPUs: pinned to the server's physical cores 0 to 3
/// ([`crate::qemu::PIN_STRIDE`]), leaving cores 4 and 5 (host CPUs 8 to 11)
/// to the peers and 6 and 7 to `bhyve`'s device threads, so neither side's
/// throughput is the other's bottleneck.
const SMP: u32 = 4;
const PEER_CPUS: &str = "8-11";

/// What the guest runs once root has logged in, given the peer's address:
/// the files from the bench disk (`vtbd0`; the root is on NVMe), device
/// interrupts to CPU 0 as for every suite, the IPv4 address from DHCP,
/// then the benchmarks between one `kbench begin` and `kbench end`.
///
/// `iperf3`'s result is the receiver's rate, turned into nanoseconds per
/// operation (1 KiB; a datagram for `udp.*.small`). `tcp.cpu.*` sends at
/// 1 Gbit/s for 20 s and charges the guest's busy CPU time
/// (`kern.cp_time`: user, nice, system, interrupt) to the data moved.
/// `segments` lines say what TCP sent meanwhile, for whoever looks into a result.
const RUN: &str = r#"#!/bin/sh
peer=$1
rm -f /tmp/ubench /tmp/iperf3 /tmp/libiperf.so.0
cp /mnt/ubench /mnt/iperf3 /mnt/libiperf.so.0 /tmp/ && umount /mnt
sysctl vm.pmap.pti hw.ibrs_active hw.mds_disable_state
for irq in $(vmstat -ai | awk '/virtio_pci|vtnet|nvme/ { sub(/^irq/, "", $1); sub(/:$/, "", $1); print $1 }'); do
	cpuset -l 0 -x "$irq"
done
for i in $(jot 120); do
	ifconfig vtnet0 | grep -q 'inet 10\.77\.0\.' && break
	sleep 1
done
export LD_LIBRARY_PATH=/tmp
rate() {
	awk '/receiver/ { for (i = 2; i <= NF; i++) if ($i == "Kbits/sec") v = $(i - 1) } END { print v + 0 }'
}
segments() {
	netstat -s -p tcp | awk '/packets? sent$/ && !a { a = $1 } /data packets? \(/ && !d { d = $1 }
		/ack-only/ { k = $1 } /window update packets?$/ && !w { w = $1 } END { print a + 0, d + 0, k + 0, w + 0 }'
}
ip() {
	name=$1 scale=$2
	shift 2
	before=$(segments)
	$within /tmp/iperf3 -f k "$@" | rate | awk -v n="$name" -v s="$scale" \
	    '$1 > 0 { printf "kbench %s %.3f ns/op\n", n, s / $1 }'
	echo $before $(segments) | awk -v n="$name" \
	    '{ print "segments", n, "sent", $5 - $1, "data", $6 - $2, "acks", $7 - $3, "windows", $8 - $4 }'
}
cpu() {
	name=$1
	shift
	a=$(sysctl -n kern.cp_time)
	r=$(/tmp/iperf3 -f k -t 20 -b 1000M "$@" | rate)
	b=$(sysctl -n kern.cp_time)
	hz=$(sysctl -n kern.clockrate | sed 's/.*stathz = \([0-9]*\).*/\1/')
	echo $a $b $hz $r | awk -v n="$name" '$12 > 0 {
		busy = 0
		for (i = 1; i <= 4; i++)
			busy += $(i + 5) - $i
		kib = $12 * 1000 / 8 * 20 / 1024
		printf "kbench %s %.3f ns/op\n", n, busy / $11 * 1e9 / kib
	}'
}
echo "kbench begin p7 cpus=$(sysctl -n hw.ncpu)"
/tmp/ubench p7 "$peer" | grep -v -e '^kbench begin' -e '^kbench end'
/tmp/iperf3 -s -D -B 127.0.0.1
sleep 1
ip tcp.lo.s1 8.192e9 -c 127.0.0.1 -t 10 -O 2
ip tcp.lo.s4 8.192e9 -c 127.0.0.1 -t 10 -O 2 -P 4
ip tcp.tx.s1 8.192e9 -c "$peer" -t 10 -O 2
ip tcp.tx.s4 8.192e9 -c "$peer" -t 10 -O 2 -P 4
ip tcp.rx.s1 8.192e9 -c "$peer" -t 10 -O 2 -R
ip tcp.rx.s4 8.192e9 -c "$peer" -t 10 -O 2 -R -P 4
cpu tcp.cpu.tx -c "$peer"
cpu tcp.cpu.rx -c "$peer" -R
ip udp.tx.bulk 8.192e9 -c "$peer" -t 10 -O 2 -u -b 0 -l 1448
ip udp.rx.bulk 8.192e9 -c "$peer" -t 10 -O 2 -u -b 0 -l 1448 -R
ip udp.tx.small 5.12e8 -c "$peer" -t 10 -O 2 -u -b 0 -l 64
ip udp.rx.small 5.12e8 -c "$peer" -t 10 -O 2 -u -b 0 -l 64 -R
echo "kbench end p7"
shutdown -p now
"#;

/// The bench disk's files beyond `ubench`: `iperf3` and its library, from
/// the package, which is fetched once and checked against
/// [`IPERF3_SHA256`].
pub(super) fn iperf3(dirs: &Dirs) -> Result<Vec<PathBuf>> {
    let pkg = dirs.dist.join(format!("{IPERF3}.pkg"));
    if !pkg.exists() {
        let tmp = dirs.dist.join("pkg-fetch");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp)?;
        doas(&["pkg", "fetch", "-y", "-o", &tmp.to_string_lossy(), IPERF3])?;
        let found = util::output(Command::new("find").arg(&tmp).args(["-name", "*.pkg"]))?;
        let found = found
            .lines()
            .next()
            .ok_or_else(|| format!("pkg fetch {IPERF3} left no package"))?;
        fs::copy(found, &pkg)?;
        let _ = doas(&["rm", "-rf", &tmp.to_string_lossy()]);
    }
    let sum = util::output(Command::new("sha256").arg("-q").arg(&pkg))?;
    if sum.trim() != IPERF3_SHA256 {
        return Err(format!("{}: SHA-256 mismatch", pkg.display()).into());
    }
    let dir = dirs.perf.join(IPERF3);
    let files = vec![
        dir.join("usr/local/bin/iperf3"),
        dir.join("usr/local/lib/libiperf.so.0"),
    ];
    if !files.iter().all(|f| f.exists()) {
        fs::create_dir_all(&dir)?;
        util::run(Command::new("tar").arg("-xf").arg(&pkg).arg("-C").arg(&dir))?;
    }
    Ok(files)
}

/// The far ends on the server, bound to [`PEER`] and pinned to
/// [`PEER_CPUS`]: `iperf3 -s` and `ubench p7.peer`. Stopped when dropped.
pub(super) struct Peers(Vec<Child>);

impl Peers {
    pub(super) fn start(ubench: &Path, iperf3: &[PathBuf]) -> Result<Self> {
        let lib = iperf3[1].parent().ok_or("libiperf has no directory")?;
        let mut peers = Self(Vec::new());
        peers.0.push(
            Command::new("cpuset")
                .args(["-l", PEER_CPUS])
                .arg(&iperf3[0])
                .args(["-s", "-B", PEER])
                .env("LD_LIBRARY_PATH", lib)
                .stdout(Stdio::null())
                .spawn()?,
        );
        peers.0.push(
            Command::new("cpuset")
                .args(["-l", PEER_CPUS])
                .arg(ubench)
                .args(["p7.peer", PEER])
                .spawn()?,
        );
        std::thread::sleep(Duration::from_secs(1));
        for p in &mut peers.0 {
            if let Some(status) = p.try_wait()? {
                return Err(format!("a p7 peer exited: {status}").into());
            }
        }
        Ok(peers)
    }
}

impl Drop for Peers {
    fn drop(&mut self) {
        for p in &mut self.0 {
            let _ = p.kill();
            let _ = p.wait();
        }
    }
}

/// The soak's script (docs/net/networking.md §16): `iperf3` both ways, four
/// streams each, for `$2` seconds, between two looks at what the kernel
/// holds. The first look comes after a warm-up, so caches and rings have
/// filled; the second after `TIME_WAIT` has ended.
const SOAK: &str = r#"#!/bin/sh
peer=$1 secs=$2
rm -f /tmp/iperf3 /tmp/libiperf.so.0
cp /mnt/iperf3 /mnt/libiperf.so.0 /tmp/ && umount /mnt
for i in $(jot 120); do
	ifconfig vtnet0 | grep -q 'inet 10\.77\.0\.' && break
	sleep 1
done
export LD_LIBRARY_PATH=/tmp
look() {
	netstat -m | awk -v w="$1" -v free="$(sysctl -n vm.stats.vm.v_free_count)" \
	    -v wired="$(sysctl -n vm.stats.vm.v_wire_count)" '
	    /mbufs in use/ { split($1, a, "/"); m = a[1] }
	    /mbuf clusters in use/ { split($1, a, "/"); c = a[1] }
	    /denied/ { n = split($1, a, "/"); for (i = 1; i <= n; i++) d += a[i] }
	    END { print "soak", w, m + 0, c + 0, d + 0, free, wired }'
}
# Asks for more than is free, so what is only cached gives way, and frees
# it, then waits for the heap to trim what that took: what the looks then
# miss is held.
press() {
	dd if=/dev/zero of=/dev/null count=1 \
	    bs=$(($(sysctl -n vm.stats.vm.v_free_count) * 4096 + 16777216)) 2> /dev/null
	echo "soak press $?"
	sleep 300
	echo "soak rss $(ps -axo rss= | awk '{ n += $1 } END { print n }')"
}
failed=0
leg() {
	/tmp/iperf3 -c "$peer" -t 60 -P 4 -i 0 -f m "$@" > /tmp/leg.out || failed=1
	grep -E 'SUM.*receiver' /tmp/leg.out
}
# Each way alone, then both: with both at once under bhyve one way starves,
# on FreeBSD as here, so `--bidir` alone leaves the other all but idle.
legs() {
	end=$(($(date +%s) + $1))
	while [ "$(date +%s)" -lt "$end" ]; do
		leg
		leg -R
		leg --bidir
	done
}
legs 300
press
look before
(sleep 30; look during) &
legs "$secs"
echo "soak iperf3 $failed"
netstat -s -p tcp | grep -E 'data packets .* retransmitted|retransmit timeouts'
press
look after
shutdown -p now
"#;

/// The most the soak may leave behind from one idle look to the other:
/// mbufs and clusters (a ring's refill), wired pages (4 MiB: a page leaked
/// every three seconds of the hour is over it), and free pages (32 MiB,
/// which the file cache also takes).
const SOAK_SLACK: i64 = 256;
const SOAK_WIRED: i64 = 1024;
const SOAK_FREE: i64 = 8192;

/// What a look found: mbufs, clusters, denied requests, free and wired pages.
fn soak_look(log: &str, which: &str) -> Result<[i64; 5]> {
    let mark = format!("soak {which} ");
    let line = log
        .lines()
        .rev()
        .find_map(|l| l.find(&mark).map(|at| &l[at + mark.len()..]))
        .ok_or_else(|| format!("no `{mark}` line in the console log"))?;
    let v: Vec<i64> = line
        .split_whitespace()
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| format!("bad line `{line}`"))?;
    <[i64; 5]>::try_from(v).map_err(|_| format!("bad line `{line}`").into())
}

/// Whether the two looks in `log` show nothing leaked or refused.
fn soak_verdict(log: &str) -> Result<String> {
    if !log.contains("soak iperf3 0") {
        return Err("an iperf3 run failed".into());
    }
    let [m0, c0, _, f0, w0] = soak_look(log, "before")?;
    let [md, cd, ..] = soak_look(log, "during")?;
    let [m1, c1, denied, f1, w1] = soak_look(log, "after")?;
    let seen = format!(
        "mbufs {m0} -> {md} -> {m1}, clusters {c0} -> {cd} -> {c1}, denied {denied}, \
         free pages {f0} -> {f1}, wired {w0} -> {w1}"
    );
    // Counts that never move would show no leak either.
    if md <= m0 {
        return Err(format!("no mbufs in use under load: {seen}").into());
    }
    if m1 - m0 > SOAK_SLACK
        || c1 - c0 > SOAK_SLACK
        || denied != 0
        || f0 - f1 > SOAK_FREE
        || w1 - w0 > SOAK_WIRED
    {
        return Err(format!("the soak left something behind: {seen}").into());
    }
    Ok(seen)
}

/// Boots `disk` (the installed root, on NVMe) with the bench disk and a tap
/// on the test bridge, logs in as root, and runs the bench disk's script
/// with `args` after the peer's address; waits up to `wait` for the guest
/// to power off. Returns the console log and whether it did.
fn boot_and_run(
    disk: &Path,
    bench_disk: &Path,
    log: &Path,
    args: &str,
    wait: Duration,
) -> Result<(String, bool)> {
    let vm = Vm {
        smp: SMP,
        mem: "2G".into(),
        nvme: true,
        extra_disk: Some(bench_disk.to_path_buf()),
        pin: true,
        net: Some(Net::Bridge(Tap::new()?)),
        ..Vm::new(Vmm::Bhyve, Arch::X86_64, disk.to_path_buf())
    };
    let mut session = Session::start(vm, log)?;
    let started = (|| -> Result<()> {
        crate::net::login(&mut session, Duration::from_secs(600), &["panic:"])?;
        session.send(&format!(
            "mount -o ro /dev/vtbd0 /mnt && sh /mnt/run.sh {PEER}{args}\n"
        ))
    })();
    let exited = session.finish(wait)?;
    started?;
    Ok((fs::read_to_string(log)?, exited))
}

/// A probe (`net-soak --probe`): boots as [`soak`] does and runs the bench
/// disk's script, which powers the guest off; returns its `probe` lines and
/// the profiler's `prof` ones.
pub(super) fn probe(disk: &Path, bench_disk: &Path, log: &Path, secs: u64) -> Result<String> {
    let (text, exited) = boot_and_run(
        disk,
        bench_disk,
        log,
        &format!(" {secs}"),
        Duration::from_secs(secs + 1200),
    )?;
    let mut seen = String::new();
    let mut last = "";
    for l in text.lines().map(|l| l.trim_end_matches('\r')) {
        // The profiler's lines come twice when the console echoes them.
        if (l.starts_with("probe ") || l.starts_with("prof ")) && l != last {
            seen.push_str(l);
            seen.push('\n');
            last = l;
        }
    }
    if !exited {
        seen.push_str("probe: the guest did not power off\n");
    }
    Ok(seen)
}

/// The soak: boots `disk` with the bench disk on the test bridge, runs
/// [`SOAK`] for `secs` seconds, and judges the two looks.
pub(super) fn soak(disk: &Path, bench_disk: &Path, log: &Path, secs: u64) -> Result<String> {
    let (text, exited) = boot_and_run(
        disk,
        bench_disk,
        log,
        &format!(" {secs}"),
        Duration::from_secs(secs + 2000),
    )?;
    soak_verdict(&text).map_err(|e| format!("{}: {e} (exited: {exited})", log.display()).into())
}

/// The soak's script.
pub(super) fn soak_script() -> &'static str {
    SOAK
}

/// What suite `p7.pf` does before the benchmarks: loads `pf` with a short
/// rule set that keeps state. The connection benchmarks leave more states than
/// the usual limit has room for.
const PF: &str = "\
kldload pf
pfctl -ef - << END || exit 1
set limit states 2000000
block in
pass out
pass in on lo0
pass in on vtnet0 inet proto icmp
pass in on vtnet0 proto { tcp udp } from 10.77.0.1
END
pfctl -s rules
";

/// Suite `p7.wg`, in place of the benchmarks of `p7`: `iperf3` through a
/// `wg` tunnel between two VNET jails of the guest, joined by an `epair`, so
/// that both ends' work is counted; `wire.*` is the same without the tunnel.
const WG: &str = r#"kldload -n if_wg if_epair
e=$(ifconfig epair create)
k1=AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=
k2=AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=
p1=$(echo $k1 | wg pubkey) p2=$(echo $k2 | wg pubkey)
end() { # number, epair's end, key, the other's key, the other's number
	jail -c name=w$1 path=/ vnet persist
	ifconfig $2 vnet w$1
	jexec w$1 ifconfig lo0 inet 127.0.0.1/8 up
	jexec w$1 ifconfig $2 inet 192.0.2.$1/24 up
	jexec w$1 ifconfig wg0 create
	echo $3 | jexec w$1 wg set wg0 listen-port 5182$1 private-key /dev/stdin \
	    peer $4 endpoint 192.0.2.$5:5182$5 allowed-ips 10.9.0.$5/32
	jexec w$1 ifconfig wg0 inet 10.9.0.$1/24 up
}
end 1 $e $k1 $p2 2
end 2 ${e%a}b $k2 $p1 1
jexec w1 /tmp/iperf3 -s -D
within="jexec w2"
sleep 1
$within ping -q -c 3 10.9.0.1
echo "kbench begin p7 cpus=$(sysctl -n hw.ncpu)"
ip wg.tcp.s1 8.192e9 -c 10.9.0.1 -t 10 -O 2
ip wg.tcp.s4 8.192e9 -c 10.9.0.1 -t 10 -O 2 -P 4
ip wg.udp.bulk 8.192e9 -c 10.9.0.1 -t 10 -O 2 -u -b 0 -l 1392
ip wg.udp.small 5.12e8 -c 10.9.0.1 -t 10 -O 2 -u -b 0 -l 64
ip wire.tcp.s1 8.192e9 -c 192.0.2.1 -t 10 -O 2
echo "kbench end p7"
shutdown -p now
"#;

/// The bench disk's script.
pub(super) fn script(suite: &str) -> String {
    const BEGIN: &str = "echo \"kbench begin";
    if suite == "p7.wg" {
        let (setup, _) = RUN.split_once(BEGIN).unwrap_or((RUN, ""));
        return format!("{setup}{WG}");
    }
    let before = match suite {
        "p7.pf" => PF,
        // Loaded, and not enabled: it hooks nothing.
        "p7.pfoff" => "kldload pf\npfctl -s info | head -1\n",
        _ => "",
    };
    RUN.replace(BEGIN, &format!("{before}{BEGIN}"))
}

/// One run: boots `disk` and runs [`RUN`], which powers the guest off.
pub(super) fn run_one(
    disk: &Path,
    bench_disk: &Path,
    log: &Path,
) -> Result<Vec<(String, f64, String)>> {
    let (text, exited) = boot_and_run(disk, bench_disk, log, "", Duration::from_secs(1800))?;
    parse(&text).map_err(|e| format!("{}: {e} (exited: {exited})", log.display()).into())
}

#[cfg(test)]
mod tests {
    use super::soak_verdict;

    #[test]
    fn soak_judges_what_it_left() {
        let log = |m, d, f, w| {
            format!(
                "soak before 1000 900 0 400000 9000\nsoak during 2000 900 0 400000 9000\n\
                 soak iperf3 0\nsoak after {m} 900 {d} {f} {w}\n"
            )
        };
        assert!(soak_verdict(&log(1100, 0, 399_500, 9500)).is_ok());
        assert!(soak_verdict(&log(5000, 0, 399_500, 9500)).is_err());
        assert!(soak_verdict(&log(1100, 3, 399_500, 9500)).is_err());
        assert!(soak_verdict(&log(1100, 0, 390_000, 9500)).is_err());
        assert!(soak_verdict(&log(1100, 0, 399_500, 12000)).is_err());
        assert!(soak_verdict("soak before 1 1 0 1 1\nsoak after 1 1 0 1 1\n").is_err());
        // Counts that do not move prove nothing.
        let flat =
            "soak before 0 0 0 1 1\nsoak during 0 0 0 1 1\nsoak iperf3 0\nsoak after 0 0 0 1 1\n";
        assert!(soak_verdict(flat).is_err());
    }
}
