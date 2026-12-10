# Third-party notices

superdocuments is Apache-2.0 (see `LICENSE`). This file records the provenance
of third-party material committed into the repository beyond the Rust
dependencies listed in `Cargo.toml` (whose licences `cargo deny` checks).

## docling-core

- Project: [docling-core](https://github.com/docling-project/docling-core)
- Version: 2.110.0
- Licence: MIT

The DoclingDocument JSON Schema and the label vocabularies committed under
`benches/docling-contract/` were emitted by docling-core 2.110.0 and describe
its public document contract. They are included as a factual interface so that
superdocuments can export that contract natively and be checked against it.
superdocuments does not link or depend on docling-core at build or run time.

```
MIT License

Copyright (c) 2024 International Business Machines

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
