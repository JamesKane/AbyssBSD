# Q8B: NPU (QNN on the compute DSP)

Status: reference

The NPU is the HTP (Hexagon v68, HVX, HMX) in the compute DSP. Qualcomm's QNN runtime (QAIRT SDK) drives it through FastRPC
and exists only as Linux glibc binaries, so on FreeBSD it ran under the Linux layer on Rocky 9's userland. None of that code
is in this repository; the recipe below is from the sibling project.

## 1. Pieces

- CDSP start: RPMh votes while booting, PAS load. **Release the boot votes once its GLINK edge is up** (the DSP votes for
  itself; holding them only warms the SoC).
- `/dev/fastrpc-cdsp` (`root:wheel`, 0660) with Linux's FastRPC ioctls, plus a Linux-ABI shim for Linux programs.
- `linsysfs` `/sys/devices/soc0` from GLINK socinfo; Linux `libcdsprpc` built from `github.com/JamesKane/fastrpc` branch
  `freebsd` (no libbsd).

## 2. Two things QNN expects of Linux

- **The SoC.** QNN does not know SC8280XP (soc_id 449, a Windows part). Tell Linux programs it is a QCS6490 (498, same
  Hexagon v68); `htp_config.json` uses `soc_model` 35, `dsp_arch` v68. **Not** SA8295P (460): QNN takes its automotive path
  and the DSP rejects the graph.
- **Coherency.** QNN writes weights and inputs into buffers the DSP has mapped with no cache maintenance. The devicetree says
  non-coherent but the CDSP does snoop: map buffers write-back, shareable. Uncached mappings fail graphs (`Dma execution
  failed on the skel side`).

## 3. Setup and models

The sibling project's overlay ports: `misc/linux-fastrpc` (library, DSP files and CDSP firmware from Radxa's packages) and
`misc/qairt` (**local build only**: Qualcomm's licence forbids redistributing the SDK; download it yourself, QAIRT
2.51.0.260929). The Linux layer must run before Rocky packages install. `qnn TOOL ARGS` runs a tool with the right
libraries and search path. Linux programs see FreeBSD's `/tmp` and log to syslog.

Converters run on the board: `qairt-converter` (ONNX/TFLite/… to `.dlc`), `qairt-quantizer` (v68 HTP runs fixed point only),
`qnn-net-run` with `libQnnModelDlc.so`. Inputs are raw float32 in the model's layout (MobileNetV2 NCHW; NHWC scores nothing).
[npu/mobilenet/](npu/mobilenet/) has the scripts:

```sh
sh fetch.sh            # model, class index, images, preprocessed
qnn qairt-converter --input_network mobilenetv2-12.onnx \
    --source_model_input_shape input 1,3,224,224 \
    --onnx_skip_simplification --output_path mnv2.dlc
sh quant.sh            # mnv2_q.dlc: 8 bits, 14 MB to 3.6 MB
sh run.sh Htp mnv2_q.dlc nchw out_htp \
    --config_file /usr/local/qnn/etc/htp_netrun.json
sh run.sh Cpu mnv2.dlc nchw out_cpu
```

| | Top-1 | Top-5 | Per image |
|---|---|---|---|
| NPU, 8 bits | 79/100 | 95/100 | 0.94 ms (0.65 on the HTP) |
| QNN CPU backend, float | 84/100 | 98/100 | 18.8 ms |

Harmless: `unexpected GraphHtpSettings option 66`; the DSP refuses heap unmap at exit (`AEE_EBADSTATE`, `AEE_ERPC`); the
DSP's own log is silent.
