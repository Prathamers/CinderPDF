// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Open-core security & metadata module.
//! Basic metadata/XMP/history cleanup and structural single-file redaction (`pdf::redact` +
//! `pdf::verify`) are free under AGPL-3.0-only.
//! Automated PII Hunter, Forensic Audit, Burn-In Redaction, and AES-256 live in CinderPDF Pro.

use std::collections::BTreeMap;

use crate::json_obj;
use crate::ops::metadata::clean_metadata;
use crate::ops::RedactBox;
use crate::pdf::redact::{redact_region_verified, RedactOptions, RedactRect};
use crate::pdf::{PdfDocument, PdfObj};
use crate::util::{AppError, AppResult, Json};

/// Count `/Annots` entries across all pages (used by `inspect::doc_summary`).
pub(crate) fn count_annotations(pdf: &[u8]) -> usize {
    let Ok(doc) = PdfDocument::parse(pdf) else {
        return 0;
    };
    let mut total = 0usize;
    for pid in doc.ordered_page_ids() {
        if let Some((_, page)) = doc.objects.get(&pid) {
            if let Some(PdfObj::Arr(arr)) = page.dict_get("Annots") {
                total += arr.len();
            }
        }
    }
    total
}

/// Return attachment keys if present (basic fallback for Open Core).
pub(crate) fn qpdf_attachment_keys(_pdf: &[u8]) -> Vec<String> {
    Vec::new()
}

/// Basic metadata summary for Open Core UI badges.
pub fn forensic_audit(pdf: &[u8]) -> AppResult<Json> {
    let doc = PdfDocument::parse(pdf)?;
    let has_info = doc.trailer.contains_key("Info");
    let has_xmp = doc.has_risk_flag("Metadata");
    let encrypted = doc.trailer.contains_key("Encrypt");
    let mut findings = Vec::new();
    let mut score = 0i64;
    if has_info {
        score += 10;
        findings.push(json_obj! {
            "severity" => Json::s("low"),
            "category" => Json::s("metadata"),
            "title" => Json::s("Document Info metadata present"),
            "detail" => Json::s("Run Metadata Cleanup to strip /Info fields."),
        });
    }
    if has_xmp {
        score += 15;
        findings.push(json_obj! {
            "severity" => Json::s("medium"),
            "category" => Json::s("xmp"),
            "title" => Json::s("XMP XML metadata stream present"),
            "detail" => Json::s("Run Metadata Cleanup to strip /Metadata."),
        });
    }
    let risk_level = if score >= 50 {
        "high"
    } else if score >= 15 {
        "medium"
    } else {
        "low"
    };
    Ok(json_obj! {
        "riskScore" => Json::i(score),
        "riskLevel" => Json::s(risk_level),
        "findings" => Json::arr(findings),
        "metadata" => Json::obj(),
        "hasXmp" => Json::b(has_xmp),
        "hasJavaScript" => Json::b(false),
        "hasOpenAction" => Json::b(false),
        "hasLaunchAction" => Json::b(false),
        "hasEmbeddedFiles" => Json::b(false),
        "incrementalRevisions" => Json::usize(doc.incremental_revisions),
        "encrypted" => Json::b(encrypted),
    })
}

pub fn pii_scan(_pdf: &[u8], _kinds: &[String], _custom_pattern: Option<&str>) -> AppResult<Json> {
    Err(AppError::invalid(
        "Automated PII Hunter is available in CinderPDF Pro. Single-file structural redaction + verification are free via `rusty-pdf redact --input ... --page ... --rect ... --verify`.",
    ))
}

/// Basic single-region structural redaction wrapper for Open Core.
pub fn redact(
    pdf: &[u8],
    boxes: &[RedactBox],
    _burn_in: bool,
    _dpi: u32,
    color: (f64, f64, f64),
    _label_color: (f64, f64, f64),
) -> AppResult<(Vec<u8>, usize, bool)> {
    let mut current = pdf.to_vec();
    let mut count = 0usize;
    for b in boxes {
        let rect = RedactRect::new(b.x, b.y, b.w, b.h);
        let opts = RedactOptions {
            fill_rgb: color,
            label: if b.label.is_empty() { None } else { Some(b.label.clone()) },
            strip_metadata: true,
            top_left_origin: true,
        };
        let res = redact_region_verified(&current, b.page, rect, &opts, &[])?;
        current = res.bytes;
        count += 1;
    }
    Ok((current, count, true))
}

/// Basic metadata, XMP, and incremental history cleanup (powered by `ops::metadata`).
pub fn scrub(
    pdf: &[u8],
    metadata: bool,
    xmp: bool,
    _actions: bool,
    _embedded: bool,
    _annotations: bool,
    history: bool,
) -> AppResult<(Vec<u8>, Vec<String>, i64, i64)> {
    let before = forensic_audit(pdf)?.get_i64("riskScore").unwrap_or(0);
    let report = clean_metadata(pdf, metadata, xmp, history)?;
    let after = forensic_audit(&report.bytes)?.get_i64("riskScore").unwrap_or(0);
    Ok((report.bytes, report.removed_items, before, after))
}

pub fn update_metadata(
    pdf: &[u8],
    fields: &BTreeMap<String, String>,
    clear_others: bool,
) -> AppResult<Vec<u8>> {
    let mut doc = PdfDocument::parse(pdf)?;
    let info_id = if let Some(id) = doc.trailer.get("Info").and_then(|v| v.as_ref()).map(|(i, _)| i) {
        id
    } else {
        let next = doc.objects.keys().copied().max().unwrap_or(0) + 1;
        doc.objects.insert(next, (0, PdfObj::Dict(BTreeMap::new())));
        doc.trailer.insert("Info".to_string(), PdfObj::Ref(next, 0));
        next
    };
    if let Some((_, PdfObj::Dict(dict))) = doc.objects.get_mut(&info_id) {
        if clear_others {
            dict.clear();
        }
        for (k, v) in fields {
            if v.is_empty() {
                dict.remove(k);
            } else {
                dict.insert(k.clone(), PdfObj::Str(v.as_bytes().to_vec()));
            }
        }
    }
    Ok(doc.serialize())
}

pub fn encrypt(
    _pdf: &[u8],
    _user_pw: &str,
    _owner_pw: &str,
    _allow_print: bool,
    _allow_copy: bool,
    _allow_modify: bool,
) -> AppResult<Vec<u8>> {
    Err(AppError::invalid("AES-256 encryption is available in CinderPDF Pro."))
}

pub fn decrypt(_pdf: &[u8], _password: &str) -> AppResult<Vec<u8>> {
    Err(AppError::invalid("PDF decryption is available in CinderPDF Pro."))
}
