// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Automated post-redaction verification (`verify.rs`).
//!
//! Re-parses redacted PDF bytes from scratch and confirms target strings are completely
//! unrecoverable across extracted page text, intersecting rect glyphs, `/Info` + XMP metadata,
//! every decompressed stream in the document, and raw PDF bytes.

use crate::json_obj;
use crate::pdf::parser::PdfDocument;
use crate::pdf::redact::{extract_text_and_rect_hits, page_content_ids, RedactRect};
use crate::pdf::types::PdfObj;
use crate::util::{AppError, AppResult, Json};

/// Automated post-redaction verification report.
#[derive(Debug, Clone)]
pub struct VerificationReport {
    pub passed: bool,
    pub page: usize,
    pub rect: RedactRect,
    pub target_strings_checked: usize,
    pub leaked_in_extracted_text: Vec<String>,
    pub leaked_in_raw_bytes: Vec<String>,
    pub leaked_in_decoded_streams: Vec<String>,
    pub leaked_in_metadata: Vec<String>,
    pub residual_page_text_in_rect: Vec<String>,
    pub summary: String,
}

impl VerificationReport {
    pub fn to_json(&self) -> Json {
        json_obj! {
            "passed" => Json::b(self.passed),
            "page" => Json::usize(self.page),
            "rect" => self.rect.to_json(),
            "targetStringsChecked" => Json::usize(self.target_strings_checked),
            "leakedInExtractedText" => Json::arr(self.leaked_in_extracted_text.iter().map(|s| Json::s(s.clone())).collect()),
            "leakedInRawBytes" => Json::arr(self.leaked_in_raw_bytes.iter().map(|s| Json::s(s.clone())).collect()),
            "leakedInDecodedStreams" => Json::arr(self.leaked_in_decoded_streams.iter().map(|s| Json::s(s.clone())).collect()),
            "leakedInMetadata" => Json::arr(self.leaked_in_metadata.iter().map(|s| Json::s(s.clone())).collect()),
            "residualPageTextInRect" => Json::arr(self.residual_page_text_in_rect.iter().map(|s| Json::s(s.clone())).collect()),
            "summary" => Json::s(self.summary.clone()),
        }
    }
}

/// Verify that target strings are completely unrecoverable from extracted page text,
/// intersecting rect text, metadata, remaining annotations, decompressed streams, and raw bytes.
pub fn verify_redaction(
    redacted_pdf_bytes: &[u8],
    page: usize,
    rect: RedactRect,
    target_strings: &[String],
) -> AppResult<VerificationReport> {
    let doc = PdfDocument::parse(redacted_pdf_bytes)?;
    let page_ids = doc.ordered_page_ids();
    let Some(&page_id) = page_ids.get(page.saturating_sub(1)) else {
        return Err(AppError::not_found(format!(
            "page {page} not found during verification"
        )));
    };

    let content_ids = page_content_ids(&doc, page_id);
    let mut page_text_chunks: Vec<String> = Vec::new();
    let mut residual_in_rect: Vec<String> = Vec::new();

    for &cid in &content_ids {
        if let Some((_, obj)) = doc.objects.get(&cid) {
            if let Some(decoded) = doc.decode_stream(obj) {
                let (all_text, in_rect) = extract_text_and_rect_hits(&decoded, rect);
                page_text_chunks.extend(all_text);
                residual_in_rect.extend(in_rect);
            }
        }
    }

    let extracted_joined = page_text_chunks.join(" ");
    let extracted_lower = extracted_joined.to_ascii_lowercase();

    // Collect metadata strings (/Info + catalog /Metadata XMP).
    let mut meta_blobs: Vec<String> = Vec::new();
    if let Some(info_id) = doc
        .trailer
        .get("Info")
        .and_then(|v| v.as_ref())
        .map(|(id, _)| id)
    {
        if let Some((_, PdfObj::Dict(d))) = doc.objects.get(&info_id) {
            for v in d.values() {
                if let Some(s) = v.as_str_lossy() {
                    meta_blobs.push(s);
                }
            }
        }
    }
    if let Some(root_id) = doc
        .trailer
        .get("Root")
        .and_then(|v| v.as_ref())
        .map(|(id, _)| id)
    {
        if let Some((_, root)) = doc.objects.get(&root_id) {
            if let Some(meta_id) = root
                .dict_get("Metadata")
                .and_then(|v| v.as_ref())
                .map(|(id, _)| id)
            {
                if let Some((_, mobj)) = doc.objects.get(&meta_id) {
                    if let Some(dec) = doc.decode_stream(mobj) {
                        meta_blobs.push(String::from_utf8_lossy(&dec).into_owned());
                    }
                }
            }
        }
    }
    let meta_lower = meta_blobs.join(" ").to_ascii_lowercase();

    // Scan every decoded stream across the entire document (catches lingering Flate-compressed copies).
    let mut all_decoded_streams: Vec<String> = Vec::new();
    for (_, (_, obj)) in &doc.objects {
        if matches!(obj, PdfObj::Stream { .. }) {
            if let Some(dec) = doc.decode_stream(obj) {
                all_decoded_streams.push(
                    String::from_utf8_lossy(&dec)
                        .into_owned()
                        .to_ascii_lowercase(),
                );
            }
        }
    }

    let raw_lossy_lower = String::from_utf8_lossy(redacted_pdf_bytes).to_ascii_lowercase();

    let mut leaked_text = Vec::new();
    let mut leaked_raw = Vec::new();
    let mut leaked_streams = Vec::new();
    let mut leaked_meta = Vec::new();

    let checked: Vec<&String> = target_strings
        .iter()
        .filter(|s| !s.trim().is_empty())
        .collect();
    for target in &checked {
        let needle = target.trim().to_ascii_lowercase();
        if needle.is_empty() {
            continue;
        }
        if extracted_lower.contains(&needle) {
            leaked_text.push((*target).clone());
        }
        if raw_lossy_lower.contains(&needle) {
            leaked_raw.push((*target).clone());
        }
        if all_decoded_streams.iter().any(|s| s.contains(&needle)) {
            leaked_streams.push((*target).clone());
        }
        if meta_lower.contains(&needle) {
            leaked_meta.push((*target).clone());
        }
    }

    let passed = leaked_text.is_empty()
        && leaked_raw.is_empty()
        && leaked_streams.is_empty()
        && leaked_meta.is_empty()
        && residual_in_rect.is_empty();

    let summary = if passed {
        format!(
            "PASS: verified {} target string(s) unrecoverable across extracted text, decoded streams, metadata, and raw PDF bytes (0 residual glyphs in rect)",
            checked.len()
        )
    } else {
        format!(
            "FAIL: leaked text={} raw={} streams={} metadata={} residualInRect={}",
            leaked_text.len(),
            leaked_raw.len(),
            leaked_streams.len(),
            leaked_meta.len(),
            residual_in_rect.len()
        )
    };

    Ok(VerificationReport {
        passed,
        page,
        rect,
        target_strings_checked: checked.len(),
        leaked_in_extracted_text: leaked_text,
        leaked_in_raw_bytes: leaked_raw,
        leaked_in_decoded_streams: leaked_streams,
        leaked_in_metadata: leaked_meta,
        residual_page_text_in_rect: residual_in_rect,
        summary,
    })
}
