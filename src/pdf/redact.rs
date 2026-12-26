// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Pure-Rust verifiable structural PDF redaction engine.
//!
//! Zero filesystem and zero subprocess dependencies: operates strictly on byte slices so the
//! exact same implementation compiles for native CLI, desktop studio, and `wasm32-unknown-unknown`
//! Web Workers.
//!
//! Pipeline:
//! 1. Parse PDF into `PdfDocument` (classic xref, xref streams, and `/ObjStm`).
//! 2. Resolve page `page` (1-indexed), page dimensions (`/CropBox` or `/MediaBox`), and all
//!    content streams attached to the page.
//! 3. Track graphics/text state (`q`/`Q`/`cm`/`BT`/`ET`/`Tm`/`Td`/`TD`/`T*`/`TL`/`Tf`/`Tc`/`Tw`/`Tz`/`Tr`)
//!    across each decoded content stream and **permanently delete** intersecting:
//!    - text operators (`Tj`, `TJ` fragment-by-fragment, `'`, `"`), including invisible `3 Tr` text layers,
//!    - painted path/graphics constructions (`m`, `l`, `c`, `v`, `y`, `h`, `re` + paint op),
//!    - XObject image / Form `Do` invocations (also pruning unreferenced `/Resources /XObject` entries).
//! 4. Only *after* underlying data is removed, append a flat opaque redaction rectangle (and
//!    optional label) and recompress the stream with pure-Rust RFC 1950 `zlib_compress`.
//! 5. Remove overlapping `/Annots` entries, linked `/AcroForm /Fields` widgets, and matching or
//!    requested document metadata (`/Info` and catalog `/Metadata` XMP).
//! 6. Run full reachability garbage collection from trailer `/Root` (+ `/Info` if retained) and
//!    serialize a brand-new single-revision compact PDF (`incremental_revisions == 1`).
//! 7. `verify_redaction` re-parses the output bytes from scratch and verifies zero target strings
//!    remain in extracted page text, intersecting rect text, metadata, remaining annotations/fields,
//!    all decompressed streams across the document, or raw PDF bytes.

use std::collections::{BTreeMap, HashSet, VecDeque};

use crate::json_obj;
use crate::pdf::content::{tok_num, tokenize_instructions, Instr, TokKind};
use crate::pdf::flate::zlib_compress;
use crate::pdf::parser::PdfDocument;
use crate::pdf::types::{decode_pdf_text_bytes, escape_pdf_string, format_pdf_real, PdfObj};
pub use crate::pdf::verify::{verify_redaction, VerificationReport};
use crate::util::{AppError, AppResult, Json};

/// Axis-aligned redaction rectangle in PDF user-space points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RedactRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RedactRect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        let (rx, rw) = if width >= 0.0 {
            (x, width)
        } else {
            (x + width, -width)
        };
        let (ry, rh) = if height >= 0.0 {
            (y, height)
        } else {
            (y + height, -height)
        };
        Self {
            x: rx,
            y: ry,
            width: rw,
            height: rh,
        }
    }

    /// Parse `x,y,w,h` string into a normalized `RedactRect`.
    pub fn parse(spec: &str) -> AppResult<Self> {
        let parts: Vec<&str> = spec
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() != 4 {
            return Err(AppError::invalid(
                "redaction rect must have 4 comma-separated numbers: x,y,w,h",
            ));
        }
        let nums: Result<Vec<f64>, _> = parts.iter().map(|s| s.parse::<f64>()).collect();
        let nums = nums.map_err(|_| AppError::invalid("invalid number in --rect x,y,w,h"))?;
        if nums[2].abs() < 0.01 || nums[3].abs() < 0.01 {
            return Err(AppError::invalid("redaction rect width and height must be > 0"));
        }
        Ok(Self::new(nums[0], nums[1], nums[2], nums[3]))
    }

    pub fn x0(&self) -> f64 {
        self.x
    }
    pub fn y0(&self) -> f64 {
        self.y
    }
    pub fn x1(&self) -> f64 {
        self.x + self.width
    }
    pub fn y1(&self) -> f64 {
        self.y + self.height
    }

    pub fn intersects_box(&self, bx0: f64, by0: f64, bx1: f64, by1: f64) -> bool {
        let nx0 = bx0.min(bx1);
        let nx1 = bx0.max(bx1);
        let ny0 = by0.min(by1);
        let ny1 = by0.max(by1);
        nx0 < self.x1() && nx1 > self.x0() && ny0 < self.y1() && ny1 > self.y0()
    }

    pub fn to_json(&self) -> Json {
        json_obj! {
            "x" => Json::n(self.x),
            "y" => Json::n(self.y),
            "width" => Json::n(self.width),
            "height" => Json::n(self.height),
        }
    }
}

/// Options controlling structural redaction behavior.
#[derive(Debug, Clone)]
pub struct RedactOptions {
    pub fill_rgb: (f64, f64, f64),
    pub label: Option<String>,
    pub strip_metadata: bool,
    pub top_left_origin: bool,
}

impl Default for RedactOptions {
    fn default() -> Self {
        Self {
            fill_rgb: (0.0, 0.0, 0.0),
            label: None,
            strip_metadata: true,
            top_left_origin: false,
        }
    }
}

/// Counts and removed text tokens from a structural redaction pass.
#[derive(Debug, Clone, Default)]
pub struct StructuralRedactStats {
    pub page: usize,
    pub stripped_text_ops: usize,
    pub stripped_graphics_ops: usize,
    pub stripped_image_ops: usize,
    pub stripped_annots: usize,
    pub stripped_fields: usize,
    pub stripped_metadata: usize,
    pub gc_removed_objects: usize,
    pub removed_strings: Vec<String>,
}

impl StructuralRedactStats {
    pub fn to_json(&self) -> Json {
        json_obj! {
            "page" => Json::usize(self.page),
            "strippedTextOps" => Json::usize(self.stripped_text_ops),
            "strippedGraphicsOps" => Json::usize(self.stripped_graphics_ops),
            "strippedImageOps" => Json::usize(self.stripped_image_ops),
            "strippedAnnots" => Json::usize(self.stripped_annots),
            "strippedFields" => Json::usize(self.stripped_fields),
            "strippedMetadata" => Json::usize(self.stripped_metadata),
            "gcRemovedObjects" => Json::usize(self.gc_removed_objects),
            "removedStrings" => Json::arr(self.removed_strings.iter().map(|s| Json::s(s.clone())).collect()),
        }
    }
}

/// Complete output of `redact_region_verified`.
#[derive(Debug, Clone)]
pub struct StructuralRedactResult {
    pub bytes: Vec<u8>,
    pub stats: StructuralRedactStats,
    pub verification: Option<VerificationReport>,
}

impl StructuralRedactResult {
    pub fn to_json_without_bytes(&self) -> Json {
        let mut out = json_obj! {
            "size" => Json::usize(self.bytes.len()),
            "stats" => self.stats.to_json(),
        };
        if let Some(ref v) = self.verification {
            out.insert("verification", v.to_json());
        }
        out
    }
}

/// Execute structural redaction on a single 1-indexed page and rectangle (pure Rust, in-memory).
pub fn redact_region(
    pdf_bytes: &[u8],
    page: usize,
    rect: RedactRect,
    opts: &RedactOptions,
) -> AppResult<StructuralRedactResult> {
    if page == 0 {
        return Err(AppError::invalid("page number must be >= 1"));
    }

    let mut doc = PdfDocument::parse(pdf_bytes)?;
    if doc.trailer.contains_key("Encrypt") {
        return Err(AppError::invalid(
            "cannot structurally redact an encrypted PDF without decrypting first",
        ));
    }

    let page_ids = doc.ordered_page_ids();
    let Some(&page_id) = page_ids.get(page - 1) else {
        return Err(AppError::not_found(format!(
            "page {page} out of range (document has {} page(s))",
            page_ids.len()
        )));
    };

    let (page_w, page_h) = page_box_size(&doc, page_id).unwrap_or((612.0, 792.0));
    let _ = page_w;
    let target = if opts.top_left_origin {
        RedactRect::new(rect.x, page_h - (rect.y + rect.height), rect.width, rect.height)
    } else {
        rect
    };

    let mut stats = StructuralRedactStats {
        page,
        ..Default::default()
    };

    // 1. Resolve all content stream IDs for this page.
    let content_ids = page_content_ids(&doc, page_id);
    if content_ids.is_empty() {
        return Err(AppError::invalid(format!("page {page} has no content stream")));
    }

    let mut surviving_xobjects: HashSet<String> = HashSet::new();

    for (idx, &cid) in content_ids.iter().enumerate() {
        let Some((_, obj)) = doc.objects.get(&cid) else {
            continue;
        };
        let Some(decoded) = doc.decode_stream(obj) else {
            continue;
        };
        let is_last = idx + 1 == content_ids.len();
        let (mut cleaned, st, kept_xobjs) = strip_content_stream(&decoded, target);
        stats.stripped_text_ops += st.stripped_text_ops;
        stats.stripped_graphics_ops += st.stripped_graphics_ops;
        stats.stripped_image_ops += st.stripped_image_ops;
        for s in st.removed_strings {
            if !stats.removed_strings.contains(&s) {
                stats.removed_strings.push(s);
            }
        }
        surviving_xobjects.extend(kept_xobjs);

        // Append opaque redaction rectangle ONLY AFTER underlying content is deleted.
        if is_last {
            append_opaque_box(&mut cleaned, target, opts);
        }

        let compressed = zlib_compress(&cleaned);
        if let Some((_, PdfObj::Stream { dict, data })) = doc.objects.get_mut(&cid) {
            dict.remove("DecodeParms");
            dict.insert("Filter".to_string(), PdfObj::Name("FlateDecode".to_string()));
            dict.insert("Length".to_string(), PdfObj::Int(compressed.len() as i64));
            *data = compressed;
        }
    }

    // 2. Also inspect referenced Form XObjects if an image/form wasn't completely dropped.
    if stats.stripped_image_ops > 0 {
        prune_unused_page_xobjects(&mut doc, page_id, &surviving_xobjects);
    }

    // 3. Remove overlapping annotations and linked AcroForm widgets.
    let removed_annot_ids = remove_overlapping_annots(&mut doc, page_id, target, &mut stats.removed_strings);
    stats.stripped_annots = removed_annot_ids.len();
    if !removed_annot_ids.is_empty() {
        stats.stripped_fields = remove_acroform_widgets(&mut doc, &removed_annot_ids);
    }

    // 4. Strip metadata (XMP stream and matching/all /Info entries) so hidden copies cannot leak.
    if opts.strip_metadata {
        stats.stripped_metadata = strip_metadata(&mut doc, &stats.removed_strings);
    }

    // 5. Garbage-collect all unreachable objects (annotations, widgets, images, XMP, orphans).
    stats.gc_removed_objects = gc_unreachable_objects(&mut doc);

    // 6. Rewrite into a fresh compact single-revision PDF (no incremental updates left behind).
    let bytes = doc.serialize();

    Ok(StructuralRedactResult {
        bytes,
        stats,
        verification: None,
    })
}

/// Execute structural redaction and immediately run `verify_redaction`.
pub fn redact_region_verified(
    pdf_bytes: &[u8],
    page: usize,
    rect: RedactRect,
    opts: &RedactOptions,
    extra_target_strings: &[String],
) -> AppResult<StructuralRedactResult> {
    let mut res = redact_region(pdf_bytes, page, rect, opts)?;
    let (page_w, page_h) = PdfDocument::parse(&res.bytes)
        .ok()
        .and_then(|d| {
            let pid = d.ordered_page_ids().get(page.saturating_sub(1)).copied()?;
            page_box_size(&d, pid)
        })
        .unwrap_or((612.0, 792.0));
    let _ = page_w;
    let pdf_rect = if opts.top_left_origin {
        RedactRect::new(rect.x, page_h - (rect.y + rect.height), rect.width, rect.height)
    } else {
        rect
    };

    let mut targets: Vec<String> = Vec::new();
    for s in res.stats.removed_strings.iter().chain(extra_target_strings.iter()) {
        let t = s.trim();
        if t.len() >= 2 && !targets.iter().any(|x| x == t) {
            targets.push(t.to_string());
        }
    }

    let report = verify_redaction(&res.bytes, page, pdf_rect, &targets)?;
    res.verification = Some(report);
    Ok(res)
}

/// Verify that target strings are completely unrecoverable from extracted page text,
/// intersecting rect text, metadata, remaining annotations, decompressed streams, and raw bytes.
// ---------------------------------------------------------------------------
// Graphics & Text State Matrix Helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct GState {
    ctm: [f64; 6],
    leading: f64,
    font_size: f64,
    h_scale: f64,
    char_space: f64,
    word_space: f64,
    rise: f64,
    render_mode: i64,
}

impl Default for GState {
    fn default() -> Self {
        Self {
            ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            leading: 0.0,
            font_size: 12.0,
            h_scale: 100.0,
            char_space: 0.0,
            word_space: 0.0,
            rise: 0.0,
            render_mode: 0,
        }
    }
}

/// Matrix multiply (row-vector convention matching PDF: `a * b` applies `a` then `b`).
fn mat_mul(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn transform_pt(m: [f64; 6], x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn transformed_rect_bbox(m: [f64; 6], x0: f64, y0: f64, x1: f64, y1: f64) -> (f64, f64, f64, f64) {
    let pts = [
        transform_pt(m, x0, y0),
        transform_pt(m, x1, y0),
        transform_pt(m, x1, y1),
        transform_pt(m, x0, y1),
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (px, py) in pts {
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px);
        max_y = max_y.max(py);
    }
    (min_x, min_y, max_x, max_y)
}

fn estimate_text_advance(text: &str, gs: &GState) -> f64 {
    let th = gs.h_scale / 100.0;
    let mut adv = 0.0;
    for ch in text.chars() {
        let glyph_w = match ch {
            'i' | 'l' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' => 0.28,
            'I' | 'f' | 'j' | 'r' | 't' => 0.34,
            ' ' => 0.28,
            'm' | 'w' | 'M' | 'W' => 0.80,
            'A'..='Z' => 0.65,
            _ => 0.54,
        };
        let mut step = glyph_w * gs.font_size + gs.char_space;
        if ch == ' ' {
            step += gs.word_space;
        }
        adv += step * th;
    }
    adv
}

fn text_bbox(tm: [f64; 6], gs: &GState, text: &str) -> (f64, f64, f64, f64, f64) {
    let adv = estimate_text_advance(text, gs);
    let trm = mat_mul(tm, gs.ctm);
    let y0 = gs.rise - gs.font_size * 0.22;
    let y1 = gs.rise + gs.font_size * 0.90;
    let (bx0, by0, bx1, by1) = transformed_rect_bbox(trm, 0.0, y0, adv.max(gs.font_size * 0.3), y1);
    (bx0, by0, bx1, by1, adv)
}

fn instr_raw_slice(src: &[u8], ins: &Instr) -> Vec<u8> {
    let start = ins
        .args
        .first()
        .map(|a| a.start)
        .unwrap_or(ins.op_start);
    let end = ins.op_end.min(src.len());
    src[start.min(end)..end].to_vec()
}

fn append_bytes_line(out: &mut Vec<u8>, bytes: &[u8]) {
    if !out.is_empty() && !matches!(out.last(), Some(b'\n' | b' ')) {
        out.push(b'\n');
    }
    out.extend_from_slice(bytes);
    out.push(b'\n');
}

fn strip_content_stream(
    src: &[u8],
    target: RedactRect,
) -> (Vec<u8>, StructuralRedactStats, HashSet<String>) {
    let instrs = tokenize_instructions(src);
    let mut out = Vec::with_capacity(src.len());
    let mut stats = StructuralRedactStats::default();
    let mut kept_xobjects: HashSet<String> = HashSet::new();

    let mut stack: Vec<GState> = Vec::new();
    let mut gs = GState::default();
    let mut tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut tlm = tm;

    // Pending path construction buffer so painted paths intersecting `target` are cleanly dropped.
    let mut path_buf: Vec<Vec<u8>> = Vec::new();
    let mut path_bbox: Option<(f64, f64, f64, f64)> = None;
    let mut path_is_clip = false;

    let expand_bbox = |bb: &mut Option<(f64, f64, f64, f64)>, (x0, y0, x1, y1): (f64, f64, f64, f64)| {
        *bb = Some(match *bb {
            None => (x0, y0, x1, y1),
            Some((a0, b0, a1, b1)) => (a0.min(x0), b0.min(y0), a1.max(x1), b1.max(y1)),
        });
    };

    for ins in &instrs {
        let op = ins.op.as_str();
        let raw = instr_raw_slice(src, ins);

        // Path construction operators
        match op {
            "m" | "l" if ins.args.len() >= 2 => {
                if let (Some(x), Some(y)) = (tok_num(&ins.args[0]), tok_num(&ins.args[1])) {
                    let (px, py) = transform_pt(gs.ctm, x, y);
                    expand_bbox(&mut path_bbox, (px, py, px, py));
                }
                path_buf.push(raw);
                continue;
            }
            "c" | "v" | "y" if ins.args.len() >= 4 => {
                for pair in ins.args.chunks_exact(2) {
                    if let (Some(x), Some(y)) = (tok_num(&pair[0]), tok_num(&pair[1])) {
                        let (px, py) = transform_pt(gs.ctm, x, y);
                        expand_bbox(&mut path_bbox, (px, py, px, py));
                    }
                }
                path_buf.push(raw);
                continue;
            }
            "h" => {
                path_buf.push(raw);
                continue;
            }
            "re" if ins.args.len() >= 4 => {
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    tok_num(&ins.args[0]),
                    tok_num(&ins.args[1]),
                    tok_num(&ins.args[2]),
                    tok_num(&ins.args[3]),
                ) {
                    let bb = transformed_rect_bbox(gs.ctm, x, y, x + w, y + h);
                    expand_bbox(&mut path_bbox, bb);
                }
                path_buf.push(raw);
                continue;
            }
            "W" | "W*" => {
                path_is_clip = true;
                path_buf.push(raw);
                continue;
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                let intersects = path_bbox
                    .map(|(x0, y0, x1, y1)| target.intersects_box(x0, y0, x1, y1))
                    .unwrap_or(false);
                if intersects && !path_is_clip && op != "n" {
                    stats.stripped_graphics_ops += 1;
                } else {
                    for seg in path_buf.drain(..) {
                        append_bytes_line(&mut out, &seg);
                    }
                    append_bytes_line(&mut out, &raw);
                }
                path_buf.clear();
                path_bbox = None;
                path_is_clip = false;
                continue;
            }
            _ => {
                // Flush any uncommitted path ops before unrelated operators.
                if !path_buf.is_empty() {
                    for seg in path_buf.drain(..) {
                        append_bytes_line(&mut out, &seg);
                    }
                    path_bbox = None;
                    path_is_clip = false;
                }
            }
        }

        // Graphics state & text operators
        match op {
            "q" => {
                stack.push(gs);
                append_bytes_line(&mut out, &raw);
            }
            "Q" => {
                if let Some(prev) = stack.pop() {
                    gs = prev;
                }
                append_bytes_line(&mut out, &raw);
            }
            "cm" if ins.args.len() >= 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    tok_num(&ins.args[0]),
                    tok_num(&ins.args[1]),
                    tok_num(&ins.args[2]),
                    tok_num(&ins.args[3]),
                    tok_num(&ins.args[4]),
                    tok_num(&ins.args[5]),
                ) {
                    gs.ctm = mat_mul([a, b, c, d, e, f], gs.ctm);
                }
                append_bytes_line(&mut out, &raw);
            }
            "BT" => {
                tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                tlm = tm;
                append_bytes_line(&mut out, &raw);
            }
            "ET" => {
                append_bytes_line(&mut out, &raw);
            }
            "Tf" if ins.args.len() >= 2 => {
                if let Some(sz) = tok_num(&ins.args[1]) {
                    if sz.abs() > 0.0 {
                        gs.font_size = sz.abs();
                    }
                }
                append_bytes_line(&mut out, &raw);
            }
            "Tc" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.char_space = v;
                }
                append_bytes_line(&mut out, &raw);
            }
            "Tw" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.word_space = v;
                }
                append_bytes_line(&mut out, &raw);
            }
            "Tz" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.h_scale = v;
                }
                append_bytes_line(&mut out, &raw);
            }
            "TL" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.leading = v;
                }
                append_bytes_line(&mut out, &raw);
            }
            "Ts" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.rise = v;
                }
                append_bytes_line(&mut out, &raw);
            }
            "Tr" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.render_mode = v as i64;
                }
                append_bytes_line(&mut out, &raw);
            }
            "Tm" if ins.args.len() >= 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    tok_num(&ins.args[0]),
                    tok_num(&ins.args[1]),
                    tok_num(&ins.args[2]),
                    tok_num(&ins.args[3]),
                    tok_num(&ins.args[4]),
                    tok_num(&ins.args[5]),
                ) {
                    tm = [a, b, c, d, e, f];
                    tlm = tm;
                }
                append_bytes_line(&mut out, &raw);
            }
            "Td" if ins.args.len() >= 2 => {
                if let (Some(tx), Some(ty)) = (tok_num(&ins.args[0]), tok_num(&ins.args[1])) {
                    tlm = mat_mul([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                    tm = tlm;
                }
                append_bytes_line(&mut out, &raw);
            }
            "TD" if ins.args.len() >= 2 => {
                if let (Some(tx), Some(ty)) = (tok_num(&ins.args[0]), tok_num(&ins.args[1])) {
                    gs.leading = -ty;
                    tlm = mat_mul([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                    tm = tlm;
                }
                append_bytes_line(&mut out, &raw);
            }
            "T*" => {
                tlm = mat_mul([1.0, 0.0, 0.0, 1.0, 0.0, -gs.leading], tlm);
                tm = tlm;
                append_bytes_line(&mut out, &raw);
            }
            "Tj" | "'" | "\"" => {
                if op == "'" {
                    tlm = mat_mul([1.0, 0.0, 0.0, 1.0, 0.0, -gs.leading], tlm);
                    tm = tlm;
                } else if op == "\"" && ins.args.len() >= 3 {
                    if let Some(aw) = tok_num(&ins.args[0]) {
                        gs.word_space = aw;
                    }
                    if let Some(ac) = tok_num(&ins.args[1]) {
                        gs.char_space = ac;
                    }
                    tlm = mat_mul([1.0, 0.0, 0.0, 1.0, 0.0, -gs.leading], tlm);
                    tm = tlm;
                }
                let text = ins
                    .args
                    .last()
                    .and_then(tok_text)
                    .unwrap_or_default();
                let (bx0, by0, bx1, by1, adv) = text_bbox(tm, &gs, &text);
                if target.intersects_box(bx0, by0, bx1, by1) {
                    stats.stripped_text_ops += 1;
                    record_removed_text(&mut stats.removed_strings, &text);
                    // Preserve cursor advance for any subsequent text op without keeping glyphs.
                    if adv > 0.0 {
                        let cmd = format!("{} 0 Td", format_pdf_real(adv / (gs.h_scale / 100.0).max(0.01)));
                        append_bytes_line(&mut out, cmd.as_bytes());
                    }
                } else {
                    append_bytes_line(&mut out, &raw);
                }
                tm = mat_mul([1.0, 0.0, 0.0, 1.0, adv, 0.0], tm);
            }
            "TJ" => {
                if let Some(arr_tok) = ins.args.last() {
                    if let TokKind::Array(items) = &arr_tok.kind {
                        let mut kept_parts: Vec<String> = Vec::new();
                        let mut removed_any = false;
                        for item in items {
                            match &item.kind {
                                TokKind::LiteralStr(b) | TokKind::HexStr(b) => {
                                    let txt = decode_pdf_text_bytes(b);
                                    let (bx0, by0, bx1, by1, adv) = text_bbox(tm, &gs, &txt);
                                    if target.intersects_box(bx0, by0, bx1, by1) {
                                        removed_any = true;
                                        stats.stripped_text_ops += 1;
                                        record_removed_text(&mut stats.removed_strings, &txt);
                                        // Replace removed glyph run with an empty positioning shift.
                                        let kern = -(adv / (gs.font_size * (gs.h_scale / 100.0).max(0.01))) * 1000.0;
                                        kept_parts.push(format_pdf_real(kern));
                                    } else {
                                        kept_parts.push(format!("({})", escape_pdf_string(&txt)));
                                    }
                                    tm = mat_mul([1.0, 0.0, 0.0, 1.0, adv, 0.0], tm);
                                }
                                TokKind::Number(n) => {
                                    let tx = -(n / 1000.0) * gs.font_size * (gs.h_scale / 100.0);
                                    tm = mat_mul([1.0, 0.0, 0.0, 1.0, tx, 0.0], tm);
                                    kept_parts.push(format_pdf_real(*n));
                                }
                                _ => {}
                            }
                        }
                        if removed_any {
                            let rebuilt = format!("[{}] TJ", kept_parts.join(" "));
                            append_bytes_line(&mut out, rebuilt.as_bytes());
                        } else {
                            append_bytes_line(&mut out, &raw);
                        }
                    } else {
                        append_bytes_line(&mut out, &raw);
                    }
                }
            }
            "Do" => {
                // Unit square mapped through current CTM covers standard PDF image/XObject bounds.
                let (bx0, by0, bx1, by1) = transformed_rect_bbox(gs.ctm, 0.0, 0.0, 1.0, 1.0);
                if target.intersects_box(bx0, by0, bx1, by1) {
                    stats.stripped_image_ops += 1;
                } else {
                    if let Some(TokKind::Name(name)) = ins.args.last().map(|t| &t.kind) {
                        kept_xobjects.insert(name.clone());
                    }
                    append_bytes_line(&mut out, &raw);
                }
            }
            _ => {
                append_bytes_line(&mut out, &raw);
            }
        }
    }

    (out, stats, kept_xobjects)
}

pub(crate) fn extract_text_and_rect_hits(src: &[u8], target: RedactRect) -> (Vec<String>, Vec<String>) {
    let instrs = tokenize_instructions(src);
    let mut all = Vec::new();
    let mut in_rect = Vec::new();
    let mut stack: Vec<GState> = Vec::new();
    let mut gs = GState::default();
    let mut tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut tlm = tm;

    for ins in &instrs {
        match ins.op.as_str() {
            "q" => stack.push(gs),
            "Q" => {
                if let Some(prev) = stack.pop() {
                    gs = prev;
                }
            }
            "cm" if ins.args.len() >= 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    tok_num(&ins.args[0]),
                    tok_num(&ins.args[1]),
                    tok_num(&ins.args[2]),
                    tok_num(&ins.args[3]),
                    tok_num(&ins.args[4]),
                    tok_num(&ins.args[5]),
                ) {
                    gs.ctm = mat_mul([a, b, c, d, e, f], gs.ctm);
                }
            }
            "BT" => {
                tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                tlm = tm;
            }
            "Tf" if ins.args.len() >= 2 => {
                if let Some(sz) = tok_num(&ins.args[1]) {
                    if sz.abs() > 0.0 {
                        gs.font_size = sz.abs();
                    }
                }
            }
            "Tc" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.char_space = v;
                }
            }
            "Tw" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.word_space = v;
                }
            }
            "Tz" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.h_scale = v;
                }
            }
            "TL" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.leading = v;
                }
            }
            "Ts" if !ins.args.is_empty() => {
                if let Some(v) = tok_num(&ins.args[0]) {
                    gs.rise = v;
                }
            }
            "Tm" if ins.args.len() >= 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    tok_num(&ins.args[0]),
                    tok_num(&ins.args[1]),
                    tok_num(&ins.args[2]),
                    tok_num(&ins.args[3]),
                    tok_num(&ins.args[4]),
                    tok_num(&ins.args[5]),
                ) {
                    tm = [a, b, c, d, e, f];
                    tlm = tm;
                }
            }
            "Td" if ins.args.len() >= 2 => {
                if let (Some(tx), Some(ty)) = (tok_num(&ins.args[0]), tok_num(&ins.args[1])) {
                    tlm = mat_mul([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                    tm = tlm;
                }
            }
            "TD" if ins.args.len() >= 2 => {
                if let (Some(tx), Some(ty)) = (tok_num(&ins.args[0]), tok_num(&ins.args[1])) {
                    gs.leading = -ty;
                    tlm = mat_mul([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                    tm = tlm;
                }
            }
            "T*" => {
                tlm = mat_mul([1.0, 0.0, 0.0, 1.0, 0.0, -gs.leading], tlm);
                tm = tlm;
            }
            "Tj" | "'" | "\"" => {
                if let Some(txt) = ins.args.last().and_then(tok_text) {
                    if !txt.trim().is_empty() {
                        let (bx0, by0, bx1, by1, adv) = text_bbox(tm, &gs, &txt);
                        all.push(txt.clone());
                        if target.intersects_box(bx0, by0, bx1, by1) {
                            in_rect.push(txt);
                        }
                        tm = mat_mul([1.0, 0.0, 0.0, 1.0, adv, 0.0], tm);
                    }
                }
            }
            "TJ" => {
                if let Some(TokKind::Array(items)) = ins.args.last().map(|t| &t.kind) {
                    for item in items {
                        match &item.kind {
                            TokKind::LiteralStr(b) | TokKind::HexStr(b) => {
                                let txt = decode_pdf_text_bytes(b);
                                if !txt.trim().is_empty() {
                                    let (bx0, by0, bx1, by1, adv) = text_bbox(tm, &gs, &txt);
                                    all.push(txt.clone());
                                    if target.intersects_box(bx0, by0, bx1, by1) {
                                        in_rect.push(txt);
                                    }
                                    tm = mat_mul([1.0, 0.0, 0.0, 1.0, adv, 0.0], tm);
                                }
                            }
                            TokKind::Number(n) => {
                                let tx = -(n / 1000.0) * gs.font_size * (gs.h_scale / 100.0);
                                tm = mat_mul([1.0, 0.0, 0.0, 1.0, tx, 0.0], tm);
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }

    (all, in_rect)
}

fn tok_text(tok: &crate::pdf::content::SpanTok) -> Option<String> {
    match &tok.kind {
        TokKind::LiteralStr(b) | TokKind::HexStr(b) => Some(decode_pdf_text_bytes(b)),
        _ => None,
    }
}

fn record_removed_text(out: &mut Vec<String>, text: &str) {
    let trimmed = text.trim();
    if trimmed.len() >= 2 && !out.iter().any(|s| s == trimmed) {
        out.push(trimmed.to_string());
    }
}

fn append_opaque_box(stream: &mut Vec<u8>, target: RedactRect, opts: &RedactOptions) {
    let (r, g, b) = opts.fill_rgb;
    let mut patch = format!(
        "\nq\n{} {} {} rg\n{} {} {} {} re f\nQ\n",
        format_pdf_real(r.clamp(0.0, 1.0)),
        format_pdf_real(g.clamp(0.0, 1.0)),
        format_pdf_real(b.clamp(0.0, 1.0)),
        format_pdf_real(target.x),
        format_pdf_real(target.y),
        format_pdf_real(target.width),
        format_pdf_real(target.height),
    );
    if let Some(ref lbl) = opts.label {
        let trimmed = lbl.trim();
        if !trimmed.is_empty() {
            let fs = (target.height * 0.45).clamp(5.0, 10.0);
            let tx = target.x + 3.0;
            let ty = target.y + (target.height - fs) * 0.5 + 1.0;
            let lr = if r + g + b < 1.5 { 1.0 } else { 0.0 };
            patch.push_str(&format!(
                "q\n{} {} {} rg\nBT /F1 {} Tf {} {} Td ({}) Tj ET\nQ\n",
                format_pdf_real(lr),
                format_pdf_real(lr),
                format_pdf_real(lr),
                format_pdf_real(fs),
                format_pdf_real(tx),
                format_pdf_real(ty),
                escape_pdf_string(trimmed),
            ));
        }
    }
    stream.extend_from_slice(patch.as_bytes());
}

// ---------------------------------------------------------------------------
// Document Graph Helpers (Annotations, Fields, Metadata, XObjects, GC)
// ---------------------------------------------------------------------------

fn page_box_size(doc: &PdfDocument, page_id: u32) -> Option<(f64, f64)> {
    let (_, page_obj) = doc.objects.get(&page_id)?;
    let box_arr = page_obj
        .dict_get("CropBox")
        .or_else(|| page_obj.dict_get("MediaBox"))
        .and_then(|v| v.as_arr())?;
    if box_arr.len() < 4 {
        return None;
    }
    let x0 = box_arr[0].as_f64()?;
    let y0 = box_arr[1].as_f64()?;
    let x1 = box_arr[2].as_f64()?;
    let y1 = box_arr[3].as_f64()?;
    Some(((x1 - x0).abs(), (y1 - y0).abs()))
}

pub(crate) fn page_content_ids(doc: &PdfDocument, page_id: u32) -> Vec<u32> {
    let mut ids = Vec::new();
    let Some((_, page_obj)) = doc.objects.get(&page_id) else {
        return ids;
    };
    match page_obj.dict_get("Contents") {
        Some(PdfObj::Ref(cid, _)) => ids.push(*cid),
        Some(PdfObj::Arr(arr)) => {
            for item in arr {
                if let Some((cid, _)) = item.as_ref() {
                    ids.push(cid);
                }
            }
        }
        _ => {}
    }
    ids
}

fn prune_unused_page_xobjects(doc: &mut PdfDocument, page_id: u32, kept: &HashSet<String>) {
    let res_ref = doc
        .objects
        .get(&page_id)
        .and_then(|(_, p)| p.dict_get("Resources"))
        .and_then(|v| v.as_ref())
        .map(|(id, _)| id);

    let prune_dict = |dict: &mut BTreeMap<String, PdfObj>| {
        if let Some(PdfObj::Dict(xobjs)) = dict.get_mut("XObject") {
            xobjs.retain(|name, _| kept.contains(name));
        }
    };

    if let Some(rid) = res_ref {
        if let Some((_, PdfObj::Dict(rdict))) = doc.objects.get_mut(&rid) {
            prune_dict(rdict);
        }
    } else if let Some((_, PdfObj::Dict(pdict))) = doc.objects.get_mut(&page_id) {
        if let Some(PdfObj::Dict(rdict)) = pdict.get_mut("Resources") {
            prune_dict(rdict);
        }
    }
}

fn annot_rect(obj: &PdfObj) -> Option<(f64, f64, f64, f64)> {
    let arr = obj.dict_get("Rect")?.as_arr()?;
    if arr.len() < 4 {
        return None;
    }
    Some((
        arr[0].as_f64()?,
        arr[1].as_f64()?,
        arr[2].as_f64()?,
        arr[3].as_f64()?,
    ))
}

fn remove_overlapping_annots(
    doc: &mut PdfDocument,
    page_id: u32,
    target: RedactRect,
    removed_strings: &mut Vec<String>,
) -> HashSet<u32> {
    let mut removed_ids = HashSet::new();
    let annots_copy = doc
        .objects
        .get(&page_id)
        .and_then(|(_, p)| p.dict_get("Annots"))
        .cloned();
    let Some(PdfObj::Arr(arr)) = annots_copy else {
        return removed_ids;
    };

    let mut kept = Vec::with_capacity(arr.len());
    for entry in arr {
        let resolved = match &entry {
            PdfObj::Ref(aid, _) => doc.objects.get(aid).map(|(_, o)| (Some(*aid), o)),
            o => Some((None, o)),
        };
        let mut drop_it = false;
        if let Some((maybe_id, obj)) = resolved {
            if let Some((x0, y0, x1, y1)) = annot_rect(obj) {
                if target.intersects_box(x0, y0, x1, y1) {
                    drop_it = true;
                    for key in ["Contents", "V", "T", "Subj"] {
                        if let Some(s) = obj.dict_get(key).and_then(|v| v.as_str_lossy()) {
                            record_removed_text(removed_strings, &s);
                        }
                    }
                    if let Some(id) = maybe_id {
                        removed_ids.insert(id);
                    }
                }
            }
        }
        if !drop_it {
            kept.push(entry);
        }
    }

    if let Some((_, PdfObj::Dict(pdict))) = doc.objects.get_mut(&page_id) {
        if kept.is_empty() {
            pdict.remove("Annots");
        } else {
            pdict.insert("Annots".to_string(), PdfObj::Arr(kept));
        }
    }

    removed_ids
}

fn remove_acroform_widgets(doc: &mut PdfDocument, removed_ids: &HashSet<u32>) -> usize {
    let acro_ref = doc
        .trailer
        .get("Root")
        .and_then(|v| v.as_ref())
        .and_then(|(root_id, _)| doc.objects.get(&root_id))
        .and_then(|(_, root)| root.dict_get("AcroForm"))
        .and_then(|v| v.as_ref())
        .map(|(id, _)| id);

    let filter_fields = |dict: &mut BTreeMap<String, PdfObj>| -> usize {
        let Some(PdfObj::Arr(fields)) = dict.get_mut("Fields") else {
            return 0;
        };
        let before = fields.len();
        fields.retain(|f| match f.as_ref() {
            Some((id, _)) => !removed_ids.contains(&id),
            None => true,
        });
        before.saturating_sub(fields.len())
    };

    if let Some(aid) = acro_ref {
        if let Some((_, PdfObj::Dict(adict))) = doc.objects.get_mut(&aid) {
            return filter_fields(adict);
        }
    } else if let Some(root_id) = doc.trailer.get("Root").and_then(|v| v.as_ref()).map(|(id, _)| id) {
        if let Some((_, PdfObj::Dict(rdict))) = doc.objects.get_mut(&root_id) {
            if let Some(PdfObj::Dict(adict)) = rdict.get_mut("AcroForm") {
                return filter_fields(adict);
            }
        }
    }
    0
}

fn strip_metadata(doc: &mut PdfDocument, removed_strings: &[String]) -> usize {
    let mut removed = 0usize;
    let needles: Vec<String> = removed_strings
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() >= 3)
        .collect();

    // Remove catalog XMP /Metadata stream (commonly mirrors author/title/keywords/text).
    if let Some(root_id) = doc.trailer.get("Root").and_then(|v| v.as_ref()).map(|(id, _)| id) {
        if let Some((_, PdfObj::Dict(rdict))) = doc.objects.get_mut(&root_id) {
            if rdict.remove("Metadata").is_some() {
                removed += 1;
            }
        }
    }

    // Remove any /Info entries whose value matches a redacted string (or drop /Info if emptied).
    if let Some(info_id) = doc.trailer.get("Info").and_then(|v| v.as_ref()).map(|(id, _)| id) {
        let mut drop_info = false;
        if let Some((_, PdfObj::Dict(idict))) = doc.objects.get_mut(&info_id) {
            let keys: Vec<String> = idict.keys().cloned().collect();
            for k in keys {
                let matches_redacted = idict
                    .get(&k)
                    .and_then(|v| v.as_str_lossy())
                    .map(|val| {
                        let low = val.to_ascii_lowercase();
                        needles.iter().any(|n| low.contains(n))
                    })
                    .unwrap_or(false);
                if matches_redacted || matches!(k.as_str(), "Keywords" | "Subject") {
                    idict.remove(&k);
                    removed += 1;
                }
            }
            if idict.is_empty() {
                drop_info = true;
            }
        }
        if drop_info {
            doc.trailer.remove("Info");
        }
    }

    removed
}

fn gc_unreachable_objects(doc: &mut PdfDocument) -> usize {
    let mut roots = Vec::new();
    for key in ["Root", "Info", "Encrypt"] {
        if let Some(v) = doc.trailer.get(key) {
            v.collect_refs(&mut roots);
        }
    }
    if roots.is_empty() {
        return 0;
    }

    let mut reachable: HashSet<u32> = HashSet::new();
    let mut queue: VecDeque<u32> = VecDeque::new();
    for r in roots {
        if reachable.insert(r) {
            queue.push_back(r);
        }
    }
    while let Some(id) = queue.pop_front() {
        if let Some((_, obj)) = doc.objects.get(&id) {
            let mut refs = Vec::new();
            obj.collect_refs(&mut refs);
            for r in refs {
                if reachable.insert(r) {
                    queue.push_back(r);
                }
            }
        }
    }

    let before = doc.objects.len();
    doc.objects.retain(|id, _| reachable.contains(id));
    before.saturating_sub(doc.objects.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::builder::{build_demo_pdf, build_overlay_pdf, OverlayItem};

    fn make_secret_pdf(secret: &str, keep: &str) -> Vec<u8> {
        let items = vec![
            OverlayItem {
                kind: "text".to_string(),
                page: 1,
                x: 72.0,
                y: 120.0, // top-left -> pdf y ~= 672
                w: 260.0,
                h: 20.0,
                text: secret.to_string(),
                font_size: 14.0,
                color: (0.0, 0.0, 0.0),
                bg: None,
                opacity: 1.0,
                border: false,
                points: vec![],
                angle: 0.0,
                tiled: false,
            },
            OverlayItem {
                kind: "text".to_string(),
                page: 1,
                x: 72.0,
                y: 300.0, // far below, must survive untouched
                w: 260.0,
                h: 20.0,
                text: keep.to_string(),
                font_size: 14.0,
                color: (0.0, 0.0, 0.0),
                bg: None,
                opacity: 1.0,
                border: false,
                points: vec![],
                angle: 0.0,
                tiled: false,
            },
        ];
        build_overlay_pdf(&[(612.0, 792.0)], &items)
    }

    #[test]
    fn test_structural_redaction_strips_secret_and_verifies() {
        let secret = "TOP_SECRET_SSN_987-65-4321";
        let keep = "PUBLIC_HEADER_KEEP_ME";
        let input = make_secret_pdf(secret, keep);

        // Rect covers top-left (60, 100, 320, 48) -> secret at y=120.
        let rect = RedactRect::new(60.0, 100.0, 320.0, 48.0);
        let opts = RedactOptions {
            top_left_origin: true,
            label: None,
            ..Default::default()
        };
        let res = redact_region_verified(
            &input,
            1,
            rect,
            &opts,
            &[secret.to_string()],
        )
        .unwrap();

        assert!(res.stats.stripped_text_ops >= 1, "expected text op stripped");
        let report = res.verification.expect("verification report present");
        assert!(report.passed, "expected verify PASS, got: {}", report.summary);

        // Raw byte search must NOT contain the secret.
        let raw_text = String::from_utf8_lossy(&res.bytes);
        assert!(!raw_text.contains(secret));

        // Decompressed page stream must NOT contain secret, MUST still contain keep.
        let doc = PdfDocument::parse(&res.bytes).unwrap();
        let p1 = doc.ordered_page_ids()[0];
        let mut page_decoded = String::new();
        for cid in page_content_ids(&doc, p1) {
            if let Some((_, o)) = doc.objects.get(&cid) {
                if let Some(d) = doc.decode_stream(o) {
                    page_decoded.push_str(&String::from_utf8_lossy(&d));
                }
            }
        }
        assert!(!page_decoded.contains(secret), "secret leaked into decoded stream");
        assert!(page_decoded.contains(keep), "non-redacted text must survive");
        assert_eq!(doc.incremental_revisions, 1);
    }

    #[test]
    fn test_demo_pdf_structural_redaction_and_gc() {
        let demo = build_demo_pdf();
        // Page 3 synthetic sandbox covers almost entire body in top-left coords.
        let rect = RedactRect::new(36.0, 130.0, 540.0, 340.0);
        let opts = RedactOptions {
            top_left_origin: true,
            strip_metadata: true,
            ..Default::default()
        };
        let res = redact_region_verified(
            &demo,
            3,
            rect,
            &opts,
            &[
                "alice.vance@example.invalid".to_string(),
                "123-45-6789".to_string(),
                "sk-rustyTest0000000000000000demo".to_string(),
            ],
        )
        .unwrap();

        assert!(res.stats.stripped_text_ops > 0);
        assert!(res.stats.stripped_metadata >= 1);
        let report = res.verification.unwrap();
        assert!(report.passed, "demo verify failed: {}", report.summary);
    }

    #[test]
    fn test_verify_redaction_catches_leak() {
        let secret = "LEAK_ME_IF_UNREDACTED";
        let input = make_secret_pdf(secret, "KEEP");
        let rect = RedactRect::new(60.0, 640.0, 320.0, 48.0);
        let report = verify_redaction(&input, 1, rect, &[secret.to_string()]).unwrap();
        assert!(!report.passed);
        assert!(!report.leaked_in_extracted_text.is_empty());
        assert!(!report.leaked_in_decoded_streams.is_empty());
    }
}
