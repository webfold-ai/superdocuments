# Optional Qota/Paddle OCR reference benchmark

This detached Rust workspace runs an independent ONNX Runtime oracle against supplied public checkpoints and a user-supplied TSV manifest of PGM line images and expected text. It is not a deployment dependency of Superdocuments. The included `mixed-lines.txt` is synthetic authored text; no third-party corpus, model binaries, dictionary files, generated images or measured result logs are committed.

Supply an installed supported ONNX Runtime shared library with `ORT_DYLIB_PATH`. The reference verifies model bytes and dictionary identity and bounds input dimensions. The canonical Qota source is [atonlee/Qota-OCR](https://huggingface.co/atonlee/Qota-OCR/tree/b3e644a61b307b55d82839016576cbee03670d58); verify the exact hashes in the code.

    cd benchmarks/qota
    cargo test --locked
    cargo run --locked --release --bin qota-native-oracle -- MODEL.onnx DICTIONARY_FILE manifest.tsv

For a native comparison, prepare input tensors using the Rust helper (from a directory with manifest.tsv):

    cargo run --locked --release --bin input-batch-portable

The manifest format is one file path, a tab, expected UTF-8 text, then newline. Images must be raw P5 8-bit grayscale lines. The helper emits a tensor manifest for the native graph runner. Use the same expected texts, normalization and test split in any comparison; do not infer corpus-wide or language-wide accuracy from the included short synthetic phrases.
