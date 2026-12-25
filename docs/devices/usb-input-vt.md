# USB, input and virtual terminals

Status: built

The xHCI driver, the USB bus and hubs, HID and the input class, `vt` virtual terminals, and USB mass storage. FreeBSD
specifies what userland sees, not the source of the code. Behavior reference: sys/dev/usb (controller/xhci.c,
usb_hub.c, usb_device.c, usb_transfer.c, input/usbhid.c, storage/umass.c), sys/dev/hid, sys/dev/kbd, sys/dev/kbdmux,
sys/dev/evdev, sys/dev/vt, sys/teken. Where FreeBSD has no driver (UAS, virtio-input): xHCI 1.2, USB 2.0 and 3.2, HID
1.11 and its usage tables, T10 SAM/SPC/SBC and UAS-2, virtio 1.2 §5.8. USB audio is in [audio.md](audio.md).

## 1. Goals and scope

- **FreeBSD's userland view.** The names (`xhci0`, `usbus0`, `uhub0`, `usbhid0`, `hidbus0`, `hkbd0`, `hms0`, `umass0`,
  `da0`, `ttyv0`…), `devinfo`/`pnpinfo` strings, `devctl` events, `/dev` nodes, `usbconfig` output, the kbd, `vt` and
  `consio` ioctls and the evdev ABI. `kbdcontrol`, `vidcontrol`, `moused`, `usbconfig`, `getty` and `login` run
  unmodified. The ground truth is stock FreeBSD on the same QEMU machines (`tests/corpus/freebsd/usb/`).
- **Hardware of the reference machines:** xHCI on PCI (AMD, ASMedia) and on ACPI (`PNP0D10`, the Sky1's ten hosts),
  USB 2 and 3 hubs, HID keyboards and mice, USB disks.
- **Hot plug is ordinary.** A device can leave at any moment, mid-transfer, with its file system mounted. I/O fails
  with `ENXIO`; nothing panics or leaks DMA.
- **Testable on the host.** TRB and context encoding, descriptors, HID report descriptors, SCSI CDBs and sense data and
  the terminal emulator are `lib/` or `hw` crates, tested and fuzzed on the host.
- **Performance parity** for `vt` text output (§10).

What is not built is in §11.

## 2. Principles

1. **The hardware owns the rings; the types say whose turn it is.** A TRB slot belongs to producer or consumer, by the
   cycle bit. Ring types make writing a controller-owned slot impossible; the event ring's dequeue pointer only moves
   past what was read.
2. **A request is completed exactly once.** A `Transfer` is an owned value handed to an endpoint and handed back in a
   `Completion`. Cancellation, timeout, stall and unplug are ways to complete it, never to lose it.
3. **Matching is on interfaces, as in FreeBSD.** A device's interfaces are the children drivers match; a driver wanting
   the whole device (a hub) matches its device class.
4. **Transports below, classes above.** HID is a bus (`hidbus`) whose transport is USB today and could be I2C. Input
   devices publish to the input class, disks to the storage class, terminals to the tty layer. A class never knows the
   transport.
5. **One thread explores a bus.** Connects, disconnects, resets and enumeration on a bus are serialized by its explore
   thread, as `usb_explore`. Transfers do not go through it.

Boot ordering rules (numbering depends on them):

- Until a bus's first exploring is done (root hub attached, then passes until no new hub appears) it holds the root
  mount (`root_mount_hold`, as `usbusN`): a root not found yet is waited for, with `Root mount waiting for:` each
  second. A root already present mounts at once. The ktests wait for the holds too.
- A hub found on a port is explored at once, before the next port (as `uhub_explore_sub`), so devices behind hubs are
  numbered as on FreeBSD.
- Root hubs come in bus-unit order, each after the previous has its `uhub`, and no bus explores until every root hub
  exists.
- `USB_READ_DIR` (§5.5), and so `usbconfig`, lists root hubs by bus, then the first exploring's devices by bus and
  index, then later ones as they come.
- Every xHCI bus is USB 3.0 (`5.0Gbps Super Speed USB v3.0`) with a SuperSpeed root hub, whatever its ports.

## 3. Crates

| Crate | Contents |
|---|---|
| `drivers/usb/xhci/hw` | Pure, host-tested, fuzzed: register layouts, TRBs, rings, contexts (32- and 64-byte), event decoder |
| `drivers/usb/xhci/driver` | The controller, on PCI and ACPI |
| `lib/protocol/usb` | Standard descriptors and requests, speeds, route strings, the data-only parts of `ugen` |
| `lib/protocol/hid` | Report-descriptor parser, report extraction, usage tables, `hidmap` |
| `lib/protocol/scsi` | CDBs, `INQUIRY`/`READ CAPACITY` data, sense data, BBB CBW/CSW, UAS IUs |
| `lib/protocol/vtterm` | The terminal emulator |
| `sys/usb` | The bus: devices, endpoints, transfers, explore thread, enumeration, hubs, `ugen` and `/dev/usb` |
| `sys/hid` | `usbhid` (the USB transport), `hidbus`, `hidraw`, `hidmap`'s kernel half |
| `sys/input` | The input class: kbd and `kbdmux`, keymaps, `sysmouse` |
| `sys/evdev` | `/dev/input/eventN`, client queues, `EVIOC*`, `kern.evdev` |
| `sys/vt` | Virtual terminals: windows over `vtterm`, renderer, switching, console sink |
| `drivers/input/{hkbd,hms,hcons,hsctrl}` | Keyboard, mouse, consumer-control and system-control drivers on `hidbus` |
| `drivers/input/virtio-input` | virtio keyboards and tablets |
| `drivers/usb/umass` | Mass storage, BBB and UAS, publishing `da*` |

`drivers/gpu/firmware/fb-console` is the early console. `sys/vt` takes the framebuffer over when it starts, and the
early console's contents become `ttyv0`'s first screen.

## 4. xHCI

### 4.1 Attach

- **PCI** (class `0c0330`) and **ACPI** (`PNP0D10`, `_CRS` memory and interrupt) attach the same core; the front ends
  differ only in how they get registers and interrupts. QEMU's `virt` has xHCI on PCI only.
- **Handoff.** The USB legacy support extended capability is claimed from firmware (OS-owned semaphore, wait for the
  BIOS-owned bit to clear, SMI enables off) before reset.
- **Setup.** Halt, reset, wait for `CNR`; program `MaxSlotsEn`, DCBAA, scratchpad buffers (count from `HCSPARAMS2`),
  command ring, one event ring per interrupter. The context size (`HCCPARAMS1.CSZ`) is a type parameter of the context
  views.
- **Interrupts.** MSI-X with one interrupter per vector up to the CPU count (transfers steered by endpoint), else MSI
  with one, else INTx. The filter acknowledges `IMAN.IP` and wakes the interrupter's thread, which drains the event ring
  and moves `ERDP` once per batch.
- **DMA.** One `DmaTag` from the controller's constraints (`AC64`; 4 KiB boundary rules for rings and contexts; 64 KiB
  TRB boundary for data). Rings and contexts are `DmaCoherent`; data is mapped per transfer and split at 64 KiB.

### 4.2 Rings

`ProducerRing` (command and transfer rings) hands out a `Reservation` of n TRBs; commit writes the first TRB's cycle bit
last, after a release fence, so the controller never sees a half-written chain. Link TRBs and toggle-cycle are the
ring's business. Each enqueued TRB's physical address is returned for matching completions. `EventRing` reads TRBs while
their cycle bit matches the consumer state and yields typed `Event`s.

### 4.3 Commands

The command ring is shared; a `CommandTicket` is completed by the matching `CommandCompletion` (by TRB address). Callers
sleep with a 5 s timeout; on timeout the driver aborts the ring (`CRCR.CA`) and the command completes `Aborted`.

### 4.4 Endpoints and transfers

Each endpoint context has a transfer ring and a table from TRB address to in-flight `Transfer`. Control transfers are
setup, data, status; bulk and interrupt are normal TRBs with an event data TRB at the end, so a short packet still
reports the whole transfer. A `Transfer` event completes the transfer whose last TRB it names, length from the residue.

- A **stall** completes with `Stalled` and leaves the endpoint halted until the owner clears it
  (`CLEAR_FEATURE(ENDPOINT_HALT)` then reset endpoint, one `sys/usb` call). **Babble** and **transaction errors**
  complete with their status and the endpoint is reset.
- **Timeout and cancel** stop the endpoint, complete every pending transfer with `Cancelled` or `TimedOut` and move the
  dequeue pointer past them.
- **Bulk streams** (UAS) give each stream its own ring under one endpoint: `open_streams` reconfigures the bulk
  endpoints (dropped and added in one Configure Endpoint) with a linear stream context array bounded by the request,
  `MaxPSASize` and the companion descriptor. A stream's event is matched by the ring holding its TRB. A timeout or
  `abort_stream` cancels one stream (stop, move its dequeue) and rings the others again.
- **Isochronous** (`Transfer::isochronous`): one transfer descriptor per frame, with TBC and TLBPC burst counts, frame
  identifier and start-isochronous-as-soon-as-possible; per-frame actual lengths come back in `IsocActual`.
- **Alternate settings** (`HostController::reconfigure`, `UsbDevice::set_interface`): endpoints are dropped and added
  as two commands, as the controller requires.

### 4.5 Root hub

The controller's ports are presented to `sys/usb` as a hub through the same `Ports` trait as external hubs: status and
change bits, reset (warm reset on USB 3), power, speed. `PortStatusChange` kicks the explore thread. USB 2 and USB 3
port pairs come from the supported-protocol capabilities.

## 5. The USB bus

### 5.1 Devices and identity

`sys/usb` keeps a table of `UsbDevice`s per bus: speed, route string, parent hub and port, slot, address, device
descriptor, active configuration, endpoints. Interfaces become children of the framework node of the device's parent
hub, each with `Ident::Usb(UsbIdent)` (vendor, product, release, device class/subclass/protocol, interface
class/subclass/protocol, interface number, configuration). Drivers match on vendor and product, interface class, or
device class, ranked as `usb_lookup` (vendor-specific over class). The child's bus data is a `UsbInterface`:
descriptors, typed pipes and the default control pipe. See [model.md](../drivers/model.md).

### 5.2 Enumeration

On a connect the explore thread resets the port, reads the speed, enables a slot, addresses the device (with `BSR` first
for full speed, to read 8 bytes and set ep0's max packet), reads the device and configuration descriptors (sized by
`wTotalLength`), the strings FreeBSD reads and the BOS on USB 3, picks configuration 1 unless a quirk says otherwise,
configures endpoints, sets the configuration and adds each interface as a child. Attaching drivers is the framework's
job; enumeration does not wait for it.

A disconnect marks the device `Gone`: pipes fail new transfers, in-flight ones complete with `Gone`, the framework
detaches the children, and the slot is disabled when the last pipe is dropped.

An interface's node is **deleted**, not only detached, when its device is unconfigured or unplugged, when
`USB_IFACE_DRIVER_DETACH` takes its driver, and when its hub stops (`Manager::delete_child`). A node left behind keeps
the interface and so the `UsbDevice`, leaking one per unplug.

### 5.3 Hubs

`uhub` matches device class 9 and implements `Ports` over hub-class requests and the status-change interrupt endpoint.
USB 2 hubs with transaction translators set the slot's TT fields (`MTT` for multi-TT); USB 3 hubs get `SET_HUB_DEPTH`
and the route string. The root hub is `uhub0` on `usbus0`.

### 5.4 Pipes and transfers

`ControlPipe::request` is synchronous (needs a `Sleepable`). `BulkPipe::submit` and `InterruptPipe::submit` take a
`Transfer` (buffer, length, short-OK and zero-packet flags, timeout) and a `Done`: a callback run in the interrupter's
thread, or a sleepable wait. A rejected submission hands the transfer back. Interrupt pipes keep a fixed number of
transfers queued; a HID driver resubmits in its completion.

### 5.5 `ugen` and `/dev/usb`

`usbconfig` and libusb (`libusb20`, `ugen20` backend) use `/dev/usbctl`, `/dev/usb/B.D.E` and the `/dev/ugenB.D` links
with `usb_ioctl.h`'s `USB_*` requests (`sys/usb/src/ugen`). Layouts are in `lib/base/abi/src/usb.rs` (checked by
`abi-check`); data-only logic is in `lib/protocol/usb/src/ugen.rs`.

- **Nodes.** `/dev/usbctl` is `root:operator` 0644. A device gets `usb/B.D.0` and `ugenB.D` when addressed, and
  `usb/B.D.E` per endpoint number of its configuration (all alternate settings; read for IN, write for OUT) while
  configured, `root:operator` 0600, removed with the device or configuration, last made first. The root hub is `ugenB.1`
  with FreeBSD's xHCI root hub descriptors and answers standard requests itself.
- **Finding devices.** Nodes name a location (bus, index); each request finds the device there and fails with `ENXIO`
  once it left. A device's session (kept over re-enumeration) tells it from one plugged in later at the same place;
  endpoint opens end with their configuration. Each open of the control node is its own FIFO pair (64 at most); an
  endpoint node opens once per direction (`EBUSY`).
- **`/dev/usbctl`.** `USB_READ_DIR` lists links in creation order; `USB_GET_TEMPLATE`/`USB_SET_TEMPLATE`
  (`PRIV_DRIVER`) keep `hw.usb.template`, which nothing reads.
- **Device requests.** `USB_GET_DEVICEINFO`, descriptors (`USB_GET_FULL_DESC` reads another index),
  `USB_GET_STRING_DESC`, `USB_GET_CONFIG`, `USB_GET_ALTINTERFACE`, `USB_GET_PLUGTIME`, `USB_GET_POWER_MODE`,
  `USB_GET_POWER_USAGE`, `USB_GET_DEV_PORT_PATH`, `USB_DEVICESTATS`, `USB_GET_IFACE_DRIVER`,
  `USB_IFACE_DRIVER_ACTIVE`, endpoint FIFOs' descriptors.
- **Control transfers.** `USB_DO_REQUEST` needs write access; `SET_ADDRESS`, `SET_CONFIGURATION` and `SET_INTERFACE`
  need `PRIV_DRIVER`; a standard request to an endpoint needs that endpoint, and clearing its halt resets the
  controller's side too. A short read is `EIO` unless `USB_SHORT_XFER_OK`.
- **Changing the device.** `USB_IFACE_DRIVER_DETACH` (`PRIV_DRIVER`) detaches an interface's driver
  (`umass0: at uhub0, port 4, addr 1 (disconnected)`); none attaches until the device is configured again.
  `USB_DEVICEENUMERATE`, `USB_SET_CONFIG` and `USB_SET_POWER_MODE` off and on run on the explore thread, and the request
  waits until the new device is in place with its drivers attached (returning earlier leaves `libusb_reset_device` with
  no device or driver). Re-enumeration keeps index, `plugtime`, session and power mode, so libusb handles stay good.
  Hubs start in `SAVE`, other devices in `ON`.
- **FIFO transfers** (`USB_FS_*`, `ugen/fs.rs`): `INIT`, `OPEN` (and `_STREAM`), `START`, `COMPLETE`, `STOP`,
  `CLEAR_STALL_SYNC`, `CLOSE`, `UNINIT`, with `usbd_transfer_setup`'s sizes. A descriptor closed without `UNINIT` has
  its transfers cancelled by the explore thread. A short frame read ends the transfer unless
  `USB_FS_FLAG_MULTI_SHORT_OK` and is `USB_ERR_SHORT_XFER` unless a short flag is set; `FORCE_SHORT` ends a whole-packet
  write with a zero-length one. A control transfer's first frame is its setup packet. `poll` and kqueue report
  completions (`POLLIN` on a read descriptor). Isochronous endpoints return `EINVAL` here.
- **Knobs.** `hw.usb` has FreeBSD's for the parts present. `hw.usb.ugen.debug` logs each request; other debug levels
  are only kept. There are no `dev.ugen` nodes, as on FreeBSD.

Differences (alternate settings, `read(2)`/`write(2)` on endpoint nodes, isochronous, power saving, quirks, hub-class
requests to the root hub) are in [deviations.md](../overview/deviations.md). `tests/user/usbtest.c` checks nodes and
libusb here and on FreeBSD (`freebsd-usertests --usb`); the QEMU shell cases run stock `usbconfig` against its recorded
output (`tests/corpus/freebsd/usb/qemu/usbconfig-ugen.txt`).

## 6. HID and the input class

### 6.1 `hidbus`

`usbhid` (in `sys/hid`) attaches to interface class 3, reads the report descriptor and makes a `hidbus` with one child
per top-level application collection. `HidTransport` (get and set report, set idle, set protocol, interrupt-in stream,
output reports) is what an I2C-HID transport would implement.

- The interrupt-in stream runs only while a child wants it (`intr_start`/`intr_stop`, as `hid_intr_start`); when none
  is started the transport pauses (`HidTransport::pause` must not sleep). `hkbd` starts at attach; `hms` on first open
  of its evdev node, stopping at last close.
- `lib/protocol/hid` never panics on a bad descriptor: it errors and `usbhid` falls back to boot protocol where
  supported. An interface with no descriptor attaches with an empty one, so nothing binds.
- **`hidraw`** (`sys/hid/src/hidraw.rs`) is loadable, as on FreeBSD: after `kldload hidraw` (or `hidraw_load=YES`)
  every `hidbus` gets a child at index 255 beside its other children. `/dev/hidrawN` is `root:operator` 0600, one open.
  An open starts the stream and queues whole reports (63 at most, ID byte kept). `read(2)` returns a report, or after
  `HIDRAW_GET_REPORT_DESC` (uhid mode) input-report-sized chunks, or with `HIDRAW_SET_IMMED` one `GET_REPORT`.
  `write(2)` sends an output report on the interrupt OUT pipe, else by `SET_REPORT`. The uhid-style `HIDRAW_*` and
  Linux-style `HIDIOC*` requests, poll and kqueue work. Test: `tests/user/hidraw.c`.

### 6.2 Keyboards and mice

- `hkbd`: key events with rollover detection, LEDs back as output reports, autorepeat by the kbd layer.
- `hms`: relative and absolute pointers and buttons, vertical and horizontal wheel.
- `hcons` (page 0x0c usage 1) and `hsctrl` (Generic Desktop 0x80): volume, mute, media, brightness, browser and
  application keys; power, sleep, wake. Each has its own evdev device (phys `hconsN`/`hsctrlN`) with FreeBSD's tables. A
  relative Volume becomes one press and release per step. The power key is only an evdev `KEY_POWER`, as on FreeBSD.
- `hms`, `hcons` and `hsctrl` share `hidmap` (`lib/protocol/hid::hidmap`, kernel half `sys/hid::hidmap`): probe a
  collection against a driver's tables, one item per mapped value, events only for changed values; a report's merged
  presses and releases are sent in code order. FreeBSD's quirks are kept: values past a short report read 0, and a range
  array reports its map entry's first code. It adds `dev.<driver>.N.debug`. QEMU has no device with consumer or system
  collections: the ktest `hcons_and_hsctrl_on_a_media_key_interface` uses a captured Orange Pi keyboard interface, and
  `tests/user/hcons.c` reads the events.
- `virtio-input` (`vtinputN`) builds an evdev device from config space and keeps the event queue full. A device with HID
  keyboard keys is also a `kbd` (the class repeats; the device's repeats are dropped; LEDs go back on the status queue);
  any other reports straight to evdev.

### 6.3 The input class

`KbdSource` and `PointerSource` are the driver traits; above them `sys/input` provides:

- **kbd** (after `kbd.c`, `kbdmux.c`, `hkbd.c`):
  - Each keyboard is `kbdN` at the lowest free index, node named for its driver, link `/dev/kbdN`. `kbdmux0` is `kbd0`
    (there is no `atkbd`).
  - Drivers report HID usages. The class repeats the last key (`kb_delay1`, `kb_delay2`) and reads in the keyboard's
    mode: `K_RAW` (AT set-1 scancodes with prefixes and PrintScreen's and Pause's fake Shift and Ctrl), `K_CODE`, or
    `K_XLATE` (keymap actions, dead keys, Alt-keypad compose). Default keymap, accent map and function strings are
    `kbdtables.h`'s.
  - One owner at a time (`kbd_allocate`). `kbdmux0` takes each keyboard in `K_RAW`; the console owns `kbdmux0` and makes
    its actions terminal input; Ctrl-Alt-Delete signals `init`. So on a running system every node is `EBUSY`, as on
    FreeBSD. Otherwise an open node owns its keyboard.
  - Requests: `KDGKBMODE`/`KDSKBMODE`, `KDGETLED`/`KDSETLED`, `KDGKBSTATE`/`KDSKBSTATE`, repeat (`KDSETREPEAT`,
    `KDGETREPEAT`, `KDSETRAD`), `KDGKBINFO`, `KDGKBTYPE`, `KBADDKBD`/`KBRELKBD`, keymaps, deadkeys, function keys.
    `kbdmux0` passes locks, LEDs, repeat and keymaps to its keyboards. Keymap and accent map are copied by pointer (too
    big for an argument). `vt`'s tty requests (§7.4) are how `kbdcontrol` reaches the keyboard.
- **evdev** (after `evdev.c`, `cdev.c`):
  - A device has name, phys, uniq, `input_id`, event bits, absinfo, properties, at the lowest free unit. FreeBSD's
    filters apply: repeat for a re-pressed key where the device has `EV_REP` without soft repeat, fuzz smoothing,
    dropping of unchanged key, LED, switch and absolute states, zero relative motion and empty reports.
  - Each open has a ring of eight reports (size as `evdev_estimate_report_size`). Readers see only whole reports,
    stamped at `SYN_REPORT` with the realtime or monotonic clock; overflow empties the ring and leaves `SYN_DROPPED`.
    `EVIOCGRAB` and `EVIOCREVOKE` as FreeBSD. Driver `open`/`close` run at first open and last close; writes inject
    through `event`.
  - `kern.evdev.input.N.{name,id,phys,uniq,props}` and bit sets, in FreeBSD 15's formats. Keyboards publish through the
    kbd layer when `rcpt_mask` has `HW_KBD`; `kbdmux` has its own device.
- **sysmouse** (`sys/input/src/sysmouse.rs`): `/dev/sysmouse` and `/dev/consolectl` (`vt_sysmouse.c`,
  `vt_consolectl.c`). `moused` reads mice through evdev and reports to `CONS_MOUSECTL`; `/dev/sysmouse` serves packets
  at level 0 (MouseSystems, 5 bytes) or level 1 (8 bytes, wheel and buttons 4–10), with `MOUSE_GETHWINFO`,
  `GETMODE`/`SETMODE`, `GETLEVEL`/`SETLEVEL`, `GETSTATUS`. The evdev "System mouse" is `event1`, reporting under
  `rcpt_mask` `SYSMOUSE`. Test: `tests/user/mouse.c`.

## 7. Virtual terminals

### 7.1 Model

`sys/vt` owns the framebuffer and has twelve windows (`VT_MAXWINDOWS`, `ttyv0`–`ttyvb`), each a `Tty` (the `sys/tty`
line discipline) whose output feeds a `vtterm` emulator. One is visible; `kbdmux` input goes to its tty. Alt-F*n* and
`VT_ACTIVATE` switch; Scroll Lock enters scrollback.

### 7.2 The emulator

`lib/protocol/vtterm` is `teken` in xterm mode (`/etc/ttys` gives `ttyv*` type `xterm`): ECMA-48, FreeBSD's DEC private
modes, 8 and 256 colors, bold and reverse, UTF-8, line drawing, tabs, scroll regions, insert and delete, device queries.
Answers to queries are dropped, as `termteken_respond` does. The screen is `vt_buf`'s: a ring with 500 history rows,
32-bit cells (`term_char_t`), damage per row; whole-screen scroll moves the ring. It departs from `teken` only where
`teken` would leave the cursor outside the window (a resize growing one dimension and shrinking the other; wrapping in a
window narrower than a character). `teken_differential` compares screens with FreeBSD's `teken` over 1000 pseudo-random
streams (`tests/corpus/vtterm/`).

### 7.3 Rendering

Only cells that differ from what is on screen are drawn, from a glyph cache in the framebuffer's pixel format, scrolling
by copying rows where cheaper. Drawing runs in the `vtflush` thread at most 25 frames a second (`VT_TIMERFREQ`); hidden
windows draw nothing. The font is 8×16 unless `vidcontrol -f` loads another. Windows are sized in font cells (at most
512×150) and centered.

### 7.4 The console

- Kernel messages go to serial and to window 0 in the kernel rendition, NL as CR NL.
- `/dev/console` is the terminal `cninit` picks from `boothowto`: `ttyu0` with `RB_SERIAL`, else `ttyv0` if there is a
  framebuffer. The bits come from `boot_serial` and `boot_multicons` (each set unless "no"), else as FreeBSD's EFI loader
  infers from the consoles: both, serial first, so QEMU and bhyve boot serial-primary. With `RB_MULTIPLE` the kernel
  prints `Dual Console: ...` after the root mounts.
- Panics write to window 0 and draw at once, if the panicking code holds none of `vt`'s locks.
- **Fonts** per window: `PIO_VFONT` (checked as `vtfont_load`; four maps) resizes the window keeping contents and
  sending `SIGWINCH`; `PIO_VFONT_DEFAULT` restores. `TIOCGWINSZ` gives whole-display pixels.
- **Keys** as `vt_processkey`: machine keys, switching, special-key strings from the visible emulator, scroll mode.
- **Switching** as `vt_proc_window_switch`: only to an open terminal or the console; refused under `VT_LOCKSWITCH`; with
  `VT_PROCESS` the controller gets its release signal and answers `VT_RELDISP`, or after `kern.vt.deadtimer` (15 s) the
  switch goes ahead. Each window keeps its keyboard mode and lock state.
- **Requests:** the keyboard's, `KDGETMODE`/`KDSETMODE`, `CONS_GETINFO`, `GETVERS`, `GET`, `HISTORY`, `CLRHIST`,
  `BELLTYPE`, `BLANKTIME`, `MOUSECTL`, `MODEINFO` (nothing), `GIO_SCRNMAP`, `PIO_VFONT*`, `VT_*`; `CONS_SETKBD` and
  `CONS_RELKBD` change the console keyboard (with none, keyboard requests succeed and do nothing).
- `KDENABIO` gives the thread I/O ports (root, `PRIV_IO`): on amd64 IOPL 3, kept across `fork`, cleared by `exec`;
  nothing on arm64.
- **Framebuffer:** `FBIOGTYPE` (`FBTYPE_EFIFB`), `FBIO_GETLINEWIDTH`, `GETRGBOFFS`, `GETWINORG`, `GETDISPSTART`,
  `FBIO_BLANK` (blacks the display, keeps cells). `mmap` through `ttyv*` (for X's `scfb`): shared only, writable only
  from a window open for writing, inside `fb_size`, write-combining; device pager objects in `sys/vm`.
- **Bell:** each one is reported to `devd` (`!system=VT subsystem=BELL`). It sounds only with `kern.vt.enable_bell`,
  not quieted and with a pitch (console window 800 Hz 50 ms); PC speaker on amd64, `ENODEV` on arm64.
- `kbdcontrol` and `vidcontrol` work (`tests/user/vtools.c`); `tests/user/vt.c` passes here and on FreeBSD.

## 8. USB mass storage

`umass` attaches to class 8, subclass 6, protocol `0x50` (BBB) or `0x62` (UAS) and publishes one `da*` per LUN to the
storage class, without CAM in the I/O path. CAM's user interface sees each interface as a `umass-sim` bus and each LUN as
a device with a `pass*` beside its `da*`: `XPT_SCSI_IO` from `camcontrol` or smartmontools is queued with the disk's
requests. See [model.md](../drivers/model.md).

Workers run one per command the transport takes at once and retry as `da` does (up to four): after `UNIT ATTENTION`, a
becoming-ready `NOT READY`, `BUSY`/`TASK SET FULL`, and a recovered transport. LUNs come from Get Max LUN (BBB) or
`REPORT LUNS` (UAS); LUN 0 must be a disk, other non-disks are skipped.

- **BBB:** CBW, data, CSW, with residue and phase errors, bulk-only reset recovery (class reset, clear both halts), and
  `REQUEST SENSE` right after a failed command.
- **UAS:** command, status, data-in and data-out pipes found by pipe usage descriptors. On USB 3 the status and data
  pipes get 15 streams and a command's tag is its stream; half are command tags (7 workers), half their task management
  tags. On USB 2, one command at a time (`READ READY`/`WRITE READY`, data, sense IU). A broken command gets
  `ABORT TASK`, then `LOGICAL UNIT RESET`, then all halts cleared; only its own streams' transfers are taken back.
  FreeBSD has no UAS driver; the attach line is `umassN:  SCSI over UAS; quirks = 0x0`.
- **Commands:** `INQUIRY`, `TEST UNIT READY`, `READ CAPACITY(10)` then `(16)` past 2 TiB, `READ`/`WRITE(10/16)`,
  `SYNCHRONIZE CACHE`, `MODE SENSE`, `REPORT LUNS`.
- **Unplug:** pending requests complete `ENXIO` and the disk is revoked. As `ffs_fsfail_cleanup`, the first failed I/O
  (or the syncer finding writes it cannot make) starts a forced unmount from its own thread, ignoring write errors.
  Unmounts of one mount are serialized; a second gets `EBUSY`.

## 9. Testing

- **Host:** unit and fuzz tests for the `hw` and protocol crates (bad descriptors, event garbage, hostile report
  descriptors, random streams to the emulator).
- **Boot tier:** QEMU on both arches with `qemu-xhci`, `usb-kbd`, `usb-tablet`, `usb-mouse`, `usb-hub`, `usb-storage`,
  two `usb-uas` (one SuperSpeed with two LUNs, one on a USB 2-only port), and virtio keyboard and tablet. Tests check the
  device tree against FreeBSD's capture, type into `ttyv0` over QMP and read the screen by `screendump`.
  `<arch>-console` boots with `boot_multicons=YES` and drives `/rescue/sh` by keyboard alone, matching every screen cell
  against the font. bhyve's `xhci,tablet` on amd64. The virtio devices are bound to the display (`video0`), so QMP input
  reaches the USB devices unless it names the display (`cargo xtask qmp --device video0`).
- **Storage:** ktest `ufs_on_usb_disks` (UFS2 with soft updates and fsx, then `fsck_ffs -f -n`, on BBB, UAS with streams
  and UAS on USB 2) and `usb_disk_unplugged_while_mounted`. Hot unplug by hand: `cargo xtask qmp --unplug bbb0|uas0`.
- **Differential:** `usbconfig`, `devinfo`, `ls /dev`, `kbdcontrol` and `vidcontrol` against FreeBSD on the same QEMU
  machine; `tests/user/usbtest.c` drives libusb on both.

## 10. Performance

The `vt` component, in bhyve against FreeBSD's `vt_efifb` with the same framebuffer (`fbuf`), resolution and 8×16 font
(`ubench vt`; workloads in `tests/perf/README.md`): `vt.cat` (80-column lines to a visible `ttyv1`), `vt.scroll` (short
lines), `vt.color` (an SGR change every four characters), `vt.hidden` (to a hidden window). USB mass-storage throughput
(`usb.umass`) is measured only on physical machines, since no emulator compares it fairly; it is not built.

## 11. Not built

- Controllers other than xHCI (EHCI, OHCI, UHCI, DWC3 device mode), USB4 tunneling, the device side.
- HID touchpads with gestures and game controllers; I2C-HID.
- USB serial, network and Wi-Fi drivers; `usbdump`/`usb_pf`; `uhid`.
- Isochronous transfers through `ugen`.
- USB storage quirk table (FreeBSD's `usb_quirk` for common sticks).
- `poll` and `SIGIO` on `/dev/sysmouse`; `vt` mouse cursor, cut and paste, splash screens.
- The kbd `PRIV_KEYBOARD` check on remapping reboot and debugger keys, and `kbdmux`'s evdev key events under
  `rcpt_mask` `KBDMUX` (`evdev_scancode2key`).
