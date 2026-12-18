# Local FreeBSD VM (fallback CI)

When the `otorongo-ci` jail on `abyss-build` is unreachable, these scripts run
the same checks in a local FreeBSD 15.1 amd64 VM under QEMU and KVM.

- Copy them into a VM directory outside the repo (the Phase 1 one is
  `~/Projects/desktop/otorongo-vm/`), with an ssh key `id_ed25519` and a
  cloud-init NoCloud `seed.iso` that creates a wheel user with that key and
  passwordless sudo, and touches `~/.cloud-init-done`.
- `provision-amd64.sh` does the rest:
  1. fetches the official BASIC-CLOUDINIT image and checks it against
     `CHECKSUM.SHA512`;
  2. boots it;
  3. installs `tools/ci/packages.txt`;
  4. syncs the repo;
  5. runs `tools/dev test` and `tools/check-library-evolution.sh`.

`cross-volume.sh` runs the one test that needs two file systems (a move
between volumes, `AcrossVolumesTests`): the VM's UFS root and a tmpfs beside
it. The jail has one file system, so it skips there. Set `VM_DIR` to the VM
directory (`run-amd64.sh` then needs no copy of the scripts, and boots without
a `seed.iso`); it powers the guest off from inside when done.
