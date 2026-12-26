// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Pure-Rust PDF core: Flate/ASCII codecs, object AST, tolerant parser/serializer,
//! content-stream inspector/editor, and PDF 1.7 document & overlay builder.

pub mod builder;
pub mod content;
pub mod flate;
pub mod parser;
pub mod redact;
pub mod types;
pub mod verify;

pub use builder::{
    build_bates_pdf, build_demo_pdf, build_header_footer_pdf, build_overlay_pdf,
    build_redaction_cover_pdf, build_solid_bg_pdf, build_template_pdf, build_text_overlay_pdf,
    build_watermark_pdf, page_size_preset, parse_page_spec, OverlayItem,
};
pub use content::{parse_content_ops, recolor_stream, replace_text_in_stream, ContentOp};
pub use flate::{ascii85_decode, ascii_hex_decode, zlib_compress, zlib_decompress};
pub use parser::PdfDocument;
pub use redact::{
    redact_region, redact_region_verified, RedactOptions, RedactRect, StructuralRedactResult,
    StructuralRedactStats,
};
pub use types::{escape_pdf_string, PdfObj};
pub use verify::{verify_redaction, VerificationReport};
