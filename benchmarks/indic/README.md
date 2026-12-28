# Indic pretrained OCR reference benchmark

This executable, opt-in Cargo benchmark is **not Superdocuments' production OCR engine**. It preserves independent, source-verified vendor reference inputs for engineering native Apeiron/Wirefold/Ruler/Framefold OCR. No model downloads or network inference are performed by Cargo tests. No model weights, fonts, rasters, private user inputs or ONNX Runtime binary are in this repository.

## Build and run

Prerequisites: Rust 1.97, system ORT 1.21 runtime for reference graph execution, and the repository-native Ruler/Framefold renderer exposing `shaped-raster`. The build holds a standalone Cargo workspace; it does not pull the production Superdocuments runtime into the independent oracle. Cargo dependencies are locked (Apeiron tag resolves to e98d525f3cbe10f8a2a93bf21af235bfc750235e; Wirefold JSON/syntax commit 2e45322947c5883f6202728778f16807feb873af; ort+ort-sys rc9; unicode-normalization 0.1.25). 

```sh
cd benchmarks/indic
cargo test --release --locked
cargo build --release --locked
# Explicit acquisition only after reviewing upstream rights; defaults to no file transfer.
sh scripts/fetch-models.sh /path/to/scratch
sh scripts/prepare-fixtures.sh /path/to/native-ocr-foundation /path/to/scratch
export ORT_DYLIB_PATH=/usr/lib/x86_64-linux-gnu/libonnxruntime.so.1.21
sh scripts/run.sh target/release /path/to/scratch /path/to/local-receipts
```

Model acquisition verifies SHA256 and bounds downloads; the driver independently validates exact model digests via Apeiron before loading **those same bytes** into the reference session. No TOCTOU between hash check and model load. Use the optional renderer and asset acquisition scripts only in scratch; `FONT_DIR` defaults to installed Noto fonts, record local SHA256 manifests for font and fixture identity. Model assets must not be copied into this repo. For a clean benchmark environment, use ORT 1.21, CPU, two intra-op threads. The raw driver shape- and vocabulary-validates CTC/PARSeq; the missing Odia ConvInteger op is supplied by a native Rust scalar reference kernel for the unchanged original graph. No model conversion or training is performed.

## Fixture design

The fixture generator contains original synthetic short phrases, not customer documents or extracted corpus text. The two Bengali models use identical twelve-line fixtures; Gujarati and Gurmukhi each use twelve lines; Odia uses six lines and thirty-four isolated word crops. Noto regular/bold Sans/Serif fonts are supplied locally, with Odia restricted to Sans. The script records font and raster SHA-256 identities in scratch. Do not commit outputs or assets. This small synthetic admission does not establish CER on unseen font families, real scans, handwriting, or production workloads.

The driver reads existing embedded model vocabulary and metadata from SHA-admitted assets, not separately distributed vocabulary files. It reports raw and NFC character error counts, out-of-vocabulary counts, prep and inference time. The independent Odia full-line segmentation uses only raster geometry, and the separate word fixtures are not conflated with full-line OCR. The Gujarati Paddle test is a parameter-format and first-stem oracle, **not full graph inference**.

## Upstream source and license register

- [Shobdo HF immutable release](https://huggingface.co/muhib-karim/shobdo/tree/084de356f201a646821fb96f74880d0cf1964e3e), Apache2.0 publisher card + LICENSE; [exact source](https://github.com/muhib-karim/shobdo/tree/291a56ec19d8e423c377ee09e4780e5fc6511c43) (shobdo/read.py, shobdo_read/postprocess.py + vocab.py). Model/meta SHA in `scripts/fetch-models.sh`. Publisher asserts clean-room provenance; not an independent legal audit. 188 symbols, H48, capped W640, pixel-center float bilinear, [-1,1], blank0, exact output normalization, no Sense optional correction.
- [Glyphly 0.2.0a13](https://pypi.org/project/glyphly/0.2.0a13/), [PyPI-attested source commit](https://github.com/JordanManoj/glyphly/tree/2aee9aac9948c139b79c64705fc387dfb7d1e89a), [models-v2 release](https://github.com/JordanManoj/glyphly/releases/tag/models-v2), pinned public registry and release assets' SHA256 agree. Own line assets distributed by Apache2.0 first-party project; separate per-weight license text was not found, so **confirm weight redistribution terms before commercial shipping**. No redistribution here. Source recognize.py supplies H48, ceil aspect, max3200, Pillow triangle BGR [-1,1], exact embedded label order + blank/space, Gujarati JOIN. Independent native RGB grayscale replication and separable antialias triangle approximate Pillow u8 rounding, not established bit parity. Punjabi and Gujarati have 200 output classes; Bengali 216.
- Glyphly Odia converted PARSeq weights: its NOTICE explicitly attributes original [STocr V2.0.0](https://github.com/anikde/STocr/releases/tag/V2.0.0) weights Apache2.0, IndicPhotoOCR source MIT and PARSeq Apache2.0; original 381MB checkpoint NOT fetched. 34.43MB published ONNX SHA matches release. words.py source requires fixed 32x128 bicubic RGB [-1,1], greedy EOS, 102 metadata symbols incl BOS/PAD but output100. Rust Catmull-Rom approximation to Pillow rounding. The original ORT errors on unsupported U8×I8 ConvInteger(10); native Rust op on existing graph registers exact NCHW geometry/source zero-point rule; no independent vendor runtime parity of the formerly missing op, two independent integer-convolution tests. No model conversion or patching model bytes.
- [Original Gujarati Paddle checkpoint](https://huggingface.co/ftaxats/gujarati-ocr-svtr/tree/6202d148fa36e87739d7d85c4b6804f65c5a4a0c), publisher Apache2.0. Exact weights, graph, preprocessing YAML and dictionary SHA in fetch script. 1030 Gujarati grapheme tokens + blank and space = 1032 CTC classes; fixed [N,3,48,384], output [N,48,1032]. [Paddle2ONNX PIR parser at 18772927](https://github.com/PaddlePaddle/Paddle2ONNX/blob/187729275c36be251a9c676d4ff5550174c10189/paddle2onnx/parser/pir_parser.cc) establishes sorted persistable names and LoD0 tensor descriptor+raw format. No conversion performed here: native bounded parameter reader + first-stem scalar/GEMM only.

## Quality gates and scope

Unit tests cover PGM length, normalized shape, CTC repeats/blank/nonfinite, correct Bengali/ Gujarati Unicode behavior, PARSeq repeated real characters/EOS, independent word segmentation, integer convolution and invalid tensor descriptors/records. No external assets in tests. Runtime benchmark separately records actual shape, CER, inference/prep time, VmHWM, exact model digest, label digest. Do not claim production correctness from these small synthetic admissions. Native ORT-free lowering, pixel-exact preprocess equivalence, broader real scans, held-out font-family, handwriting (separate), typography and grapheme geometry, confidence/abstention coverage, and customer workload throughput must be independently qualified before selecting a default model.


