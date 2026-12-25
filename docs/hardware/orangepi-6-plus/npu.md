# Orange Pi 6 Plus NPU: Arm China Zhouyi X2

Status: reference

Hardware, interface and porting facts for the Sky1's NPU, from a LinuxKPI port on FreeBSD (`aipu-kmod`, `aipu-umd`; not
in this repository). No AbyssBSD driver is written.

## 1. Hardware

- `\_SB.NPU0` (`CIXH4000`): registers `0x14260000` (64 KB), one interrupt GSIV `0x167`, `_CCA` 0 (not coherent).
- Zhouyi "v3" (marketed X2; CIX builds with `BUILD_ZHOUYI_V3`): one cluster of three cores, four TECs each, 4 MB GM.
  Some community pages say Z3; Arm China's table says otherwise.
- `_DSD`: `cluster-partition` (patched by `_INI`), `gm-policy` 1, `core_mask` 3 (CIX reads it as all three cores; 1 means
  one, 0 and 2 none), SCMI performance domain 8 (`power-domains`, name "perf").
- Power: ACPI power resources `PPRS` (NPU) and `PRS0`–`PRS2` (cores `CRE0`–`CRE2`, `CIXH4010`, no registers or
  interrupts). `_ON` sets `0x1425020c` and `0x14250200/204/208` and resets through `DMRP` (masks 1, 2, 4, 8 at
  `0x14250000`).
- IORT: stream SID `0x1E` on SMMU1, the same SMMU that translates the display.
- DVFS: `npu_dfs` 400, 600, 800, 1200 MHz (firmware starts at 1200). MobileNetV2: 1.46, 1.05, 0.84, 0.72 ms.
- **No firmware:** the NPU's code arrives in the compiled graph; the driver loads nothing.

## 2. Software stack

| Layer | What | Licence | Source |
|---|---|---|---|
| Kernel driver | `aipu.ko`, `/dev/aipu`: ioctl, mmap, poll; dma-buf | GPL-2.0, syscall-note UAPI | Arm-China/Compass_NPU_Driver (`Linux/driver/kmd`, has `sky1/`); cixtech/cix_opensource__npu_driver (6.2.0) |
| User driver | `libaipudrv` (context, graph, job, tensors), Python | Apache-2.0, C++14, POSIX | Compass_NPU_Driver `Linux/driver/umd` |
| CIX user driver | `libnoe`, Python wheel | binary, glibc 2.34; header Apache-2.0 | `cix-noe-umd` (3.x dlopens `libaipudrv`) |
| ONNX Runtime | Zhouyi provider, compiles ONNX on the board | EP MIT; CIX's build and toolchain binary | Arm-China/Compass_Onnxruntime; `cix-npu-onnxruntime` |
| Compiler | CixBuilder (INT8 quantize) | binary, x86-64 Linux, Python 3.10 | CIX NOE SDK |
| Alternative | tinygrad's Zhouyi backend on `/dev/aipu` | MIT | tinygrad |

Compiled graphs without an x86 host: CIX's model hub on ModelScope (`cix/ai_model_hub_26_Q2`, no login). A `.cix` file is
a FlatBuffers wrapper around the Zhouyi ELF `libaipudrv` loads (its length is the uint32 before `\x7fELF`). CixBuilder's
licence is unconfirmed.

**Interface:** 32 ioctls, magic `'A'` (Arm China 4.3.0), plus two CIX cache ioctls (`BUF_CACHE_FLUSH`/`INVALID`, numbers
24 and 25, told apart by size and direction). Struct layouts differ between CIX's user-driver 2.x and 3.x, so support one
generation: **3.x** (driver 6.2.0, Arm China 4.x; `libaipudrv` 4.1.0 matches; 4.2.0 and later changed structures).

## 3. Porting facts

- Buffers through the DMA API with a **32-bit mask** (the NPU drives 32 address bits; Linux needed `force_dma32`), and
  mapped write-combined everywhere. The driver does its own cache maintenance.
- DMA must be mapped Normal memory, not Device (see [README](README.md#3-devices)): translated 7.2 ms vs 0.68 ms.
- Linux's `QUERY_CAP` copies uninitialized kernel stack to user space; a job-scheduling race hangs the second inference
  (n4hy/NPU_OrangePi6Plus).
- Under Linux-compatibility, the structs are the same on arm64 and ioctls pass through. CIX's binary stack ran under
  Rocky 9's userland with native results: `libnoe` 3.1.2 and ONNX Runtime 1.22 (Python 3.11, conda-forge libstdc++ 14;
  MobileNetV2 int8 ~13.8 ms).
- `/dev/aipu` wants a `devfs` rule (`root:npu 0660`), also in the Linux `/dev` (LinuxKPI ignores `misc.mode`).

Bugs in the vendor stack: `noe_create_job()` dereferences a configuration its header lets default to `nullptr`; the Python
wheel returns outputs that repeat their first element when inputs are ndarrays; the provider's compiler fails to compile
float depthwise and larger float convolutions, gives wrong output for a lone quantized BatchNormalization, and reads a
Reshape 0 as a size.
