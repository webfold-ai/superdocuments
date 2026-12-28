# Native OCR graph runtime

The Rust graph executor admits the declared public checkpoints by exact SHA-256 and validates the tensor and dictionary contract. The default native engine uses the Apeiron kernels without Python or ONNX Runtime; the oracle under `benchmarks/qota` is a separate optional comparison.

`AdmittedModel` and `PreparedModel` expose a typed detector map and borrowed-row recognizer interface. The Superdocuments mount uses the original PDF source object, decoded raster, point geometry, bounded line boxes, and Wirefold provenance. Model bytes and dictionary files are supplied by the caller; do not commit model weights or corpora.

Build and run the opt-in crates from the repository root:

    cargo test --locked -p ocr-pretrained-admission --lib
    cargo test --locked -p sd-native-ocr-mount --test native_ocr_boundary
    cargo run --locked --release -p sd-native-ocr-mount -- \
      qualify-single-band INPUT.pdf DETECTOR.onnx RECOGNIZER.onnx DICTIONARY_FILE OUTPUT_DIRECTORY

The current mount accepts explicitly requested single-band or separated axis-aligned horizontal bands. The multiline adapter segments the admitted detector probability map with the same threshold and per-band score as the single-band mode, emits top-to-bottom source boxes, and refuses ambiguous horizontal gaps or overlapping crop padding. It is not a general rotated or multi-column page detector and cannot guarantee detection of every line. Unsupported media, transforms, paint, line boxes, model/dictionary identity or exhausted resource bounds refuse rather than silently substituting another model. Generic born-digital PDF extraction is unchanged. The receipt binds source/geometry/model/dictionary identities; caller scope is not a credential, and the deadline is cooperative.

Official source checkpoints are identified in the admission code. Public upstream model repositories are linked:
- [PaddleOCRv6 tiny detector ONNX](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_det_onnx/tree/2ba1506c0380b8f0b03dd142459aac66d4421f6c)
- [PaddleOCRv6 tiny recognizer ONNX](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx/tree/2612ab37152ae0a677521bae4e1e3d4fb4cf7c30)
- [PaddleOCRv6 small recognizer ONNX](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx/tree/b8f84f0b80c529de40b4fbb3544b84fa7233a513)
- [Qota-OCR](https://huggingface.co/atonlee/Qota-OCR/tree/b3e644a61b307b55d82839016576cbee03670d58)

The optional lower-precision experimental kernels remain off by default. Their admission and accuracy must be qualified on the intended hardware and held datasets.

## Separated horizontal band qualification

The adapter's native tests and optional authored fixture can be reproduced without downloading a corpus. The image creation command below uses a local font and ImageMagick only to create the synthetic test raster, not in the OCR pipeline. The fixture PDF writer itself is Rust (the crate example).

    cargo test --locked -p sd-native-ocr-mount --bin sd-native-ocr-mount
    convert -size 900x360 xc:white -font DejaVu-Sans -fill black -pointsize 34 \
      -gravity NorthWest -annotate +50+30 'The first line is clear' \
      -annotate +50+143 'A second line has words' \
      -annotate +50+256 'Third line ends here' \
      -colorspace gray -depth 8 gray:/tmp/native-ocr-multiband.gray
    cargo run --locked -p sd-native-ocr-mount --example multiband_fixture -- \
      /tmp/native-ocr-multiband.gray 900 360 /tmp/native-ocr-multiband.pdf
    cargo run --locked --release -p sd-native-ocr-mount -- \
      qualify-horizontal-bands /tmp/native-ocr-multiband.pdf DETECTOR.onnx RECOGNIZER.onnx DICTIONARY_FILE /tmp/native-ocr-multiband-output

Check the resulting graph text for these three lines in the declared order, pixel rectangles that are bounded and vertically separated, page-coordinate boxes linked to the same image object, and source hashes in the Wirefold receipt. This authored fixture is a qualification, not a population CER estimate. No synthetic text is substituted for model output.

## Timing and checkpoint provenance

The [model source manifest](models.tsv) records exact upstream revisions, relative source paths, sizes and SHA-256 digests for the caller-supplied checkpoint/dictionary files. These are the local byte identities used by the runtime admission logic; the manifest does not cause runtime downloads.

The mount reports `in_memory_graph_extract_ms` only for the extraction call after model preparation and PDF read (including PDF parsing, native OCR inference, and graph/provenance assembly). It excludes model load/admission/preparation, PDF file read, rendering Markdown for the console, and writing graph/receipt/Docling outputs. Those phases have separate timers. `main_elapsed_ms` is a monotonic interval inside the process, excluding startup and final teardown. Measure fresh process wall time with a prebuilt binary and a separate timer (for example `/usr/bin/time -f 'wall_s=%e peak_rss_kib=%M' target/release/sd-native-ocr-mount ...`). This includes initialization and teardown but is not a cold disk-cache guarantee. Do not compare it directly to resident extraction timing or include Cargo compilation time in the runtime measurement.


## Explicit official Paddle v6 tiers and locale models

The native graph boundary now recognizes explicit Tiny, Small and Medium detection/recognition model identities plus official PP-OCRv5 Korean, Cyrillic and Devanagari recognition exports. All six Paddle v6 model roles are listed in `models.tsv`; new official repositories and immutable revisions are also listed there. No runtime downloads, automatic locale guessing, model routing, fallback policy or default-model change is introduced. The independent Qota model remains available as its own pinned model/dictionary pair. These are upstream checkpoints executed by the Rust engine, not our own learned OCR model.

- `AdmittedModel::admit_detector` and `admit_recognizer` accept only their exact source identity; non-matching dictionaries, malformed tensors and unknown graph kinds are refused.
- Medium rec (76,554,979 bytes) and det (62,032,837 bytes) are explicit exact-size/digest exceptions. Existing 32,000,000-byte admission remains for the preexisting checkpoints.
- The Medium detector's final dense Conv.121 needs 92,897,280 im2col elements on a 960×672 page. Bounded source tiles cap that temporary at 4,194,304 floats, retain the existing activation budget and reuse the exact packed Apeiron filter contraction. Forced tiled-vs-full tests verify bit-equivalent reduction order. The graph is not cropped or approximated.
- Legacy IR3/opset7 locale exports encode immutable Constant tensors in nodes rather than initializers. We import exact F32/I32/I64 typed values and Arc-backed identity aliases; existing typed Slice accepts the legacy axes/starts/ends bridge. There is no language substitution.
- The PDF mount's existing explicit single/horizontal-band qualification still applies. New detector/map support is at the native ABI; general polygons, rotated and multi-column detection recall, layout/table/OCR pipeline and customer-service integration are separate gates.

Executed comparison (native Rust vs independent ONNX Runtime CPU 1.21, exact same preprocessed inputs, no corpus or model bytes committed). The native timings below are observed shared-host four-CPU inference durations; ORT uses one CPU. They are **not** a speed win, paired throughput result or isolated resource claim.

| Input / model | Native raw errors / chars | Native inference seconds | ORT inference seconds |
|---|---:|---:|---:|
| 38 modern printed lines, Medium | 6/954 (0.629%) | 15.259 | 7.649 |
| 6 Korean printed lines | 16/253 (6.324%) | 1.533 | 0.451 |
| 12 Cyrillic printed lines | 2/1064 (0.188%) | 3.556 | 0.629 |
| 15 historical Devanagari diplomatic lines | 159/490 (32.449%) | 2.396 | 0.746 |

These four recognition sets had exact native/ORT decoded-string parity (71/71 lines). Medium per-script counts: Japanese 2/153; Traditional Mandarin 2/450; Simplified Mandarin 2/351. Korean residuals include spacing and visually ambiguous bullets; Cyrillic residuals include visually identical Cyrillic/Latin substitutions. Historical Devanagari is a serious quality gap, not a successful generalization claim. A uniform source-geometry-only recrop (all 15 lines, no text or label changes) gave 91/490 (18.571%) with exact native/ORT decoded parity, native 1.246s. This improves the original historical fixture but is still far from the target; an independent additional book regressed on the same blanket recrop in the vendor lane (75→88/700 edits). No default recrop or broad improvement claim.

Three full source page detection maps (1,935,360 pixels each model): Medium max abs difference 3.8981e-5, max RMS 1.297e-6, one threshold disagreement at 0.2 and zero at 0.45/0.5; Small max abs 2.9027e-5, max RMS 1.049e-6 and zero disagreements at all three thresholds. Native inference totals Medium 10.060s, Small 2.664s; ORT Medium 3.130s, Small .856s. These are map-level comparisons, **not box mAP, Hmean or complete OCR accuracy**. Native threshold differences are reported, not silently corrected.

Native test gate: 36/36 library, 33/33 CLI included signed constants/identity, legacy Slice, omitted pool default, bounded spatial tile parity and exact identity mismatch rejection. The new source does not modify current default scheduling, add an external inference dependency, or ship weights.

### Experimental exact learned affine / HardSwish lowering

Set `OCR_FUSED_AFFINE_HSWISH=1` to opt in. The current default is unchanged.
This lowers a specific repeated admitted source-graph pattern (channel bias,
learned scalar affine, HardSigmoid/product, learned scalar affine and identity
edges). It matches exact node edges, operator/input order, attrs, shapes and
internal consumer counts. Shared/escaping intermediate nodes, unknown
shapes, one-element rank-changing broadcast, unsupported constants, or inputs
outside a model-independent finite numeric bound fall back to the original
graph. There is no coefficient folding, float reassociation, quantization or
model-weight change. Each scalar operation uses its original f32 order.
The existing Apeiron convolution/linear kernels and Wirefold model admission
remain unchanged.

Executed native Rust tests: 39/39 pass, including exact unfused float bits,
intermediate overflow fallback, unsupported shape, scalar-rank change, and
graph fanout/operand-order mutations. One existing actual Cyrillic recognizer
(checkpoint SHA `5371ee1ddaa7983cc62d0818d99e982b6804638c85e4f960d59a574094e172e5`)
on 20 distinct line crops from one public source rendered at two DPIs, same preprocessing,
same one-core runner: 40/40 **full output logits** bit-identical and 40/40 exact
decoded outputs with opt-in on vs off; no data/weights committed. The inputs
are two views of the same source lines, not 40 independent originals. Native
graph profile sees 28 fused blocks in each crop. Model preparations, native
crop inference, and process wall time are distinct boundaries. Two alternating
clean one-core runs per condition on the shared host:

| View (20 source lines) | Baseline mean native crop duration | Fused mean native crop duration | Ratio | Baseline mean process wall | Fused mean process wall |
|---|---:|---:|---:|---:|---:|
| 100 DPI | 5.2454 s | 3.6864 s | 1.42× | 5.3459 s | 3.8962 s |
| 200 DPI | 5.8997 s | 3.7631 s | 1.57× | 5.9751 s | 3.8366 s |

Crop duration includes resize/normalization, native graph and CTC; excludes
source PDF rasterization, detection/box assembly, model preparation and
process startup. RSS 67,424–69,032 KiB with fusion, 68,036–68,952 KiB without,
not a material memory reduction. The fused mean per-line duration is about
184–188 ms on these long printed lines; this does **not** establish 5 ms OCR,
full page latency, generalized accuracy or improvement on other tiers. Do not
enable automatically before other declared model tiers, scripts, input geometry
and independent corpora are qualified. No external inference dependency.

## Direct baseline JPEG input (opt-in)

The mount's `images` feature enables the existing root Transcode codec for a
single direct DCTDecode image. Before decode, the source PDF dictionary and
JPEG frame dimensions/component count must agree under the existing page pixel
budget (hard ceiling 16MP); only the admitted baseline sequential single-scan
8-bit DeviceGray or JFIF YCbCr/DeviceRGB subset is accepted. Masks, nondefault
Decode/DecodeParms, forms, repeated paint, unsupported transforms and other
page-paint restrictions still refuse. The existing codec temporarily assembles
RGBA; the adapter compacts that buffer in place to the source channel count.
This is not zero-copy JPEG decoding or a general PDF compositor.

    cargo test --locked -p superdocuments --features images --test native_ocr_jpeg
    cargo test --locked -p sd-native-ocr-mount --features images --test native_ocr_boundary
    cargo run --locked --release -p sd-native-ocr-mount --features images -- \
      qualify-single-band DIRECT_JPEG_INPUT.pdf DETECTOR.onnx RECOGNIZER.onnx DICTIONARY_FILE OUTPUT_DIRECTORY

Default builds remain unchanged. JPEG admission does not imply detector,
recognizer, complex layout, or table topology success; each stage retains
explicit refusal behavior and the original source identity. The synthetic
JPEG tests check exact decoded pixels, source/raster provenance, bounds and
conservative refusals; they are not real-document recognition metrics.

## Raster table geometry evidence (experimental, not mounted)

The opt-in `pdf::raster_table_topology::inspect` accepts an explicitly scoped
native Raster/PixelBox and the existing cooperative Budget. It discovers only
observed thin orthogonal source-pixel runs, records continuous ink, clear tested
interior corridors and ambiguous edges separately, and uses the same native
drawn-separator rectangular partition after all outer and interior evidence is
qualified. No cells are proposed for open/dangling, partial or nonrectangular
components. A clear corridor in raster ink is not proof of an intentional
merged cell: the result remains a geometric candidate. No layout detector,
text recognition, semantic header roles, default graph route or PDF point
transform is implied.

The evidence's source-raster SHA256 binds its pixels. The Wirefold **binary**
receipt preserves unknown cell contents and source-PDF binding as Unknown;
surfaces that cannot represent Unknown must not be treated as authoritative.
Existing AST Cell/Table assembly requires separate source-qualified contents
for every candidate span, in order; no synthetic empty/recognized text is
generated. A future mount must bind actual PDF image identity, transforms and
recognition outcomes before exposing a document table.

`cargo test --locked -p superdocuments --test raster_table_topology` exercises
independently authored closed, merged, partial, open, nonrectangular, source
coordinate and refusal/receipt controls. The standalone qualification harness
used the actual source modules and exact pinned native dependencies, plus
independent Framefold raster and Ruler outline fixtures; it was not a full
Superdocuments Cargo build or a real-document accuracy comparison.
