// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Overlay stamping, watermarks, Bates numbering, headers/footers,
//! best-effort content-stream text replacement, and PDF theme/recolor exports.

use crate::ops::backends::{
    has_bin, path_str, pdf_page_sizes, qpdf_overlay, qpdf_recompress, qpdf_uncompress_streams,
    run_cmd_owned, search_pdf, write_tmp,
};
use crate::pdf::builder::{
    build_bates_pdf, build_header_footer_pdf, build_overlay_pdf, build_solid_bg_pdf,
    build_watermark_pdf, parse_page_spec, OverlayItem,
};
use crate::pdf::PdfDocument;
use crate::util::{format_iso_utc, now_secs, AppError, AppResult, TempDir};
use std::fs;

fn page_wh(pdf: &[u8]) -> AppResult<Vec<(f64, f64)>> {
    Ok(pdf_page_sizes(pdf)?
        .into_iter()
        .map(|(w, h, _)| (w, h))
        .collect())
}

/// Apply arbitrary top-left positioned annotation/stamp items via transparent PDF overlay.
pub fn apply_overlay(pdf: &[u8], items: &[OverlayItem], flatten: bool) -> AppResult<Vec<u8>> {
    if items.is_empty() {
        return Ok(pdf.to_vec());
    }
    let sizes = page_wh(pdf)?;
    let ov = build_overlay_pdf(&sizes, items);
    let stamped = qpdf_overlay(pdf, &ov, false)?;
    if flatten {
        crate::ops::inspect::flatten_pdf(&stamped).or(Ok(stamped))
    } else {
        Ok(stamped)
    }
}

/// Stamp diagonal or tiled text watermark across selected pages.
#[allow(clippy::too_many_arguments)]
pub fn apply_watermark(
    pdf: &[u8],
    text: &str,
    page_spec: &str,
    tiled: bool,
    angle: f64,
    font_size: f64,
    opacity: f64,
    color: (f64, f64, f64),
) -> AppResult<Vec<u8>> {
    if text.trim().is_empty() {
        return Err(AppError::invalid("watermark text cannot be empty"));
    }
    let sizes = page_wh(pdf)?;
    let target = parse_page_spec(page_spec, sizes.len())?;
    let ov = build_watermark_pdf(&sizes, text, &target, tiled, angle, font_size, opacity, color);
    qpdf_overlay(pdf, &ov, false)
}

/// Stamp sequential Bates numbering across selected pages.
#[allow(clippy::too_many_arguments)]
pub fn apply_bates(
    pdf: &[u8],
    prefix: &str,
    suffix: &str,
    start: u64,
    digits: usize,
    position: &str,
    font_size: f64,
    color: (f64, f64, f64),
    page_spec: &str,
) -> AppResult<Vec<u8>> {
    let sizes = page_wh(pdf)?;
    let target = parse_page_spec(page_spec, sizes.len())?;
    let ov = build_bates_pdf(
        &sizes, prefix, suffix, start, digits, position, font_size, color, &target,
    );
    qpdf_overlay(pdf, &ov, false)
}

/// Stamp headers and footers with `{page}`, `{total}`, `{date}`, `{file}` placeholders.
#[allow(clippy::too_many_arguments)]
pub fn apply_header_footer(
    pdf: &[u8],
    hl: &str,
    hc: &str,
    hr: &str,
    fl: &str,
    fc: &str,
    fr: &str,
    font_size: f64,
    color: (f64, f64, f64),
    margin: f64,
    file_name: &str,
    page_spec: &str,
) -> AppResult<Vec<u8>> {
    let sizes = page_wh(pdf)?;
    let target = parse_page_spec(page_spec, sizes.len())?;
    let iso = format_iso_utc(now_secs());
    let date_str = &iso[..10];
    let ov = build_header_footer_pdf(
        &sizes, hl, hc, hr, fl, fc, fr, font_size, color, margin, file_name, date_str, &target,
    );
    qpdf_overlay(pdf, &ov, false)
}

/// Best-effort literal text replacement inside PDF content streams.
/// Returns `(pdf_bytes, replaced_count, mode, message)`.
pub fn replace_text(
    pdf: &[u8],
    find: &str,
    replace: &str,
    case_sensitive: bool,
    page_spec: &str,
) -> AppResult<(Vec<u8>, usize, String, String)> {
    if find.is_empty() {
        return Err(AppError::invalid("search string `find` cannot be empty"));
    }
    let sizes = page_wh(pdf)?;
    let total = sizes.len();
    let pages = parse_page_spec(page_spec, total)?;
    let target_opt = if pages.len() == total {
        None
    } else {
        Some(pages.as_slice())
    };

    let unc = qpdf_uncompress_streams(pdf).unwrap_or_else(|_| pdf.to_vec());
    let mut doc = PdfDocument::parse(&unc)?;
    let count = doc.replace_literal_text(find, replace, case_sensitive, target_opt);
    if count > 0 {
        let raw = doc.serialize();
        let out = qpdf_recompress(&raw).unwrap_or(raw);
        let msg = format!("Replaced {count} literal occurrence(s) in content streams.");
        return Ok((out, count, "content-stream".to_string(), msg));
    }

    // Check if the text exists in rendered extraction to give an honest diagnostic.
    let found_rendered = search_pdf(pdf, find, case_sensitive)
        .ok()
        .and_then(|j| j.get_usize("total"))
        .unwrap_or(0);
    if found_rendered > 0 {
        let msg = format!(
            "Found {found_rendered} visible match(es), but text uses a subset/CID/kerning font encoding that cannot be safely rewritten in place."
        );
        Ok((pdf.to_vec(), 0, "unsupported-font".to_string(), msg))
    } else {
        let msg = format!("No occurrences of \"{find}\" were found in the selected pages.");
        Ok((pdf.to_vec(), 0, "content-stream".to_string(), msg))
    }
}

/// Export recolored PDF variant: `"ink-saver"`, `"grayscale"`, `"dark-invert"`, `"sepia"`.
pub fn apply_theme_export(pdf: &[u8], mode: &str) -> AppResult<Vec<u8>> {
    let norm = mode.trim().to_ascii_lowercase().replace('_', "-");
    if !matches!(norm.as_str(), "ink-saver" | "grayscale" | "dark-invert" | "sepia") {
        return Err(AppError::invalid(format!(
            "unknown theme export mode `{mode}` (use ink-saver, grayscale, dark-invert, sepia)"
        )));
    }

    if norm == "grayscale" && has_bin("gs") {
        let tmp = TempDir::new("rusty-gray")?;
        let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
        let out_p = tmp.join("out.pdf");
        let args = [
            "-q".to_string(),
            "-dNOPAUSE".to_string(),
            "-dBATCH".to_string(),
            "-dSAFER".to_string(),
            "-sDEVICE=pdfwrite".to_string(),
            "-sColorConversionStrategy=Gray".to_string(),
            "-dProcessColorModel=/DeviceGray".to_string(),
            "-dOverrideICC".to_string(),
            format!("-sOutputFile={}", path_str(&out_p)?),
            path_str(&in_p)?.to_string(),
        ];
        if run_cmd_owned("gs", &args).is_ok() && out_p.exists() {
            return Ok(fs::read(&out_p)?);
        }
    }

    let unc = qpdf_uncompress_streams(pdf).unwrap_or_else(|_| pdf.to_vec());
    let mut doc = PdfDocument::parse(&unc)?;
    let _touched = doc.apply_stream_color_mode(&norm);
    let raw = doc.serialize();
    let recolored = qpdf_recompress(&raw).unwrap_or(raw);

    // Add matching paper backdrop underlay for dark-invert and sepia modes.
    match norm.as_str() {
        "dark-invert" => {
            let sizes = page_wh(&recolored)?;
            let bg = build_solid_bg_pdf(&sizes, (0.078, 0.078, 0.075)); // #141413
            qpdf_overlay(&recolored, &bg, true).or(Ok(recolored))
        }
        "sepia" => {
            let sizes = page_wh(&recolored)?;
            let bg = build_solid_bg_pdf(&sizes, (0.957, 0.925, 0.847)); // #F4ECD8
            qpdf_overlay(&recolored, &bg, true).or(Ok(recolored))
        }
        _ => Ok(recolored),
    }
}
