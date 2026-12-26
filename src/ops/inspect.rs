// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Document inspection, outline/bookmarks, table/image/link/font/attachment extraction,
//! size X-ray, prepress checks, AcroForm listing/filling, optimize/repair/PDF-A, and dev X-Ray.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use crate::json_obj;
use crate::ops::backends::{
    collect_page_ids, extract_page_layout, has_bin, obj_as_rect, parse_pdf_full, path_str,
    pdf_page_count, pdf_page_sizes, pdfmark_string, qpdf_recompress, resolve_inherited,
    resolve_obj, run_cmd, run_cmd_owned, run_gs_pdfmark, run_qpdf_owned, write_tmp, LayoutLine,
};
use crate::ops::security::{count_annotations, forensic_audit, qpdf_attachment_keys};
use crate::ops::{OutlineItem, WordBox};
use crate::pdf::types::escape_pdf_string;
use crate::pdf::{PdfDocument, PdfObj};
use crate::util::{csv_escape, human_bytes, safe_filename, sha256_hex, AppError, AppResult, Json, TempDir};

/// Build complete `DocSummary` JSON matching `docs/API_CONTRACT.md`.
pub fn doc_summary(
    pdf: &[u8],
    name: &str,
    source_path: Option<&str>,
    dirty: bool,
) -> AppResult<Json> {
    let size = pdf.len() as u64;
    let hash = sha256_hex(pdf);
    let short_hash = hash[..8.min(hash.len())].to_string();
    let page_sizes = pdf_page_sizes(pdf).unwrap_or_else(|_| vec![(612.0, 792.0, 0)]);
    let page_count = page_sizes.len();
    let meta = metadata_map(pdf);
    let flags = pdfinfo_flags(pdf);

    let pdf_version = flags
        .get_str("PDF version")
        .or_else(|| meta.get_str("PDF version"))
        .map(|s| s.to_string())
        .or_else(|| {
            let hdr = String::from_utf8_lossy(&pdf[..pdf.len().min(16)]);
            hdr.strip_prefix("%PDF-").map(|r| r.lines().next().unwrap_or("1.7").trim().to_string())
        })
        .unwrap_or_else(|| "1.7".to_string());

    let encrypted = flags
        .get_str("Encrypted")
        .or_else(|| meta.get_str("Encrypted"))
        .map(|s| s.starts_with("yes"))
        .unwrap_or(false);
    let linearized = flags
        .get_str("Optimized")
        .or_else(|| meta.get_str("Optimized"))
        .map(|s| s.starts_with("yes"))
        .unwrap_or(false);

    let pages_json: Vec<Json> = page_sizes
        .iter()
        .enumerate()
        .map(|(i, &(w, h, rot))| {
            json_obj! {
                "page" => Json::usize(i + 1),
                "width" => Json::n((w * 100.0).round() / 100.0),
                "height" => Json::n((h * 100.0).round() / 100.0),
                "rotation" => Json::i(rot as i64),
                "label" => Json::s((i + 1).to_string()),
            }
        })
        .collect();

    let audit = forensic_audit(pdf).unwrap_or_else(|_| {
        json_obj! {
            "riskScore" => Json::i(0),
            "riskLevel" => Json::s("low"),
            "annotationCount" => Json::usize(0),
        }
    });
    let risk_score = audit.get_i64("riskScore").unwrap_or(0);
    let risk_level = audit.get_str("riskLevel").unwrap_or("low").to_string();
    let annot_count = audit.get_usize("annotationCount").unwrap_or(0);

    let outline_count = get_outline(pdf)
        .ok()
        .and_then(|j| j.get_arr("items").map(|a| a.len()))
        .unwrap_or(0);
    let form_count = list_forms(pdf)
        .ok()
        .and_then(|j| j.get_arr("fields").map(|a| a.len()))
        .unwrap_or(0);
    let attach_count = list_attachments(pdf)
        .ok()
        .and_then(|j| j.get_arr("attachments").map(|a| a.len()))
        .unwrap_or(0);
    let font_count = extract_fonts(pdf)
        .ok()
        .and_then(|j| j.get_arr("fonts").map(|a| a.len()))
        .unwrap_or(0);

    Ok(json_obj! {
        "name" => Json::s(name),
        "sourcePath" => source_path.map(Json::s).unwrap_or(Json::Null),
        "size" => Json::u(size),
        "sizeHuman" => Json::s(human_bytes(size)),
        "pageCount" => Json::usize(page_count),
        "pdfVersion" => Json::s(pdf_version),
        "sha256" => Json::s(hash),
        "shortHash" => Json::s(short_hash),
        "encrypted" => Json::b(encrypted),
        "linearized" => Json::b(linearized),
        "title" => Json::s(meta.get_str("Title").unwrap_or("")),
        "author" => Json::s(meta.get_str("Author").unwrap_or("")),
        "subject" => Json::s(meta.get_str("Subject").unwrap_or("")),
        "creator" => Json::s(meta.get_str("Creator").unwrap_or("")),
        "producer" => Json::s(meta.get_str("Producer").unwrap_or("")),
        "pages" => Json::arr(pages_json),
        "riskScore" => Json::i(risk_score),
        "riskLevel" => Json::s(risk_level),
        "outlineCount" => Json::usize(outline_count),
        "formFieldCount" => Json::usize(form_count),
        "attachmentCount" => Json::usize(attach_count),
        "fontCount" => Json::usize(font_count),
        "annotationCount" => Json::usize(annot_count),
        "dirty" => Json::b(dirty),
    })
}

/// Read `pdfinfo` document flags (`PDF version`, `Encrypted`, `Optimized`, `Tagged`).
fn pdfinfo_flags(pdf: &[u8]) -> Json {
    let mut map = BTreeMap::new();
    if has_bin("pdfinfo") {
        if let Ok(tmp) = TempDir::new("rusty-pflags") {
            if let Ok(in_p) = write_tmp(&tmp, "in.pdf", pdf) {
                if let Ok(in_s) = path_str(&in_p) {
                    if let Ok(out) = run_cmd("pdfinfo", &[in_s]) {
                        let txt = String::from_utf8_lossy(&out.stdout);
                        for line in txt.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                let k = k.trim();
                                let v = v.trim();
                                if !k.is_empty() {
                                    map.insert(k.to_string(), Json::s(v));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Json::Obj(map)
}

/// Read `/Info` metadata dictionary as a flat JSON object (`pdfinfo -custom` + pure-Rust fallback).
pub fn metadata_map(pdf: &[u8]) -> Json {
    let mut map = BTreeMap::new();
    let mut pdfinfo_ok = false;
    if has_bin("pdfinfo") {
        if let Ok(tmp) = TempDir::new("rusty-info") {
            if let Ok(in_p) = write_tmp(&tmp, "in.pdf", pdf) {
                if let Ok(in_s) = path_str(&in_p) {
                    if let Ok(out) = run_cmd("pdfinfo", &["-custom", in_s]) {
                        pdfinfo_ok = true;
                        let txt = String::from_utf8_lossy(&out.stdout);
                        for line in txt.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                let k = k.trim();
                                let v = v.trim();
                                if !k.is_empty() {
                                    map.insert(k.to_string(), Json::s(v));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if !pdfinfo_ok && map.is_empty() {
        if let Ok(doc) = parse_pdf_full(pdf) {
            if let Some(PdfObj::Ref(info_id, _)) = doc.trailer.get("Info") {
                if let Some((_, PdfObj::Dict(d))) = doc.objects.get(info_id) {
                    for (k, v) in d {
                        if let PdfObj::Str(bytes) = resolve_obj(&doc, v) {
                            map.insert(k.clone(), Json::s(decode_pdf_text_string(bytes)));
                        }
                    }
                }
            }
        }
    }
    Json::Obj(map)
}

fn decode_pdf_text_string(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 4 {
        let mut units = Vec::with_capacity((bytes.len() - 2) / 2);
        for chunk in bytes[2..].chunks_exact(2) {
            units.push(u16::from_be_bytes([chunk[0], chunk[1]]));
        }
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len() >= 4 {
        let mut units = Vec::with_capacity((bytes.len() - 2) / 2);
        for chunk in bytes[2..].chunks_exact(2) {
            units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

// ---------------------------------------------------------------------------
// Outlines / Bookmarks
// ---------------------------------------------------------------------------

/// Extract the PDF `/Outlines` hierarchy into `{ items, markdown }`.
pub fn get_outline(pdf: &[u8]) -> AppResult<Json> {
    let doc = parse_pdf_full(pdf)?;
    let page_ids = collect_page_ids(&doc);
    let page_map: BTreeMap<u32, usize> = page_ids
        .iter()
        .enumerate()
        .map(|(i, &id)| (id, i + 1))
        .collect();

    let mut named_dests: BTreeMap<String, usize> = BTreeMap::new();
    collect_named_dests(&doc, &page_map, &mut named_dests);

    let mut items = Vec::new();
    if let Some(PdfObj::Ref(root_id, _)) = doc.trailer.get("Root") {
        if let Some((_, PdfObj::Dict(cat))) = doc.objects.get(root_id) {
            if let Some(ol_obj) = cat.get("Outlines") {
                if let PdfObj::Dict(ol_dict) = resolve_obj(&doc, ol_obj) {
                    let mut visited = BTreeSet::new();
                    if let Some(first) = ol_dict.get("First") {
                        walk_outline(
                            &doc,
                            first,
                            1,
                            &page_map,
                            &named_dests,
                            &mut visited,
                            &mut items,
                        );
                    }
                }
            }
        }
    }

    Ok(format_outline_json(&items))
}

fn walk_outline(
    doc: &PdfDocument,
    node_ref: &PdfObj,
    level: usize,
    page_map: &BTreeMap<u32, usize>,
    named_dests: &BTreeMap<String, usize>,
    visited: &mut BTreeSet<u32>,
    out: &mut Vec<OutlineItem>,
) {
    let mut cur = Some(node_ref);
    while let Some(obj) = cur {
        let id_opt = match obj {
            PdfObj::Ref(id, _) => Some(*id),
            _ => None,
        };
        if let Some(id) = id_opt {
            if !visited.insert(id) {
                break;
            }
        }
        let PdfObj::Dict(d) = resolve_obj(doc, obj) else {
            break;
        };
        let title = d
            .get("Title")
            .map(|o| resolve_obj(doc, o))
            .and_then(|o| match o {
                PdfObj::Str(b) => Some(decode_pdf_text_string(b)),
                _ => None,
            })
            .unwrap_or_default()
            .trim()
            .to_string();

        let page = resolve_outline_page(doc, d, page_map, named_dests).unwrap_or(1);
        if !title.is_empty() {
            out.push(OutlineItem {
                id: format!("ol-{}", out.len() + 1),
                title,
                page,
                level: level.clamp(1, 6),
            });
        }
        if let Some(first) = d.get("First") {
            walk_outline(doc, first, level + 1, page_map, named_dests, visited, out);
        }
        cur = d.get("Next");
    }
}

fn resolve_outline_page(
    doc: &PdfDocument,
    dict: &BTreeMap<String, PdfObj>,
    page_map: &BTreeMap<u32, usize>,
    named_dests: &BTreeMap<String, usize>,
) -> Option<usize> {
    if let Some(dest) = dict.get("Dest") {
        if let Some(p) = resolve_dest_obj(doc, dest, page_map, named_dests) {
            return Some(p);
        }
    }
    if let Some(action) = dict.get("A") {
        if let PdfObj::Dict(ad) = resolve_obj(doc, action) {
            if let Some(dest) = ad.get("D") {
                if let Some(p) = resolve_dest_obj(doc, dest, page_map, named_dests) {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn resolve_dest_obj(
    doc: &PdfDocument,
    dest: &PdfObj,
    page_map: &BTreeMap<u32, usize>,
    named_dests: &BTreeMap<String, usize>,
) -> Option<usize> {
    match resolve_obj(doc, dest) {
        PdfObj::Arr(arr) if !arr.is_empty() => match &arr[0] {
            PdfObj::Ref(pid, _) => page_map.get(pid).copied(),
            PdfObj::Int(idx) => Some((*idx as usize) + 1),
            _ => None,
        },
        PdfObj::Dict(d) => d
            .get("D")
            .and_then(|inner| resolve_dest_obj(doc, inner, page_map, named_dests)),
        PdfObj::Str(b) => named_dests.get(&decode_pdf_text_string(b)).copied(),
        PdfObj::Name(n) => named_dests.get(n).copied(),
        _ => None,
    }
}

fn collect_named_dests(
    doc: &PdfDocument,
    page_map: &BTreeMap<u32, usize>,
    out: &mut BTreeMap<String, usize>,
) {
    let Some(PdfObj::Ref(root_id, _)) = doc.trailer.get("Root") else {
        return;
    };
    let Some((_, PdfObj::Dict(cat))) = doc.objects.get(root_id) else {
        return;
    };
    if let Some(names_obj) = cat.get("Names") {
        if let PdfObj::Dict(names_d) = resolve_obj(doc, names_obj) {
            if let Some(dests_tree) = names_d.get("Dests") {
                walk_dest_name_tree(doc, dests_tree, page_map, out);
            }
        }
    }
}

fn walk_dest_name_tree(
    doc: &PdfDocument,
    node: &PdfObj,
    page_map: &BTreeMap<u32, usize>,
    out: &mut BTreeMap<String, usize>,
) {
    let PdfObj::Dict(d) = resolve_obj(doc, node) else {
        return;
    };
    if let Some(PdfObj::Arr(arr)) = d.get("Names").map(|o| resolve_obj(doc, o)) {
        for pair in arr.chunks_exact(2) {
            if let PdfObj::Str(name_b) = resolve_obj(doc, &pair[0]) {
                if let Some(p) = resolve_dest_obj(doc, &pair[1], page_map, &BTreeMap::new()) {
                    out.insert(decode_pdf_text_string(name_b), p);
                }
            }
        }
    }
    if let Some(PdfObj::Arr(kids)) = d.get("Kids").map(|o| resolve_obj(doc, o)) {
        for k in kids {
            walk_dest_name_tree(doc, k, page_map, out);
        }
    }
}

fn format_outline_json(items: &[OutlineItem]) -> Json {
    let mut md = String::new();
    let arr: Vec<Json> = items
        .iter()
        .map(|it| {
            let indent = "  ".repeat(it.level.saturating_sub(1));
            md.push_str(&format!("{indent}- {} (p. {})\n", it.title, it.page));
            json_obj! {
                "id" => Json::s(&it.id),
                "title" => Json::s(&it.title),
                "page" => Json::usize(it.page),
                "level" => Json::usize(it.level),
            }
        })
        .collect();
    json_obj! {
        "items" => Json::arr(arr),
        "markdown" => Json::s(md.trim_end()),
    }
}

/// Auto-synthesize document outline / TOC from text line height, numbering, and spacing heuristics.
pub fn auto_outline(pdf: &[u8]) -> AppResult<Json> {
    let page_count = pdf_page_count(pdf)?;
    let mut all_lines: Vec<(usize, f64, LayoutLine, f64)> = Vec::new();
    let mut heights: Vec<f64> = Vec::new();
    let mut repeat_counts: BTreeMap<String, usize> = BTreeMap::new();

    for p in 1..=page_count {
        let (_pw, ph, _full, _words, lines) = extract_page_layout(pdf, p)?;
        let mut prev_bottom = 0.0f64;
        let mut page_seen: BTreeSet<String> = BTreeSet::new();
        for line in lines {
            let text = line
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            if page_seen.insert(trimmed.to_lowercase()) {
                *repeat_counts.entry(trimmed.to_lowercase()).or_insert(0) += 1;
            }
            let gap = if prev_bottom > 0.0 {
                (line.y - prev_bottom).max(0.0)
            } else {
                24.0
            };
            prev_bottom = line.y + line.h;
            if line.h >= 5.0 && line.h <= 64.0 {
                heights.push(line.h);
            }
            all_lines.push((p, ph, line, gap));
        }
    }

    if all_lines.is_empty() {
        return Ok(format_outline_json(&[]));
    }

    heights.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let body_h = heights[heights.len() / 2].max(8.0);

    let mut items = Vec::new();
    let mut seen_titles = BTreeSet::new();
    let mut heading_heights = Vec::new();

    let mut candidates: Vec<(usize, String, f64, usize)> = Vec::new();
    for (p, ph, line, gap) in &all_lines {
        let text = line
            .words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let t = text.trim();
        if t.len() < 3 || t.len() > 105 {
            continue;
        }
        // Skip page numbers, symbols, bracketed labels, and running headers/footers.
        let alpha_count = t.chars().filter(|c| c.is_ascii_alphabetic()).count();
        if alpha_count < 3 || t.contains('[') || t.contains(']') {
            continue;
        }
        let is_repeated_chrome = page_count >= 3
            && repeat_counts.get(&t.to_lowercase()).copied().unwrap_or(0) >= 3;
        let in_header_footer_band = (*p > 1 && line.y < 42.0) || (line.y + line.h > *ph - 42.0);
        if is_repeated_chrome || in_header_footer_band {
            continue;
        }
        let ratio = line.h / body_h;
        let numbered_lvl = detect_numbered_heading_level(t);
        let is_caps = ratio >= 1.02
            && t.len() >= 5
            && t.len() <= 55
            && alpha_count >= 4
            && t.chars()
                .filter(|c| c.is_ascii_alphabetic())
                .all(|c| c.is_ascii_uppercase());
        let ends_period = t.ends_with('.') && numbered_lvl.is_none();

        let looks_like_heading = (ratio >= 1.25 && !ends_period && alpha_count >= 4)
            || (numbered_lvl.is_some() && ratio >= 1.0 && !ends_period && t.len() <= 85)
            || (is_caps && *gap >= body_h * 0.9 && t.split_whitespace().count() <= 7);

        if looks_like_heading {
            heading_heights.push(line.h);
            candidates.push((*p, t.to_string(), line.h, numbered_lvl.unwrap_or(0)));
        }
    }

    // Cluster distinct heading sizes into level 1..=3.
    heading_heights.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let mut size_tiers: Vec<f64> = Vec::new();
    for h in heading_heights {
        if size_tiers.last().map(|&prev| (prev - h).abs() > 1.5).unwrap_or(true) {
            size_tiers.push(h);
        }
        if size_tiers.len() == 3 {
            break;
        }
    }

    for (p, title, h, num_lvl) in candidates {
        let key = (p, title.to_lowercase());
        if !seen_titles.insert(key) {
            continue;
        }
        let level = if num_lvl > 0 {
            num_lvl.clamp(1, 3)
        } else {
            size_tiers
                .iter()
                .position(|&th| (th - h).abs() <= 1.5)
                .map(|i| i + 1)
                .unwrap_or(2)
        };
        items.push(OutlineItem {
            id: format!("ol-{}", items.len() + 1),
            title,
            page: p,
            level,
        });
        if items.len() >= 120 {
            break;
        }
    }

    Ok(format_outline_json(&items))
}

fn detect_numbered_heading_level(s: &str) -> Option<usize> {
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("chapter ") || lower.starts_with("part ") || lower.starts_with("appendix ") {
        return Some(1);
    }
    if lower.starts_with("section ") {
        return Some(2);
    }
    let first = s.split_whitespace().next()?;
    let trimmed = first.trim_end_matches('.');
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let segs: Vec<&str> = trimmed.split('.').collect();
    if segs.iter().any(|sg| sg.is_empty() || sg.len() > 2) {
        return None;
    }
    // Must be followed by a word starting with uppercase letter.
    let rest = s[first.len()..].trim_start();
    if !rest.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false) {
        return None;
    }
    if segs.len() == 1 && first.ends_with('.') {
        Some(1)
    } else if segs.len() >= 2 {
        Some(segs.len().clamp(1, 3))
    } else {
        None
    }
}

/// Write a real hierarchical `/Outlines` bookmark tree into the PDF via Ghostscript `pdfmark`.
pub fn save_outline(pdf: &[u8], items: &[OutlineItem]) -> AppResult<Vec<u8>> {
    let page_count = pdf_page_count(pdf)?;
    if items.is_empty() {
        // Strip existing outlines cleanly.
        let mut doc = parse_pdf_full(pdf)?;
        if let Some(PdfObj::Ref(root_id, _)) = doc.trailer.get("Root").cloned() {
            if let Some((_, PdfObj::Dict(cat))) = doc.objects.get_mut(&root_id) {
                cat.remove("Outlines");
            }
        }
        let raw = doc.serialize();
        return qpdf_recompress(&raw).or(Ok(raw));
    }

    #[derive(Clone)]
    struct Node {
        title: String,
        page: usize,
        children: Vec<Node>,
    }

    // Build well-formed tree regardless of skipped levels.
    let mut roots: Vec<Node> = Vec::new();
    let mut stack: Vec<(usize, Vec<usize>)> = Vec::new(); // (level, path in roots)
    for it in items {
        let title = it.title.trim();
        if title.is_empty() {
            continue;
        }
        let page = it.page.clamp(1, page_count);
        let level = it.level.clamp(1, 6);
        while let Some((sl, _)) = stack.last() {
            if *sl >= level {
                stack.pop();
            } else {
                break;
            }
        }
        let node = Node {
            title: title.to_string(),
            page,
            children: Vec::new(),
        };
        if let Some((_, parent_path)) = stack.last().cloned() {
            let mut target = &mut roots[parent_path[0]];
            for &idx in &parent_path[1..] {
                target = &mut target.children[idx];
            }
            let child_idx = target.children.len();
            target.children.push(node);
            let mut next_path = parent_path;
            next_path.push(child_idx);
            stack.push((level, next_path));
        } else {
            let idx = roots.len();
            roots.push(node);
            stack.push((level, vec![idx]));
        }
    }

    fn emit_nodes(nodes: &[Node], out: &mut String) {
        for n in nodes {
            let t = pdfmark_string(&n.title);
            if n.children.is_empty() {
                out.push_str(&format!(
                    "[ /Title {t} /Page {} /View [/FitH null] /OUT pdfmark\n",
                    n.page
                ));
            } else {
                out.push_str(&format!(
                    "[ /Count {} /Title {t} /Page {} /View [/FitH null] /OUT pdfmark\n",
                    n.children.len(),
                    n.page
                ));
                emit_nodes(&n.children, out);
            }
        }
    }

    let mut pm = String::new();
    emit_nodes(&roots, &mut pm);

    if has_bin("gs") {
        // Strip old outlines first so GS doesn't merge duplicates.
        let cleaned = match parse_pdf_full(pdf) {
            Ok(mut doc) => {
                if let Some(PdfObj::Ref(root_id, _)) = doc.trailer.get("Root").cloned() {
                    if let Some((_, PdfObj::Dict(cat))) = doc.objects.get_mut(&root_id) {
                        cat.remove("Outlines");
                    }
                }
                doc.serialize()
            }
            Err(_) => pdf.to_vec(),
        };
        return run_gs_pdfmark(&cleaned, &pm);
    }

    // Pure-Rust flat outline fallback when Ghostscript is absent.
    let mut doc = parse_pdf_full(pdf)?;
    let page_ids = collect_page_ids(&doc);
    let mut next_id = doc.objects.keys().copied().max().unwrap_or(0) + 1;
    let ol_root_id = next_id;
    next_id += 1;
    let mut item_ids = Vec::new();
    for _ in items {
        item_ids.push(next_id);
        next_id += 1;
    }
    for (i, it) in items.iter().enumerate() {
        let mut d = BTreeMap::new();
        d.insert("Title".to_string(), PdfObj::Str(it.title.as_bytes().to_vec()));
        d.insert("Parent".to_string(), PdfObj::Ref(ol_root_id, 0));
        if i > 0 {
            d.insert("Prev".to_string(), PdfObj::Ref(item_ids[i - 1], 0));
        }
        if i + 1 < item_ids.len() {
            d.insert("Next".to_string(), PdfObj::Ref(item_ids[i + 1], 0));
        }
        if let Some(&pid) = page_ids.get(it.page.clamp(1, page_ids.len()) - 1) {
            d.insert(
                "Dest".to_string(),
                PdfObj::Arr(vec![PdfObj::Ref(pid, 0), PdfObj::Name("Fit".to_string())]),
            );
        }
        doc.objects.insert(item_ids[i], (0, PdfObj::Dict(d)));
    }
    let mut ol = BTreeMap::new();
    ol.insert("Type".to_string(), PdfObj::Name("Outlines".to_string()));
    ol.insert("Count".to_string(), PdfObj::Int(item_ids.len() as i64));
    if let (Some(&f), Some(&l)) = (item_ids.first(), item_ids.last()) {
        ol.insert("First".to_string(), PdfObj::Ref(f, 0));
        ol.insert("Last".to_string(), PdfObj::Ref(l, 0));
    }
    doc.objects.insert(ol_root_id, (0, PdfObj::Dict(ol)));
    if let Some(PdfObj::Ref(root_id, _)) = doc.trailer.get("Root").cloned() {
        if let Some((_, PdfObj::Dict(cat))) = doc.objects.get_mut(&root_id) {
            cat.insert("Outlines".to_string(), PdfObj::Ref(ol_root_id, 0));
        }
    }
    Ok(doc.serialize())
}

// ---------------------------------------------------------------------------
// Data Extraction: tables, images, links, fonts, attachments
// ---------------------------------------------------------------------------

/// Extract structured tables using columnar x-gap clustering over `pdftotext -bbox-layout`.
pub fn extract_tables(pdf: &[u8], target_page: usize) -> AppResult<Json> {
    let total = pdf_page_count(pdf)?;
    let pages: Vec<usize> = if target_page >= 1 && target_page <= total {
        vec![target_page]
    } else {
        (1..=total).collect()
    };

    let mut tables = Vec::new();
    let mut global_idx = 0usize;

    for p in pages {
        let (_pw, _ph, _full, words, _lines) = extract_page_layout(pdf, p)?;
        if words.is_empty() {
            continue;
        }
        // Group words into horizontal visual rows by y-center tolerance.
        let mut sorted = words;
        sorted.sort_by(|a, b| {
            let ay = a.y + a.h * 0.5;
            let by = b.y + b.h * 0.5;
            ay.partial_cmp(&by).unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut rows: Vec<Vec<WordBox>> = Vec::new();
        for w in sorted {
            let yc = w.y + w.h * 0.5;
            let tol = (w.h * 0.55).max(3.5);
            if let Some(last) = rows.last_mut() {
                let l_yc = last.iter().map(|lw| lw.y + lw.h * 0.5).sum::<f64>() / last.len() as f64;
                if (yc - l_yc).abs() <= tol {
                    last.push(w);
                    continue;
                }
            }
            rows.push(vec![w]);
        }
        for row in &mut rows {
            row.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        }

        // Split each row into visual cells wherever horizontal gap exceeds column threshold.
        let row_cells: Vec<Vec<(f64, f64, String)>> = rows
            .iter()
            .map(|r| split_row_into_cells(r))
            .collect();

        // Find contiguous runs of rows with >= 2 cells.
        let mut i = 0;
        while i < row_cells.len() {
            if row_cells[i].len() < 2 {
                i += 1;
                continue;
            }
            let start = i;
            let mut max_cols = row_cells[i].len();
            while i < row_cells.len() && row_cells[i].len() >= 2 {
                max_cols = max_cols.max(row_cells[i].len());
                i += 1;
            }
            let run_len = i - start;
            // Require >= 2 rows and reasonable vertical proximity to filter prose columns.
            if run_len < 2 || max_cols > 16 {
                continue;
            }
            let avg_cols = row_cells[start..i].iter().map(|r| r.len()).sum::<usize>() as f64 / run_len as f64;
            if avg_cols < 1.8 {
                continue;
            }

            // Build column anchor intervals by clustering cell x0 starts.
            let mut anchors: Vec<(f64, f64)> = Vec::new();
            let mut all_cells: Vec<(f64, f64)> = Vec::new();
            for r in &row_cells[start..i] {
                for &(x0, x1, _) in r {
                    all_cells.push((x0, x1));
                }
            }
            all_cells.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            for (x0, x1) in all_cells {
                if let Some(last) = anchors.last_mut() {
                    if x0 <= last.1 + 6.0 && (x0 - last.0).abs() <= 24.0 {
                        last.0 = last.0.min(x0);
                        last.1 = last.1.max(x1);
                        continue;
                    }
                }
                anchors.push((x0, x1));
            }
            if anchors.len() < 2 || anchors.len() > 16 {
                continue;
            }

            let mut grid: Vec<Vec<String>> = Vec::with_capacity(run_len);
            for r in &row_cells[start..i] {
                let mut grow = vec![String::new(); anchors.len()];
                for (x0, x1, txt) in r {
                    let mid = (x0 + x1) * 0.5;
                    let best = anchors
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            let da = ((a.0 + a.1) * 0.5 - mid).abs().min((a.0 - x0).abs());
                            let db = ((b.0 + b.1) * 0.5 - mid).abs().min((b.0 - x0).abs());
                            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|(idx, _)| idx)
                        .unwrap_or(0);
                    if !grow[best].is_empty() {
                        grow[best].push(' ');
                    }
                    grow[best].push_str(txt);
                }
                grid.push(grow);
            }

            let csv = grid
                .iter()
                .map(|r| r.iter().map(|c| csv_escape(c)).collect::<Vec<_>>().join(","))
                .collect::<Vec<_>>()
                .join("\n");
            let tsv = grid
                .iter()
                .map(|r| r.join("\t"))
                .collect::<Vec<_>>()
                .join("\n");
            let markdown = format_markdown_table(&grid);
            let rows_json: Vec<Json> = grid
                .into_iter()
                .map(|r| Json::arr(r.into_iter().map(Json::s).collect()))
                .collect();

            global_idx += 1;
            tables.push(json_obj! {
                "page" => Json::usize(p),
                "index" => Json::usize(global_idx),
                "rows" => Json::arr(rows_json),
                "csv" => Json::s(csv),
                "tsv" => Json::s(tsv),
                "markdown" => Json::s(markdown),
            });
        }
    }

    Ok(json_obj! {
        "tables" => Json::arr(tables),
    })
}

fn split_row_into_cells(words: &[WordBox]) -> Vec<(f64, f64, String)> {
    if words.is_empty() {
        return Vec::new();
    }
    let avg_h = words.iter().map(|w| w.h).sum::<f64>() / words.len() as f64;
    let gap_thresh = (avg_h * 1.15).max(10.0);
    let mut cells: Vec<(f64, f64, String)> = Vec::new();
    for w in words {
        if let Some(last) = cells.last_mut() {
            let gap = w.x - last.1;
            if gap <= gap_thresh {
                last.1 = last.1.max(w.x + w.w);
                last.2.push(' ');
                last.2.push_str(&w.text);
                continue;
            }
        }
        cells.push((w.x, w.x + w.w, w.text.clone()));
    }
    cells
}

fn format_markdown_table(grid: &[Vec<String>]) -> String {
    if grid.is_empty() {
        return String::new();
    }
    let cols = grid[0].len();
    let mut out = String::new();
    for (r_idx, row) in grid.iter().enumerate() {
        out.push('|');
        for c in row {
            out.push(' ');
            out.push_str(&c.replace('|', "\\|"));
            out.push_str(" |");
        }
        out.push('\n');
        if r_idx == 0 {
            out.push('|');
            for _ in 0..cols {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out.trim_end().to_string()
}

/// List embedded raster images via `pdfimages -list`.
pub fn extract_images_info(pdf: &[u8]) -> AppResult<Json> {
    let mut images = Vec::new();
    if has_bin("pdfimages") {
        let tmp = TempDir::new("rusty-imgs")?;
        let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
        if let Ok(out) = run_cmd("pdfimages", &["-list", path_str(&in_p)?]) {
            let txt = String::from_utf8_lossy(&out.stdout);
            for (li, line) in txt.lines().enumerate() {
                if li < 2 {
                    continue;
                }
                let cols: Vec<&str> = line.split_whitespace().collect();
                // page num type width height color comp bpc enc interp object ID x-ppi y-ppi size ratio
                if cols.len() >= 15 {
                    let page: usize = cols[0].parse().unwrap_or(1);
                    let num: usize = cols[1].parse().unwrap_or(images.len());
                    let width: usize = cols[3].parse().unwrap_or(0);
                    let height: usize = cols[4].parse().unwrap_or(0);
                    let color = cols[5];
                    let comp: usize = cols[6].parse().unwrap_or(0);
                    let bpc: usize = cols[7].parse().unwrap_or(0);
                    let enc = cols[8];
                    let x_ppi: usize = cols.get(12).and_then(|s| s.parse().ok()).unwrap_or(0);
                    let size = cols.get(14).copied().unwrap_or("—");
                    images.push(json_obj! {
                        "index" => Json::usize(num),
                        "page" => Json::usize(page),
                        "width" => Json::usize(width),
                        "height" => Json::usize(height),
                        "color" => Json::s(color),
                        "comp" => Json::usize(comp),
                        "bpc" => Json::usize(bpc),
                        "ppi" => Json::usize(x_ppi),
                        "size" => Json::s(size),
                        "enc" => Json::s(enc),
                    });
                }
            }
        }
    }
    Ok(json_obj! {
        "images" => Json::arr(images),
    })
}

/// Extract clickable `/URI` link annotations with top-left coordinates.
pub fn extract_links(pdf: &[u8]) -> AppResult<Json> {
    let mut links = Vec::new();
    if let Ok(doc) = parse_pdf_full(pdf) {
        let page_ids = collect_page_ids(&doc);
        for (idx, &pid) in page_ids.iter().enumerate() {
            let pnum = idx + 1;
            let media = resolve_inherited(&doc, pid, "CropBox")
                .or_else(|| resolve_inherited(&doc, pid, "MediaBox"))
                .map(|o| resolve_obj(&doc, o))
                .and_then(obj_as_rect)
                .unwrap_or([0.0, 0.0, 612.0, 792.0]);
            let ph = (media[3] - media[1]).abs();
            let Some((_, PdfObj::Dict(pdict))) = doc.objects.get(&pid) else {
                continue;
            };
            let Some(annots_obj) = pdict.get("Annots") else {
                continue;
            };
            let PdfObj::Arr(annots) = resolve_obj(&doc, annots_obj) else {
                continue;
            };
            for a in annots {
                let PdfObj::Dict(ad) = resolve_obj(&doc, a) else {
                    continue;
                };
                let subtype = ad.get("Subtype").and_then(|o| match resolve_obj(&doc, o) {
                    PdfObj::Name(n) => Some(n.as_str()),
                    _ => None,
                });
                if subtype != Some("Link") {
                    continue;
                }
                let uri = ad.get("A").and_then(|act| match resolve_obj(&doc, act) {
                    PdfObj::Dict(actd) => actd.get("URI").and_then(|u| match resolve_obj(&doc, u) {
                        PdfObj::Str(b) => Some(decode_pdf_text_string(b)),
                        _ => None,
                    }),
                    _ => None,
                });
                if let Some(uri) = uri {
                    let rect = ad
                        .get("Rect")
                        .map(|o| resolve_obj(&doc, o))
                        .and_then(obj_as_rect)
                        .unwrap_or([0.0, 0.0, 0.0, 0.0]);
                    let x0 = rect[0].min(rect[2]) - media[0].min(media[2]);
                    let x1 = rect[0].max(rect[2]) - media[0].min(media[2]);
                    let y_bot = rect[1].min(rect[3]) - media[1].min(media[3]);
                    let y_top = rect[1].max(rect[3]) - media[1].min(media[3]);
                    links.push(json_obj! {
                        "page" => Json::usize(pnum),
                        "uri" => Json::s(uri),
                        "x" => Json::n((x0 * 100.0).round() / 100.0),
                        "y" => Json::n(((ph - y_top) * 100.0).round() / 100.0),
                        "w" => Json::n(((x1 - x0).max(0.0) * 100.0).round() / 100.0),
                        "h" => Json::n(((y_top - y_bot).max(0.0) * 100.0).round() / 100.0),
                    });
                }
            }
        }
    }
    if links.is_empty() && has_bin("pdfinfo") {
        let tmp = TempDir::new("rusty-urls")?;
        if let Ok(in_p) = write_tmp(&tmp, "in.pdf", pdf) {
            if let Ok(out) = run_cmd("pdfinfo", &["-url", path_str(&in_p)?]) {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let u = line.trim();
                    if u.starts_with("http") || u.starts_with("mailto:") {
                        links.push(json_obj! {
                            "page" => Json::usize(1),
                            "uri" => Json::s(u),
                            "x" => Json::n(0.0),
                            "y" => Json::n(0.0),
                            "w" => Json::n(0.0),
                            "h" => Json::n(0.0),
                        });
                    }
                }
            }
        }
    }
    Ok(json_obj! {
        "links" => Json::arr(links),
    })
}

/// Extract font inventory via `pdffonts`.
pub fn extract_fonts(pdf: &[u8]) -> AppResult<Json> {
    let mut fonts = Vec::new();
    if has_bin("pdffonts") {
        let tmp = TempDir::new("rusty-fonts")?;
        let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
        if let Ok(out) = run_cmd("pdffonts", &[path_str(&in_p)?]) {
            let txt = String::from_utf8_lossy(&out.stdout);
            for (li, line) in txt.lines().enumerate() {
                if li < 2 || line.trim().is_empty() {
                    continue;
                }
                // Parse trailing columns right-to-left because font names/types can contain spaces.
                let toks: Vec<&str> = line.split_whitespace().collect();
                if toks.len() < 7 {
                    continue;
                }
                let n = toks.len();
                let obj_id = format!("{} {}", toks[n - 2], toks[n - 1]);
                let uni = toks[n - 3];
                let _ = uni;
                let sub = toks[n - 4] == "yes";
                let emb = toks[n - 5] == "yes";
                let encoding = toks[n - 6].to_string();
                let name = toks[0].to_string();
                let ftype = toks[1..n - 6].join(" ");
                fonts.push(json_obj! {
                    "name" => Json::s(name),
                    "type" => Json::s(ftype),
                    "encoding" => Json::s(encoding),
                    "embedded" => Json::b(emb),
                    "subset" => Json::b(sub),
                    "objectId" => Json::s(obj_id),
                });
            }
        }
    }
    Ok(json_obj! {
        "fonts" => Json::arr(fonts),
    })
}

/// List embedded file attachments via `pdfdetach -list` (fallback `qpdf --list-attachments`).
pub fn list_attachments(pdf: &[u8]) -> AppResult<Json> {
    let mut attachments = Vec::new();
    if has_bin("pdfdetach") {
        let tmp = TempDir::new("rusty-att")?;
        let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
        if let Ok(out) = run_cmd("pdfdetach", &["-list", path_str(&in_p)?]) {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with("0 embedded") {
                    continue;
                }
                if let Some((_idx_s, rest)) = t.split_once(':') {
                    let rest = rest.trim();
                    let (fname, size_val) = if let Some(p_idx) = rest.rfind(" (") {
                        let tail = rest[p_idx + 2..].trim_end_matches(')');
                        let bytes = tail
                            .split_whitespace()
                            .next()
                            .and_then(|n| n.parse::<u64>().ok())
                            .unwrap_or(0);
                        (rest[..p_idx].trim(), bytes)
                    } else {
                        (rest, 0)
                    };
                    if !fname.is_empty() {
                        attachments.push(json_obj! {
                            "name" => Json::s(fname),
                            "size" => Json::u(size_val),
                        });
                    }
                }
            }
        }
    }
    if attachments.is_empty() {
        for key in qpdf_attachment_keys(pdf) {
            attachments.push(json_obj! {
                "name" => Json::s(key),
                "size" => Json::u(0),
            });
        }
    }
    // Populate exact decompressed byte sizes via qpdf --show-attachment when pdfdetach omits them.
    if !attachments.is_empty() && has_bin("qpdf") && attachments.len() <= 32 {
        let keys = qpdf_attachment_keys(pdf);
        if let Ok(tmp) = TempDir::new("rusty-attsz") {
            if let Ok(in_p) = write_tmp(&tmp, "in.pdf", pdf) {
                if let Ok(in_s) = path_str(&in_p) {
                    for att in &mut attachments {
                        if att.get("size").and_then(|v| v.as_u64()).unwrap_or(0) == 0 {
                            let name = att.get_str("name").unwrap_or("").to_string();
                            let key = keys
                                .iter()
                                .find(|k| k.as_str() == name || k.ends_with(&name))
                                .cloned()
                                .unwrap_or(name);
                            if let Ok(out) = run_qpdf_owned(&[
                                format!("--show-attachment={key}"),
                                in_s.to_string(),
                            ]) {
                                att.insert("size", Json::usize(out.stdout.len()));
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(json_obj! {
        "attachments" => Json::arr(attachments),
    })
}

/// Embed a file attachment inside the PDF using `qpdf --add-attachment`.
pub fn add_attachment(pdf: &[u8], name: &str, bytes: &[u8]) -> AppResult<Vec<u8>> {
    if !has_bin("qpdf") {
        return Err(AppError::backend("qpdf is required to add attachments"));
    }
    let clean = safe_filename(name, "attachment.bin");
    let tmp = TempDir::new("rusty-att-add")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let att_p = write_tmp(&tmp, &clean, bytes)?;
    let out_p = tmp.join("out.pdf");
    let args = [
        path_str(&in_p)?.to_string(),
        "--add-attachment".to_string(),
        path_str(&att_p)?.to_string(),
        format!("--filename={clean}"),
        format!("--key={clean}"),
        "--replace".to_string(),
        "--".to_string(),
        path_str(&out_p)?.to_string(),
    ];
    run_qpdf_owned(&args)?;
    Ok(fs::read(&out_p)?)
}

/// Remove an embedded file attachment by filename or key using `qpdf --remove-attachment`.
pub fn remove_attachment(pdf: &[u8], name: &str) -> AppResult<Vec<u8>> {
    if !has_bin("qpdf") {
        return Err(AppError::backend("qpdf is required to remove attachments"));
    }
    let keys = qpdf_attachment_keys(pdf);
    let target_key = keys
        .iter()
        .find(|k| k.as_str() == name || k.ends_with(name))
        .cloned()
        .unwrap_or_else(|| name.to_string());
    let tmp = TempDir::new("rusty-att-rm")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");
    let args = [
        path_str(&in_p)?.to_string(),
        format!("--remove-attachment={target_key}"),
        path_str(&out_p)?.to_string(),
    ];
    run_qpdf_owned(&args)?;
    Ok(fs::read(&out_p)?)
}

/// Extract an embedded file attachment's raw bytes via `pdfdetach`.
pub fn get_attachment(pdf: &[u8], name: &str) -> AppResult<Vec<u8>> {
    if !has_bin("pdfdetach") {
        return Err(AppError::backend("pdfdetach is required to extract attachments"));
    }
    let tmp = TempDir::new("rusty-att-get")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("extracted.bin");
    let res = run_cmd(
        "pdfdetach",
        &["-savefile", name, "-o", path_str(&out_p)?, path_str(&in_p)?],
    );
    if res.is_ok() && out_p.exists() {
        return Ok(fs::read(&out_p)?);
    }
    // Fallback: match by index from -list.
    let list_out = run_cmd("pdfdetach", &["-list", path_str(&in_p)?])?;
    for line in String::from_utf8_lossy(&list_out.stdout).lines() {
        if let Some((idx_s, rest)) = line.trim().split_once(':') {
            if rest.trim().starts_with(name) {
                run_cmd(
                    "pdfdetach",
                    &["-save", idx_s.trim(), "-o", path_str(&out_p)?, path_str(&in_p)?],
                )?;
                return Ok(fs::read(&out_p)?);
            }
        }
    }
    Err(AppError::not_found(format!("attachment `{name}` not found")))
}

// ---------------------------------------------------------------------------
// Size X-Ray & Prepress Checks
// ---------------------------------------------------------------------------

/// Compute byte-level structural breakdown via pure-Rust `PdfDocument::byte_breakdown`.
pub fn size_xray(pdf: &[u8]) -> AppResult<Json> {
    let doc = parse_pdf_full(pdf)?;
    Ok(doc.byte_breakdown(pdf.len()))
}

/// Run print/archival prepress health checks.
pub fn prepress_check(pdf: &[u8]) -> AppResult<Json> {
    let flags = pdfinfo_flags(pdf);
    let pdf_version = flags.get_str("PDF version").unwrap_or("1.7").to_string();
    let linearized = flags
        .get_str("Optimized")
        .map(|s| s.starts_with("yes"))
        .unwrap_or(false);
    let tagged = flags
        .get_str("Tagged")
        .map(|s| s.starts_with("yes"))
        .unwrap_or(false);
    let encrypted = flags
        .get_str("Encrypted")
        .map(|s| s.starts_with("yes"))
        .unwrap_or(false);

    let sizes = pdf_page_sizes(pdf).unwrap_or_default();
    let page_count = sizes.len();
    let mixed_sizes = sizes.windows(2).any(|w| {
        (w[0].0 - w[1].0).abs() > 2.0 || (w[0].1 - w[1].1).abs() > 2.0
    });

    let fonts = extract_fonts(pdf)
        .ok()
        .and_then(|j| j.get_arr("fonts").cloned())
        .unwrap_or_default();
    let unembedded: Vec<String> = fonts
        .iter()
        .filter(|f| f.get_bool("embedded") == Some(false))
        .filter_map(|f| f.get_str("name").map(|s| s.to_string()))
        .collect();

    let imgs = extract_images_info(pdf)
        .ok()
        .and_then(|j| j.get_arr("images").cloned())
        .unwrap_or_default();
    let low_dpi_count = imgs
        .iter()
        .filter(|im| {
            let ppi = im.get_usize("ppi").unwrap_or(0);
            ppi > 0 && ppi < 150
        })
        .count();

    let audit = forensic_audit(pdf).ok();
    let has_js = audit
        .as_ref()
        .and_then(|a| a.get_bool("hasJavaScript"))
        .unwrap_or(false);
    let annots = audit
        .as_ref()
        .and_then(|a| a.get_usize("annotationCount"))
        .unwrap_or(0);

    let mut checks = Vec::new();
    checks.push(check_item(
        if unembedded.is_empty() { "pass" } else { "warn" },
        "Font embedding",
        if unembedded.is_empty() {
            format!("All {} font(s) are embedded or standard PDF base fonts.", fonts.len())
        } else {
            format!("{} unembedded font(s): {}", unembedded.len(), unembedded.join(", "))
        },
    ));
    checks.push(check_item(
        if low_dpi_count == 0 { "pass" } else { "warn" },
        "Image resolution (>= 150 PPI)",
        if low_dpi_count == 0 {
            format!("{} image(s) inspected; no low-DPI raster warnings.", imgs.len())
        } else {
            format!("{low_dpi_count} image(s) below 150 PPI may look soft when printed.")
        },
    ));
    checks.push(check_item(
        if !mixed_sizes { "pass" } else { "warn" },
        "Page box uniformity",
        if !mixed_sizes {
            format!("All {page_count} page(s) share consistent dimensions.")
        } else {
            "Document mixes multiple page dimensions.".to_string()
        },
    ));
    checks.push(check_item(
        if linearized { "pass" } else { "warn" },
        "Fast Web View (linearization)",
        if linearized {
            "PDF is linearized for incremental streaming.".to_string()
        } else {
            "Not linearized. Run Linearize for faster web viewing.".to_string()
        },
    ));
    checks.push(check_item(
        if tagged { "pass" } else { "warn" },
        "Accessibility tagging",
        if tagged {
            "Logical structure tags detected.".to_string()
        } else {
            "No structure tags found (not PDF/UA tagged).".to_string()
        },
    ));
    checks.push(check_item(
        if !encrypted { "pass" } else { "warn" },
        "Encryption status",
        if !encrypted {
            "Unencrypted and ready for print/archival pipelines.".to_string()
        } else {
            "Encrypted PDF cannot be archived directly as PDF/A.".to_string()
        },
    ));
    checks.push(check_item(
        if !has_js { "pass" } else { "fail" },
        "Active content / JavaScript",
        if !has_js {
            "No embedded JavaScript actions detected.".to_string()
        } else {
            "JavaScript present — forbidden in PDF/A and risky for archival.".to_string()
        },
    ));
    checks.push(check_item(
        if annots == 0 { "pass" } else { "warn" },
        "Interactive annotations",
        if annots == 0 {
            "No floating annotations remain.".to_string()
        } else {
            format!("{annots} annotation(s) present. Consider flattening before press.")
        },
    ));

    Ok(json_obj! {
        "pdfVersion" => Json::s(pdf_version),
        "linearized" => Json::b(linearized),
        "tagged" => Json::b(tagged),
        "encrypted" => Json::b(encrypted),
        "pageCount" => Json::usize(page_count),
        "mixedSizes" => Json::b(mixed_sizes),
        "checks" => Json::arr(checks),
    })
}

fn check_item(status: &str, title: &str, detail: String) -> Json {
    json_obj! {
        "status" => Json::s(status),
        "title" => Json::s(title),
        "detail" => Json::s(detail),
    }
}

// ---------------------------------------------------------------------------
// AcroForm Fields
// ---------------------------------------------------------------------------

/// List interactive AcroForm fields with types, values, options, and page numbers.
pub fn list_forms(pdf: &[u8]) -> AppResult<Json> {
    let doc = parse_pdf_full(pdf)?;
    let page_ids = collect_page_ids(&doc);
    let page_map: BTreeMap<u32, usize> = page_ids
        .iter()
        .enumerate()
        .map(|(i, &id)| (id, i + 1))
        .collect();

    let mut fields = Vec::new();
    if let Some(PdfObj::Ref(root_id, _)) = doc.trailer.get("Root") {
        if let Some((_, PdfObj::Dict(cat))) = doc.objects.get(root_id) {
            if let Some(af_obj) = cat.get("AcroForm") {
                if let PdfObj::Dict(af) = resolve_obj(&doc, af_obj) {
                    if let Some(PdfObj::Arr(farr)) = af.get("Fields").map(|o| resolve_obj(&doc, o)) {
                        for f in farr {
                            walk_form_field(&doc, f, "", "", &page_map, &mut fields);
                        }
                    }
                }
            }
        }
    }
    Ok(json_obj! {
        "fields" => Json::arr(fields),
    })
}

fn walk_form_field(
    doc: &PdfDocument,
    obj: &PdfObj,
    parent_name: &str,
    inherited_ft: &str,
    page_map: &BTreeMap<u32, usize>,
    out: &mut Vec<Json>,
) {
    let PdfObj::Dict(d) = resolve_obj(doc, obj) else {
        return;
    };
    let leaf = d
        .get("T")
        .map(|o| resolve_obj(doc, o))
        .and_then(|o| match o {
            PdfObj::Str(b) => Some(decode_pdf_text_string(b)),
            _ => None,
        })
        .unwrap_or_default();
    let full_name = if parent_name.is_empty() {
        leaf
    } else if leaf.is_empty() {
        parent_name.to_string()
    } else {
        format!("{parent_name}.{leaf}")
    };
    let ft = d
        .get("FT")
        .map(|o| resolve_obj(doc, o))
        .and_then(|o| match o {
            PdfObj::Name(n) => Some(n.as_str()),
            _ => None,
        })
        .unwrap_or(inherited_ft);

    if let Some(PdfObj::Arr(kids)) = d.get("Kids").map(|o| resolve_obj(doc, o)) {
        // Recurse if kids are child named fields; otherwise treat as widget instances of this field.
        let has_named_kid = kids.iter().any(|k| {
            matches!(resolve_obj(doc, k), PdfObj::Dict(kd) if kd.contains_key("T"))
        });
        if has_named_kid {
            for k in kids {
                walk_form_field(doc, k, &full_name, ft, page_map, out);
            }
            return;
        }
    }

    if full_name.is_empty() {
        return;
    }
    let val = form_val_string(doc, d.get("V"));
    let def_val = form_val_string(doc, d.get("DV"));
    let opts: Vec<Json> = d
        .get("Opt")
        .map(|o| resolve_obj(doc, o))
        .and_then(|o| match o {
            PdfObj::Arr(a) => Some(
                a.iter()
                    .filter_map(|it| match resolve_obj(doc, it) {
                        PdfObj::Str(b) => Some(Json::s(decode_pdf_text_string(b))),
                        PdfObj::Arr(pair) if !pair.is_empty() => match resolve_obj(doc, &pair[0]) {
                            PdfObj::Str(b) => Some(Json::s(decode_pdf_text_string(b))),
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default();

    let page = d
        .get("P")
        .and_then(|p| match p {
            PdfObj::Ref(pid, _) => page_map.get(pid).copied(),
            _ => None,
        })
        .unwrap_or(1);

    let ftype = match ft {
        "Tx" => "text",
        "Btn" => "button",
        "Ch" => "choice",
        "Sig" => "signature",
        other => other,
    };

    out.push(json_obj! {
        "name" => Json::s(full_name),
        "type" => Json::s(ftype),
        "value" => Json::s(val),
        "defaultValue" => Json::s(def_val),
        "options" => Json::arr(opts),
        "page" => Json::usize(page),
    });
}

fn form_val_string(doc: &PdfDocument, v: Option<&PdfObj>) -> String {
    let Some(obj) = v else { return String::new() };
    match resolve_obj(doc, obj) {
        PdfObj::Str(b) => decode_pdf_text_string(b),
        PdfObj::Name(n) => n.clone(),
        _ => String::new(),
    }
}

/// Fill AcroForm field values and optionally flatten appearances into static content.
pub fn fill_forms(
    pdf: &[u8],
    values: &BTreeMap<String, String>,
    flatten: bool,
) -> AppResult<Vec<u8>> {
    let mut doc = parse_pdf_full(pdf)?;
    let mut field_ids: Vec<(u32, String, String)> = Vec::new();
    let mut acroform_id: Option<u32> = None;

    if let Some(PdfObj::Ref(root_id, _)) = doc.trailer.get("Root") {
        if let Some((_, PdfObj::Dict(cat))) = doc.objects.get(root_id) {
            if let Some(PdfObj::Ref(afid, _)) = cat.get("AcroForm") {
                acroform_id = Some(*afid);
                if let Some((_, PdfObj::Dict(af))) = doc.objects.get(afid) {
                    if let Some(PdfObj::Arr(farr)) = af.get("Fields").map(|o| resolve_obj(&doc, o)) {
                        for f in farr {
                            collect_form_ids(&doc, f, "", "", &mut field_ids);
                        }
                    }
                }
            }
        }
    }

    let mut updated = 0usize;
    for (fid, full_name, ft) in field_ids {
        let leaf = full_name.rsplit('.').next().unwrap_or(&full_name);
        let Some(new_val) = values.get(&full_name).or_else(|| values.get(leaf)) else {
            continue;
        };
        if let Some((_, PdfObj::Dict(d))) = doc.objects.get_mut(&fid) {
            if ft == "Btn" {
                let lower = new_val.trim().to_ascii_lowercase();
                let name = if matches!(lower.as_str(), "1" | "true" | "yes" | "on" | "checked") {
                    "Yes"
                } else {
                    "Off"
                };
                d.insert("V".to_string(), PdfObj::Name(name.to_string()));
                d.insert("AS".to_string(), PdfObj::Name(name.to_string()));
            } else {
                d.insert("V".to_string(), PdfObj::Str(new_val.as_bytes().to_vec()));
            }
            // Drop stale appearance stream so viewers regenerate from updated /V.
            d.remove("AP");
            updated += 1;
        }
    }

    if updated > 0 {
        if let Some(afid) = acroform_id {
            if let Some((_, PdfObj::Dict(af))) = doc.objects.get_mut(&afid) {
                af.insert("NeedAppearances".to_string(), PdfObj::Bool(true));
            }
        }
    }

    let raw = doc.serialize();
    let saved = qpdf_recompress(&raw).unwrap_or(raw);
    if flatten {
        flatten_pdf(&saved)
    } else {
        Ok(saved)
    }
}

fn collect_form_ids(
    doc: &PdfDocument,
    obj: &PdfObj,
    parent_name: &str,
    inherited_ft: &str,
    out: &mut Vec<(u32, String, String)>,
) {
    let Some(id) = (match obj {
        PdfObj::Ref(id, _) => Some(*id),
        _ => None,
    }) else {
        return;
    };
    let Some((_, PdfObj::Dict(d))) = doc.objects.get(&id) else {
        return;
    };
    let leaf = d
        .get("T")
        .map(|o| resolve_obj(doc, o))
        .and_then(|o| match o {
            PdfObj::Str(b) => Some(decode_pdf_text_string(b)),
            _ => None,
        })
        .unwrap_or_default();
    let full = if parent_name.is_empty() {
        leaf
    } else if leaf.is_empty() {
        parent_name.to_string()
    } else {
        format!("{parent_name}.{leaf}")
    };
    let ft = d
        .get("FT")
        .map(|o| resolve_obj(doc, o))
        .and_then(|o| match o {
            PdfObj::Name(n) => Some(n.as_str()),
            _ => None,
        })
        .unwrap_or(inherited_ft);

    if let Some(PdfObj::Arr(kids)) = d.get("Kids").map(|o| resolve_obj(doc, o)) {
        let has_named = kids
            .iter()
            .any(|k| matches!(resolve_obj(doc, k), PdfObj::Dict(kd) if kd.contains_key("T")));
        if has_named {
            for k in kids {
                collect_form_ids(doc, k, &full, ft, out);
            }
            return;
        }
    }
    if !full.is_empty() {
        out.push((id, full, ft.to_string()));
    }
}

// ---------------------------------------------------------------------------
// Optimize, Flatten, Linearize, Repair, PDF/A
// ---------------------------------------------------------------------------

/// Flatten interactive annotations and form fields into static page graphics.
pub fn flatten_pdf(pdf: &[u8]) -> AppResult<Vec<u8>> {
    let tmp = TempDir::new("rusty-flat")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");

    // Check if form fields have NeedAppearances set; gs pdfwrite renders appearances cleanly.
    let needs_ap = pdf.windows(16).any(|w| w == b"/NeedAppearances");
    if needs_ap && has_bin("gs") {
        let args = [
            "-q".to_string(),
            "-dNOPAUSE".to_string(),
            "-dBATCH".to_string(),
            "-dSAFER".to_string(),
            "-sDEVICE=pdfwrite".to_string(),
            "-dCompatibilityLevel=1.7".to_string(),
            format!("-sOutputFile={}", path_str(&out_p)?),
            path_str(&in_p)?.to_string(),
        ];
        if run_cmd_owned("gs", &args).is_ok() && out_p.exists() {
            return Ok(fs::read(&out_p)?);
        }
    }

    if has_bin("qpdf") {
        let args = [
            "--flatten-annotations=all".to_string(),
            path_str(&in_p)?.to_string(),
            path_str(&out_p)?.to_string(),
        ];
        if run_qpdf_owned(&args).is_ok() && out_p.exists() {
            return Ok(fs::read(&out_p)?);
        }
    }

    if has_bin("gs") {
        let args = [
            "-q".to_string(),
            "-dNOPAUSE".to_string(),
            "-dBATCH".to_string(),
            "-dSAFER".to_string(),
            "-sDEVICE=pdfwrite".to_string(),
            "-dCompatibilityLevel=1.7".to_string(),
            format!("-sOutputFile={}", path_str(&out_p)?),
            path_str(&in_p)?.to_string(),
        ];
        run_cmd_owned("gs", &args)?;
        return Ok(fs::read(&out_p)?);
    }

    Err(AppError::backend("qpdf or Ghostscript is required to flatten PDF"))
}

/// Compress PDF using `"turbo"` (pure-Rust parallel), `"lossless"`, `"balanced"`/`"ebook"`, `"small"`/`"screen"`, or `"print"`/`"printer"`.
pub fn compress_pdf(pdf: &[u8], preset: &str) -> AppResult<Vec<u8>> {
    let p = if preset.trim().is_empty() { "lossless" } else { preset };
    Ok(crate::ops::compress::compress_with_report(pdf, p, true, false)?.bytes)
}

/// Linearize PDF for Fast Web View via `qpdf --linearize`.
pub fn linearize_pdf(pdf: &[u8]) -> AppResult<Vec<u8>> {
    if !has_bin("qpdf") {
        return Err(AppError::backend("qpdf is required to linearize PDFs"));
    }
    let tmp = TempDir::new("rusty-lin")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");
    run_qpdf_owned(&[
        "--linearize".to_string(),
        path_str(&in_p)?.to_string(),
        path_str(&out_p)?.to_string(),
    ])?;
    Ok(fs::read(&out_p)?)
}

/// Repair damaged xref tables or malformed object syntax via `qpdf` (fallback `gs`).
pub fn repair_pdf(pdf: &[u8]) -> AppResult<Vec<u8>> {
    let tmp = TempDir::new("rusty-repair")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");

    if has_bin("qpdf") {
        let args = [
            "--warning-exit-0".to_string(),
            "--object-streams=generate".to_string(),
            path_str(&in_p)?.to_string(),
            path_str(&out_p)?.to_string(),
        ];
        if run_qpdf_owned(&args).is_ok() && out_p.exists() {
            return Ok(fs::read(&out_p)?);
        }
    }
    if has_bin("gs") {
        let args = [
            "-q".to_string(),
            "-dNOPAUSE".to_string(),
            "-dBATCH".to_string(),
            "-dSAFER".to_string(),
            "-sDEVICE=pdfwrite".to_string(),
            "-dCompatibilityLevel=1.7".to_string(),
            format!("-sOutputFile={}", path_str(&out_p)?),
            path_str(&in_p)?.to_string(),
        ];
        run_cmd_owned("gs", &args)?;
        return Ok(fs::read(&out_p)?);
    }
    Err(AppError::backend("qpdf or Ghostscript is required to repair PDF"))
}

/// Convert PDF to archival PDF/A-2 using Ghostscript.
pub fn convert_pdfa(pdf: &[u8]) -> AppResult<Vec<u8>> {
    if !has_bin("gs") {
        return Err(AppError::backend("Ghostscript (`gs`) is required for PDF/A conversion"));
    }
    let tmp = TempDir::new("rusty-pdfa")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");
    let args = [
        "-q".to_string(),
        "-dPDFA=2".to_string(),
        "-dBATCH".to_string(),
        "-dNOPAUSE".to_string(),
        "-dSAFER".to_string(),
        "-sColorConversionStrategy=RGB".to_string(),
        "-sProcessColorModel=DeviceRGB".to_string(),
        "-sDEVICE=pdfwrite".to_string(),
        "-dPDFACompatibilityPolicy=1".to_string(),
        format!("-sOutputFile={}", path_str(&out_p)?),
        path_str(&in_p)?.to_string(),
    ];
    run_cmd_owned("gs", &args)?;
    Ok(fs::read(&out_p)?)
}

// ---------------------------------------------------------------------------
// Developer X-Ray Mode
// ---------------------------------------------------------------------------

/// Return structured summary of low-level PDF objects for X-Ray inspection.
pub fn xray_objects(pdf: &[u8], limit: usize, filter: &str) -> AppResult<Json> {
    let doc = parse_pdf_full(pdf)?;
    Ok(doc.objects_summary_json(limit.clamp(1, 5000), filter))
}

/// Return raw dictionary, decoded stream, parsed content-stream ops, and hex preview for object `id`.
pub fn xray_object_detail(pdf: &[u8], id: u32) -> AppResult<Json> {
    let doc = parse_pdf_full(pdf)?;
    doc.object_detail_json(id)
}

/// Live-patch a dictionary key on PDF object `id` in pure Rust (with qpdf rewrite if available).
pub fn xray_patch(pdf: &[u8], id: u32, key: &str, raw_value: &str) -> AppResult<Vec<u8>> {
    let mut doc = parse_pdf_full(pdf)?;
    doc.patch_dict_key(id, key, raw_value)?;
    let raw = doc.serialize();
    Ok(raw)
}

/// Run `qpdf --json` and truncate safely at a UTF-8 character boundary if larger than `max_bytes`.
pub fn qpdf_json(pdf: &[u8], max_bytes: usize) -> AppResult<String> {
    if !has_bin("qpdf") {
        return Err(AppError::backend("qpdf is required for qpdf JSON dump"));
    }
    let tmp = TempDir::new("rusty-qjson")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out = run_qpdf_owned(&["--json".to_string(), path_str(&in_p)?.to_string()])?;
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    let limit = max_bytes.max(1024);
    if s.len() > limit {
        let mut cut = limit;
        while cut > 0 && !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("\n… [truncated]");
    }
    Ok(s)
}

#[allow(dead_code)]
fn _keep_inspect_imports_used() {
    let _ = (count_annotations, escape_pdf_string);
}
