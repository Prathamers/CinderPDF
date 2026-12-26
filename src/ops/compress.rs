// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Open-core compression backend (basic lossless `qpdf` recompression).
//! Multi-core parallel `rust-turbo` stream compression & SHA-256 deduplication live in CinderPDF Pro.

use std::time::Instant;

use crate::ops::backends::qpdf_recompress;
use crate::ops::metadata::clean_metadata;
use crate::util::{AppError, AppResult, Json};

#[derive(Debug, Clone)]
pub struct CompressReport {
    pub bytes: Vec<u8>,
    pub preset: String,
    pub engine: String,
    pub before_bytes: usize,
    pub after_bytes: usize,
    pub saved_pct: f64,
    pub elapsed_ms: f64,
    pub throughput_mbs: f64,
    pub threads_used: usize,
    pub deduped_streams: usize,
    pub recompressed_streams: usize,
    pub stripped_objects: usize,
}

impl CompressReport {
    pub fn to_extra_fields(&self) -> Vec<(&'static str, Json)> {
        vec![
            ("preset", Json::s(self.preset.clone())),
            ("engine", Json::s(self.engine.clone())),
            ("beforeBytes", Json::usize(self.before_bytes)),
            ("afterBytes", Json::usize(self.after_bytes)),
            ("savedPct", Json::n((self.saved_pct * 10.0).round() / 10.0)),
            ("elapsedMs", Json::n((self.elapsed_ms * 10.0).round() / 10.0)),
            ("throughputMBs", Json::n((self.throughput_mbs * 10.0).round() / 10.0)),
            ("threadsUsed", Json::usize(self.threads_used)),
            ("dedupedStreams", Json::usize(self.deduped_streams)),
            ("recompressedStreams", Json::usize(self.recompressed_streams)),
            ("strippedObjects", Json::usize(self.stripped_objects)),
        ]
    }
}

pub fn compress_with_report(
    pdf: &[u8],
    preset: &str,
    _dedupe: bool,
    strip_meta: bool,
) -> AppResult<CompressReport> {
    let t0 = Instant::now();
    let before = pdf.len();
    let norm = preset.trim().to_ascii_lowercase();
    let working = if strip_meta {
        clean_metadata(pdf, true, true, true)
            .map(|r| r.bytes)
            .unwrap_or_else(|_| pdf.to_vec())
    } else {
        pdf.to_vec()
    };

    let bytes = match norm.as_str() {
        "" | "lossless" | "turbo" => qpdf_recompress(&working).unwrap_or(working),
        _ => {
            return Err(AppError::invalid(
                "Advanced/multi-core compression presets are available in CinderPDF Pro. Use `--preset lossless` in Open Core.",
            ))
        }
    };

    let after = bytes.len();
    let elapsed = t0.elapsed();
    let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
    let throughput_mbs = if elapsed.as_secs_f64() > 0.0 {
        (before as f64 / (1024.0 * 1024.0)) / elapsed.as_secs_f64()
    } else {
        0.0
    };
    let saved_pct = if before > 0 {
        ((before as f64 - after as f64) / before as f64) * 100.0
    } else {
        0.0
    };

    Ok(CompressReport {
        bytes,
        preset: if norm.is_empty() { "lossless".to_string() } else { norm },
        engine: "open-core qpdf-lossless".to_string(),
        before_bytes: before,
        after_bytes: after,
        saved_pct,
        elapsed_ms,
        throughput_mbs,
        threads_used: 1,
        deduped_streams: 0,
        recompressed_streams: 0,
        stripped_objects: 0,
    })
}
