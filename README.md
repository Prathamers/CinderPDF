# CinderPDF (Open Core)

Fast, local-first PDF editor built in pure Rust (`AGPL-3.0-only`).

No cloud uploads, no external Rust crate dependencies, predictable latency, and verifiable structural redaction.

## Open-Core Features Included (`AGPL-3.0-only`)

- **Zero-upload local processing**: Pure-Rust PDF core + WASM/Web Worker linear-memory ABI (`src/wasm.rs`).
- **Basic structural redaction (single file/region)** (`src/pdf/redact.rs`): Parses page content streams and permanently deletes intersecting text ops (`Tj`/`TJ`/`'`/`"`), painted paths, `Do` image/Form XObjects, overlapping annotations, linked AcroForm widgets, and matching metadata before drawing an opaque box — followed by reachability GC and fresh single-revision serialization.
- **Redaction verification** (`src/pdf/verify.rs`): Re-parses redacted PDF bytes from scratch and verifies zero target strings remain in extracted page text, intersecting rect glyphs, `/Info` + XMP metadata, decoded streams, or raw PDF bytes.
- **Metadata cleanup** (`src/ops/metadata.rs`): Clears `/Info` author/title/keywords/dates, XMP `/Metadata` packets, and stale incremental save history (`%%EOF` revisions).
- **Everyday PDF studio & CLI**:
  - Reorder, rotate, delete, duplicate, reverse, extract, merge, duplex interleave, crop, resize, N-up, and saddle-stitch booklet imposition
  - Annotations, sticky notes, highlights, freehand ink signatures, watermarks, Bates numbering, headers/footers, find & replace, color export modes
  - Metadata/TOC editing, fonts/links/images/attachments/forms inspection, prepress checks, Developer X-Ray object inspector, and basic lossless `qpdf` optimization
  - Minimalist Obsidian/Paper studio UI with **Simple / Advanced** presets, Settings tab, and `⌘K` Command Palette (`up to 500 MB` PDF load limit)

> Advanced commercial modules (OCR Studio, automated PII Hunter, Forensic Audit, AES-256 encryption, multi-core `rust-turbo` compression & SHA-256 dedup, Semantic & Visual Diff Studio, and Batch Macro Flow Pipelines) are part of **CinderPDF Pro** (proprietary) and are replaced by clean open-core stubs here. See [`docs/OPEN_CORE.md`](docs/OPEN_CORE.md).

## Build & Run

```bash
cargo build --release
cargo test

# Launch local studio (chromeless desktop window when Brave/Chromium is available)
./target/release/rusty-pdf --app

# Single-file verifiable structural redaction
./target/release/rusty-pdf redact \
  --input sample.pdf \
  --output redacted.pdf \
  --page 3 \
  --rect 36,130,540,340 \
  --top-left \
  --verify

# Basic metadata cleanup
./target/release/rusty-pdf scrub sample.pdf -o clean.pdf
```

## License

Licensed under the **GNU Affero General Public License v3.0 (`AGPL-3.0-only`)**. See [`LICENSE`](LICENSE).
