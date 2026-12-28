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
