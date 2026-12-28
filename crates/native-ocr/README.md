# Native OCR graph runtime

The Rust graph executor admits the declared public checkpoints by exact SHA-256 and validates the tensor and dictionary contract. The default native engine uses the Apeiron kernels without Python or ONNX Runtime; the oracle under `benchmarks/qota` is a separate optional comparison.

`AdmittedModel` and `PreparedModel` expose a typed detector map and borrowed-row recognizer interface. The Superdocuments mount uses the original PDF source object, decoded raster, point geometry, bounded line boxes, and Wirefold provenance. Model bytes and dictionary files are supplied by the caller; do not commit model weights or corpora.

Build and run the opt-in crates from the repository root:

    cargo test --locked -p ocr-pretrained-admission --lib
    cargo test --locked -p sd-native-ocr-mount --test native_ocr_boundary
    cargo run --locked --release -p sd-native-ocr-mount -- \
      qualify-single-band INPUT.pdf DETECTOR.onnx RECOGNIZER.onnx DICTIONARY_FILE OUTPUT_DIRECTORY

The current mount is a bounded single-band qualification path rather than a general rotated or multi-column page detector. Unsupported media, transforms, paint, line boxes, model/dictionary identity or exhausted resource bounds refuse rather than silently substituting another model. Generic born-digital PDF extraction is unchanged. The receipt binds source/geometry/model/dictionary identities; caller scope is not a credential, and the deadline is cooperative.

Official source checkpoints are identified in the admission code. Public upstream model repositories are linked:
- [PaddleOCRv6 tiny detector ONNX](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_det_onnx/tree/2ba1506c0380b8f0b03dd142459aac66d4421f6c)
- [PaddleOCRv6 tiny recognizer ONNX](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx)
- [PaddleOCRv6 small recognizer ONNX](https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx)
- [Qota-OCR](https://huggingface.co/atonlee/Qota-OCR/tree/b3e644a61b307b55d82839016576cbee03670d58)

The optional lower-precision experimental kernels remain off by default. Their admission and accuracy must be qualified on the intended hardware and held datasets.
