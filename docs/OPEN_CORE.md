# CinderPDF Open-Core Licensing Map

Repository (Public, `AGPL-3.0-only`): <https://github.com/Prathamers/CinderPDF>  
Commercial Edition (Private, Proprietary): `CinderPDF Pro` (kept out of the public repo)

## 1. Free / Open Core (`AGPL-3.0-only` — Published to `Prathamers/CinderPDF`)

| Path | Feature |
|---|---|
| `src/lib.rs`, `src/main.rs`, `src/util.rs`, `src/history.rs` | Core runtime, JSON/SHA-256 utils, undo/redo history |
| `src/wasm.rs` | **Zero-upload local processing** WASM / Web Worker linear-memory ABI |
| `src/pdf/{mod,flate,types,parser,content,builder}.rs` | Pure-Rust PDF 1.7 parser, Flate/LZ77 codec, content-stream engine, builder |
| `src/pdf/redact.rs` | **Basic Structural Redaction (single file/region)** — strips text/paths/images, annots, fields, metadata + GC |
| `src/pdf/verify.rs` | **Redaction Verification** — checks extracted text, rect glyphs, metadata, decoded streams & raw bytes |
| `src/ops/metadata.rs` | **Metadata Cleanup** — clears `/Info`, XMP `/Metadata`, and stale incremental history |
| `src/ops/{mod,backends,pages,annotations,inspect}.rs` | Everyday PDF tools (pages, rotate, merge, split, crop, annotations, watermarks, Bates, TOC, forms, lossless optimize) |
| `src/server/{mod,routes}.rs`, `src/cli.rs` | Local `127.0.0.1` studio server & CLI |
| `ui/{index.html,styles.css,core.js,canvas.js,panels.js,palette.js,xray.js}` | Minimalist studio UI (Obsidian/Paper themes, Simple/Advanced presets) |

## 2. Paid / Proprietary (`LicenseRef-CinderPDF-Proprietary` — NOT in Public Repo)

In the public `Prathamers/CinderPDF` repo, these 5 Rust modules + `ui/diff.js` are replaced with clean open-core stubs so the repo compiles standalone with zero proprietary code:

| Path | Paid Feature |
|---|---|
| `src/ops/ocr.rs` | **OCR Studio** (built-in Rust + multi-core Tesseract, invisible `3 Tr` layer) |
| `src/ops/security.rs` | **PII Hunter, Forensic Audit (0–100), Burn-In Redaction & AES-256 Encryption** |
| `src/ops/compress.rs` | **Turbo Multi-Core Compression + SHA-256 Stream Dedup** *(basic lossless `qpdf` stays free)* |
| `src/ops/diff.rs`, `ui/diff.js` | **Semantic & Visual Diff Studio** (LCS word diff, PNG heatmap, wipe slider) |
| `src/ops/pipeline.rs` | **Batch Macro Flow Pipelines** (`Courtroom Prep`, `Paranoid Share`, CI recipes) |
