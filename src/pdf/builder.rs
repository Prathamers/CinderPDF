// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Pure-Rust PDF 1.7 document, template, overlay, watermark, Bates, header/footer,
//! redaction cover, and 6-page showcase demo generator.

use std::collections::{BTreeMap, BTreeSet};

use crate::pdf::flate::zlib_compress;
use crate::pdf::types::{escape_pdf_string, format_pdf_real};
use crate::util::{AppError, AppResult};

/// Overlay drawing primitive positioned in PDF points from TOP-LEFT of the target page.
#[derive(Debug, Clone)]
pub struct OverlayItem {
    pub kind: String,
    pub page: usize,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub text: String,
    pub font_size: f64,
    pub color: (f64, f64, f64),
    pub bg: Option<(f64, f64, f64)>,
    pub opacity: f64,
    pub border: bool,
    pub points: Vec<(f64, f64)>,
    pub angle: f64,
    pub tiled: bool,
}

/// Standard PDF page size presets in points (`(width, height)`).
pub fn page_size_preset(name: &str) -> (f64, f64) {
    match name.trim().to_ascii_lowercase().as_str() {
        "a4" => (595.28, 841.89),
        "legal" => (612.0, 1008.0),
        "a3" => (841.89, 1190.55),
        "a5" => (419.53, 595.28),
        "tabloid" | "ledger" => (792.0, 1224.0),
        _ => (612.0, 792.0), // US Letter
    }
}

/// Parse a flexible 1-indexed page specification (`"all"`, `"odd"`, `"even"`, `"last"`,
/// `"1-3,5"`, `"4..2"`). Deduplicates while preserving order.
pub fn parse_page_spec(spec: &str, total_pages: usize) -> AppResult<Vec<usize>> {
    if total_pages == 0 {
        return Err(AppError::invalid("document has no pages"));
    }
    let clean = spec.trim().to_ascii_lowercase();
    if clean.is_empty() || clean == "all" || clean == "*" {
        return Ok((1..=total_pages).collect());
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |p: usize| {
        if seen.insert(p) {
            out.push(p);
        }
    };

    for raw_tok in clean.split(',') {
        let tok = raw_tok.trim();
        if tok.is_empty() {
            continue;
        }
        match tok {
            "all" | "*" => {
                for p in 1..=total_pages {
                    push(p);
                }
            }
            "odd" => {
                for p in (1..=total_pages).filter(|p| p % 2 == 1) {
                    push(p);
                }
            }
            "even" => {
                for p in (1..=total_pages).filter(|p| p % 2 == 0) {
                    push(p);
                }
            }
            "last" => push(total_pages),
            t if t.contains("..") || t.contains('-') => {
                let (a_s, b_s) = if let Some(pair) = t.split_once("..") {
                    pair
                } else if let Some(pair) = t.split_once('-') {
                    pair
                } else {
                    return Err(AppError::invalid(format!("invalid page range '{tok}'")));
                };
                let a = parse_endpoint(a_s, total_pages)?;
                let b = parse_endpoint(b_s, total_pages)?;
                if a <= b {
                    for p in a..=b {
                        push(p);
                    }
                } else {
                    let mut p = a;
                    loop {
                        push(p);
                        if p == b {
                            break;
                        }
                        p -= 1;
                    }
                }
            }
            t => {
                let p = parse_endpoint(t, total_pages)?;
                push(p);
            }
        }
    }

    if out.is_empty() {
        return Err(AppError::invalid(format!(
            "page specification '{spec}' matched no pages (document has {total_pages})"
        )));
    }
    Ok(out)
}

fn parse_endpoint(s: &str, total: usize) -> AppResult<usize> {
    let t = s.trim();
    if t == "last" || t == "end" {
        return Ok(total);
    }
    let n = t
        .parse::<usize>()
        .map_err(|_| AppError::invalid(format!("invalid page number '{t}'")))?;
    if n < 1 || n > total {
        return Err(AppError::invalid(format!(
            "page {n} out of range (1..={total})"
        )));
    }
    Ok(n)
}

// ---------------------------------------------------------------------------
// Minimal PDF 1.7 writer helper
// ---------------------------------------------------------------------------

struct PdfWriter {
    objects: Vec<Option<Vec<u8>>>, // 1-indexed via objects[id - 1]
}

impl PdfWriter {
    fn new() -> Self {
        Self {
            objects: Vec::new(),
        }
    }

    fn alloc(&mut self) -> u32 {
        self.objects.push(None);
        self.objects.len() as u32
    }

    fn set(&mut self, id: u32, body: Vec<u8>) {
        self.objects[(id - 1) as usize] = Some(body);
    }

    fn add(&mut self, body: Vec<u8>) -> u32 {
        let id = self.alloc();
        self.set(id, body);
        id
    }

    fn add_stream(&mut self, dict_extra: &str, data: &[u8], compress: bool) -> u32 {
        let (payload, filter) = if compress && data.len() >= 32 {
            (zlib_compress(data), " /Filter /FlateDecode")
        } else {
            (data.to_vec(), "")
        };
        let mut buf = Vec::with_capacity(payload.len() + 128);
        let head = if dict_extra.trim().is_empty() {
            format!("<<{filter} /Length {} >>\nstream\n", payload.len())
        } else {
            format!("<< {dict_extra}{filter} /Length {} >>\nstream\n", payload.len())
        };
        buf.extend_from_slice(head.as_bytes());
        buf.extend_from_slice(&payload);
        buf.extend_from_slice(b"\nendstream");
        self.add(buf)
    }

    fn finish(&self, catalog_id: u32, info_id: Option<u32>) -> Vec<u8> {
        let mut out = Vec::with_capacity(4096);
        out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
        let mut offsets = Vec::with_capacity(self.objects.len());
        for (idx, body_opt) in self.objects.iter().enumerate() {
            let id = idx + 1;
            offsets.push(out.len());
            let body = body_opt.as_deref().unwrap_or(b"null");
            out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref_off = out.len();
        let count = self.objects.len() + 1;
        out.extend_from_slice(format!("xref\n0 {count}\n").as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        let info_part = match info_id {
            Some(id) => format!(" /Info {id} 0 R"),
            None => String::new(),
        };
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {count} /Root {catalog_id} 0 R{info_part} >>\nstartxref\n{xref_off}\n%%EOF\n"
            )
            .as_bytes(),
        );
        out
    }

    fn add_base_fonts(&mut self) -> BaseFonts {
        let f1 = self.add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec());
        let f2 = self.add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".to_vec());
        let f3 = self.add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec());
        let f4 = self.add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>".to_vec());
        let f5 = self.add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold /Encoding /WinAnsiEncoding >>".to_vec());
        let f6 = self.add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique /Encoding /WinAnsiEncoding >>".to_vec());
        BaseFonts { f1, f2, f3, f4, f5, f6 }
    }
}

struct BaseFonts {
    f1: u32, // Helvetica
    f2: u32, // Helvetica-Bold
    f3: u32, // Courier
    f4: u32, // Times-Roman
    f5: u32, // Courier-Bold
    f6: u32, // Helvetica-Oblique
}

impl BaseFonts {
    fn resource_dict(&self) -> String {
        format!(
            "<< /F1 {} 0 R /F2 {} 0 R /F3 {} 0 R /F4 {} 0 R /F5 {} 0 R /F6 {} 0 R >>",
            self.f1, self.f2, self.f3, self.f4, self.f5, self.f6
        )
    }
}

fn cfmt(c: (f64, f64, f64)) -> String {
    format!(
        "{} {} {}",
        format_pdf_real(c.0.clamp(0.0, 1.0)),
        format_pdf_real(c.1.clamp(0.0, 1.0)),
        format_pdf_real(c.2.clamp(0.0, 1.0))
    )
}

fn rf(v: f64) -> String {
    format_pdf_real(v)
}

fn alpha_key(opacity: f64) -> String {
    let pct = (opacity.clamp(0.0, 1.0) * 100.0).round() as u32;
    format!("GS{pct}")
}

fn ensure_alpha_gs(
    w: &mut PdfWriter,
    gs_map: &mut BTreeMap<String, (u32, f64)>,
    opacity: f64,
) -> String {
    let key = alpha_key(opacity);
    if !gs_map.contains_key(&key) {
        let a = opacity.clamp(0.0, 1.0);
        let id = w.add(
            format!(
                "<< /Type /ExtGState /ca {} /CA {} >>",
                rf(a),
                rf(a)
            )
            .into_bytes(),
        );
        gs_map.insert(key.clone(), (id, a));
    }
    key
}

fn gs_resource_dict(gs_map: &BTreeMap<String, (u32, f64)>) -> String {
    if gs_map.is_empty() {
        return String::new();
    }
    let entries: Vec<String> = gs_map
        .iter()
        .map(|(k, (id, _))| format!("/{k} {id} 0 R"))
        .collect();
    format!(" /ExtGState << {} >>", entries.join(" "))
}

fn estimate_text_width(text: &str, font_size: f64, mono: bool) -> f64 {
    if mono {
        return text.chars().count() as f64 * font_size * 0.60;
    }
    let mut sum = 0.0;
    for ch in text.chars() {
        let factor = match ch {
            'i' | 'l' | 'I' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' => 0.28,
            'f' | 'j' | 'r' | 't' | '(' | ')' | '[' | ']' | '-' => 0.36,
            'm' | 'w' | 'M' | 'W' => 0.82,
            'A'..='Z' => 0.66,
            ' ' => 0.28,
            '0'..='9' => 0.56,
            _ => 0.53,
        };
        sum += factor * font_size;
    }
    sum
}

fn wrap_text(text: &str, max_width: f64, font_size: f64) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let cand = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            if !cur.is_empty() && estimate_text_width(&cand, font_size, false) > max_width {
                lines.push(cur);
                cur = word.to_string();
            } else {
                cur = cand;
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn draw_text(s: &mut String, font: &str, size: f64, x: f64, y: f64, color: (f64, f64, f64), text: &str) {
    s.push_str(&format!(
        "BT /{font} {} Tf {} rg 1 0 0 1 {} {} Tm ({}) Tj ET\n",
        rf(size),
        cfmt(color),
        rf(x),
        rf(y),
        escape_pdf_string(text)
    ));
}

fn draw_rect_fill(s: &mut String, x: f64, y: f64, w: f64, h: f64, color: (f64, f64, f64)) {
    s.push_str(&format!(
        "{} rg {} {} {} {} re f\n",
        cfmt(color),
        rf(x),
        rf(y),
        rf(w),
        rf(h)
    ));
}

fn draw_rect_stroke(s: &mut String, x: f64, y: f64, w: f64, h: f64, lw: f64, color: (f64, f64, f64)) {
    s.push_str(&format!(
        "{} w {} RG {} {} {} {} re S\n",
        rf(lw),
        cfmt(color),
        rf(x),
        rf(y),
        rf(w),
        rf(h)
    ));
}

fn draw_line(s: &mut String, x1: f64, y1: f64, x2: f64, y2: f64, lw: f64, color: (f64, f64, f64)) {
    s.push_str(&format!(
        "{} w {} RG {} {} m {} {} l S\n",
        rf(lw),
        cfmt(color),
        rf(x1),
        rf(y1),
        rf(x2),
        rf(y2)
    ));
}

// ---------------------------------------------------------------------------
// Public overlay & generator functions
// ---------------------------------------------------------------------------

/// Build a blank or patterned template PDF (`"blank"`, `"lined"`, `"grid"`, `"dot"`, `"cornell"`).
pub fn build_template_pdf(pages: usize, width: f64, height: f64, template: &str) -> Vec<u8> {
    let n = pages.max(1);
    let w_pt = if width > 10.0 { width } else { 612.0 };
    let h_pt = if height > 10.0 { height } else { 792.0 };
    let tmpl = template.trim().to_ascii_lowercase();

    let mut writer = PdfWriter::new();
    let pages_id = writer.alloc();
    let mut page_ids = Vec::with_capacity(n);

    let mut body = String::new();
    let rule = (0.84, 0.86, 0.89);
    let accent = (0.85, 0.31, 0.16);
    match tmpl.as_str() {
        "lined" => {
            let mut y = h_pt - 72.0;
            while y >= 48.0 {
                draw_line(&mut body, 48.0, y, w_pt - 48.0, y, 0.5, rule);
                y -= 24.0;
            }
            draw_line(&mut body, 72.0, 48.0, 72.0, h_pt - 48.0, 0.7, (0.90, 0.65, 0.62));
        }
        "grid" => {
            let step = 18.0;
            let mut x = 36.0;
            while x <= w_pt - 36.0 {
                draw_line(&mut body, x, 36.0, x, h_pt - 36.0, 0.4, rule);
                x += step;
            }
            let mut y = 36.0;
            while y <= h_pt - 36.0 {
                draw_line(&mut body, 36.0, y, w_pt - 36.0, y, 0.4, rule);
                y += step;
            }
        }
        "dot" => {
            let step = 18.0;
            body.push_str("0.68 0.70 0.73 rg\n");
            let mut y = 36.0;
            while y <= h_pt - 36.0 {
                let mut x = 36.0;
                while x <= w_pt - 36.0 {
                    body.push_str(&format!("{} {} 1.1 1.1 re f\n", rf(x - 0.55), rf(y - 0.55)));
                    x += step;
                }
                y += step;
            }
        }
        "cornell" => {
            let cue_x = 180.0;
            let sum_y = 140.0;
            let top_y = h_pt - 76.0;
            // Header rule
            draw_line(&mut body, 36.0, top_y, w_pt - 36.0, top_y, 1.0, accent);
            // Cue divider
            draw_line(&mut body, cue_x, sum_y, cue_x, top_y, 0.8, rule);
            // Summary divider
            draw_line(&mut body, 36.0, sum_y, w_pt - 36.0, sum_y, 1.0, accent);
            // Note lines
            let mut y = top_y - 24.0;
            while y > sum_y + 10.0 {
                draw_line(&mut body, cue_x + 12.0, y, w_pt - 36.0, y, 0.45, rule);
                y -= 22.0;
            }
        }
        _ => {}
    }

    let content_id = writer.add_stream("", body.as_bytes(), true);
    for _ in 0..n {
        let pid = writer.add(
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}] /Resources << >> /Contents {content_id} 0 R >>",
                rf(w_pt),
                rf(h_pt)
            )
            .into_bytes(),
        );
        page_ids.push(pid);
    }
    let kids: Vec<String> = page_ids.iter().map(|id| format!("{id} 0 R")).collect();
    writer.set(
        pages_id,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            page_ids.len()
        )
        .into_bytes(),
    );
    let cat_id = writer.add(format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").into_bytes());
    writer.finish(cat_id, None)
}

/// Build a transparent overlay PDF matching exact `page_sizes`, converting top-left `(x, y)`
/// coordinates into PDF bottom-left coordinates. Designed for stamping with `qpdf --overlay`.
pub fn build_overlay_pdf(page_sizes: &[(f64, f64)], items: &[OverlayItem]) -> Vec<u8> {
    let mut writer = PdfWriter::new();
    let fonts = writer.add_base_fonts();
    let pages_id = writer.alloc();
    let mut page_ids = Vec::with_capacity(page_sizes.len());

    for (idx, &(pw, ph)) in page_sizes.iter().enumerate() {
        let page_num = idx + 1;
        let mut s = String::new();
        let mut gs_map = BTreeMap::new();

        for item in items {
            if item.page != page_num {
                continue;
            }
            let op = item.opacity.clamp(0.0, 1.0);
            let gs = ensure_alpha_gs(&mut writer, &mut gs_map, op);
            let fsize = if item.font_size > 1.0 { item.font_size } else { 12.0 };
            let kind = item.kind.trim().to_ascii_lowercase();

            match kind.as_str() {
                "text" => {
                    let lines = if item.w > 20.0 {
                        wrap_text(&item.text, item.w, fsize)
                    } else {
                        item.text.split('\n').map(|l| l.to_string()).collect()
                    };
                    let lh = fsize * 1.25;
                    let box_h = if item.h > 4.0 {
                        item.h
                    } else {
                        lines.len() as f64 * lh + 6.0
                    };
                    let box_w = if item.w > 4.0 {
                        item.w
                    } else {
                        lines
                            .iter()
                            .map(|l| estimate_text_width(l, fsize, false))
                            .fold(20.0_f64, f64::max)
                            + 8.0
                    };
                    let pdf_x = item.x;
                    let pdf_y_top = ph - item.y;
                    let pdf_y_bot = pdf_y_top - box_h;

                    s.push_str(&format!("q /{gs} gs\n"));
                    if item.angle.abs() > 0.01 {
                        let rad = item.angle.to_radians();
                        let (sn, cs) = rad.sin_cos();
                        s.push_str(&format!(
                            "{} {} {} {} {} {} cm\n",
                            rf(cs),
                            rf(sn),
                            rf(-sn),
                            rf(cs),
                            rf(pdf_x),
                            rf(pdf_y_top)
                        ));
                        if let Some(bg) = item.bg {
                            draw_rect_fill(&mut s, 0.0, -box_h, box_w, box_h, bg);
                        }
                        if item.border {
                            draw_rect_stroke(&mut s, 0.0, -box_h, box_w, box_h, 0.8, item.color);
                        }
                        for (li, line) in lines.iter().enumerate() {
                            draw_text(
                                &mut s,
                                "F1",
                                fsize,
                                3.0,
                                -fsize * 0.9 - li as f64 * lh,
                                item.color,
                                line,
                            );
                        }
                    } else {
                        if let Some(bg) = item.bg {
                            draw_rect_fill(&mut s, pdf_x, pdf_y_bot, box_w, box_h, bg);
                        }
                        if item.border {
                            draw_rect_stroke(&mut s, pdf_x, pdf_y_bot, box_w, box_h, 0.8, item.color);
                        }
                        for (li, line) in lines.iter().enumerate() {
                            draw_text(
                                &mut s,
                                "F1",
                                fsize,
                                pdf_x + 3.0,
                                pdf_y_top - fsize * 0.9 - li as f64 * lh,
                                item.color,
                                line,
                            );
                        }
                    }
                    s.push_str("Q\n");
                }
                "note" => {
                    let nw = item.w.max(130.0);
                    let nh = item.h.max(76.0);
                    let px = item.x;
                    let py = ph - item.y - nh;
                    let bg = item.bg.unwrap_or((0.99, 0.94, 0.67));
                    let hdr = (
                        (bg.0 * 0.90).clamp(0.0, 1.0),
                        (bg.1 * 0.84).clamp(0.0, 1.0),
                        (bg.2 * 0.65).clamp(0.0, 1.0),
                    );
                    s.push_str(&format!("q /{gs} gs\n"));
                    draw_rect_fill(&mut s, px + 2.0, py - 2.0, nw, nh, (0.2, 0.2, 0.2));
                    draw_rect_fill(&mut s, px, py, nw, nh, bg);
                    draw_rect_fill(&mut s, px, py + nh - 16.0, nw, 16.0, hdr);
                    draw_rect_stroke(&mut s, px, py, nw, nh, 0.8, (0.58, 0.48, 0.22));
                    draw_text(&mut s, "F2", 7.5, px + 7.0, py + nh - 11.0, (0.28, 0.22, 0.08), "NOTE");
                    let ns = (fsize * 0.82).clamp(7.0, 14.0);
                    let lines = wrap_text(&item.text, nw - 14.0, ns);
                    for (li, line) in lines.iter().take(((nh - 24.0) / (ns * 1.25)).max(1.0) as usize).enumerate() {
                        draw_text(
                            &mut s,
                            "F1",
                            ns,
                            px + 7.0,
                            py + nh - 26.0 - li as f64 * (ns * 1.25),
                            item.color,
                            line,
                        );
                    }
                    s.push_str("Q\n");
                }
                "highlight" => {
                    let px = item.x;
                    let py = ph - item.y - item.h;
                    s.push_str(&format!("q /{gs} gs\n"));
                    draw_rect_fill(&mut s, px, py, item.w.max(2.0), item.h.max(2.0), item.color);
                    s.push_str("Q\n");
                }
                "rect" => {
                    let px = item.x;
                    let py = ph - item.y - item.h;
                    let rw = item.w.max(2.0);
                    let rh = item.h.max(2.0);
                    s.push_str(&format!("q /{gs} gs\n"));
                    if let Some(bg) = item.bg {
                        draw_rect_fill(&mut s, px, py, rw, rh, bg);
                    }
                    if item.border || item.bg.is_none() {
                        draw_rect_stroke(&mut s, px, py, rw, rh, 1.4, item.color);
                    }
                    s.push_str("Q\n");
                }
                "redact_bar" => {
                    let px = item.x;
                    let py = ph - item.y - item.h;
                    let rw = item.w.max(2.0);
                    let rh = item.h.max(2.0);
                    s.push_str(&format!("q /{gs} gs\n"));
                    draw_rect_fill(&mut s, px, py, rw, rh, item.color);
                    if !item.text.is_empty() {
                        let ls = (rh * 0.55).clamp(5.5, 11.0);
                        let lum = 0.299 * item.color.0 + 0.587 * item.color.1 + 0.114 * item.color.2;
                        let lc = if lum < 0.45 { (1.0, 1.0, 1.0) } else { (0.05, 0.05, 0.05) };
                        let tw = estimate_text_width(&item.text, ls, false);
                        let tx = px + ((rw - tw) / 2.0).max(2.0);
                        let ty = py + (rh - ls * 0.72) / 2.0;
                        draw_text(&mut s, "F2", ls, tx, ty, lc, &item.text);
                    }
                    s.push_str("Q\n");
                }
                "callout" => {
                    let cw = item.w.max(120.0);
                    let ch = item.h.max(40.0);
                    let px = item.x;
                    let py = ph - item.y - ch;
                    let bg = item.bg.unwrap_or((1.0, 0.99, 0.96));
                    s.push_str(&format!("q /{gs} gs\n"));
                    draw_rect_fill(&mut s, px, py, cw, ch, bg);
                    draw_rect_stroke(&mut s, px, py, cw, ch, 1.2, item.color);
                    // Pointer triangle at left-bottom edge
                    s.push_str(&format!(
                        "{} rg {} RG 1.2 w {} {} m {} {} l {} {} l h B\n",
                        cfmt(bg),
                        cfmt(item.color),
                        rf(px + 10.0),
                        rf(py),
                        rf(px - 10.0),
                        rf(py - 12.0),
                        rf(px + 22.0),
                        rf(py)
                    ));
                    let cs = fsize.clamp(7.5, 18.0);
                    let lines = wrap_text(&item.text, cw - 14.0, cs);
                    for (li, line) in lines.iter().enumerate() {
                        let ly = py + ch - cs * 1.15 - li as f64 * (cs * 1.25);
                        if ly < py + 3.0 {
                            break;
                        }
                        draw_text(&mut s, "F1", cs, px + 7.0, ly, item.color, line);
                    }
                    s.push_str("Q\n");
                }
                "check" => {
                    let sz_w = item.w.max(12.0);
                    let sz_h = item.h.max(12.0);
                    let px = item.x;
                    let py = ph - item.y - sz_h;
                    let lw = (sz_w.min(sz_h) * 0.16).clamp(1.6, 5.0);
                    s.push_str(&format!(
                        "q /{gs} gs {} w 1 J 1 j {} RG {} {} m {} {} l {} {} l S Q\n",
                        rf(lw),
                        cfmt(item.color),
                        rf(px + sz_w * 0.15),
                        rf(py + sz_h * 0.45),
                        rf(px + sz_w * 0.40),
                        rf(py + sz_h * 0.18),
                        rf(px + sz_w * 0.88),
                        rf(py + sz_h * 0.82)
                    ));
                }
                "cross" => {
                    let sz_w = item.w.max(12.0);
                    let sz_h = item.h.max(12.0);
                    let px = item.x;
                    let py = ph - item.y - sz_h;
                    let lw = (sz_w.min(sz_h) * 0.16).clamp(1.6, 5.0);
                    s.push_str(&format!(
                        "q /{gs} gs {} w 1 J {} RG {} {} m {} {} l {} {} m {} {} l S Q\n",
                        rf(lw),
                        cfmt(item.color),
                        rf(px + sz_w * 0.18),
                        rf(py + sz_h * 0.18),
                        rf(px + sz_w * 0.82),
                        rf(py + sz_h * 0.82),
                        rf(px + sz_w * 0.18),
                        rf(py + sz_h * 0.82),
                        rf(px + sz_w * 0.82),
                        rf(py + sz_h * 0.18)
                    ));
                }
                "ink" => {
                    if item.points.len() >= 2 {
                        let lw = if item.font_size > 0.0 {
                            item.font_size.clamp(0.8, 16.0)
                        } else {
                            2.2
                        };
                        s.push_str(&format!(
                            "q /{gs} gs {} w 1 J 1 j {} RG\n",
                            rf(lw),
                            cfmt(item.color)
                        ));
                        let (x0, y0) = item.points[0];
                        s.push_str(&format!("{} {} m\n", rf(x0), rf(ph - y0)));
                        for &(px, py) in &item.points[1..] {
                            s.push_str(&format!("{} {} l\n", rf(px), rf(ph - py)));
                        }
                        s.push_str("S Q\n");
                    }
                }
                "line" => {
                    let (x1, y1, x2, y2) = if item.points.len() >= 2 {
                        (
                            item.points[0].0,
                            ph - item.points[0].1,
                            item.points[item.points.len() - 1].0,
                            ph - item.points[item.points.len() - 1].1,
                        )
                    } else {
                        (item.x, ph - item.y, item.x + item.w, ph - (item.y + item.h))
                    };
                    let lw = if item.font_size > 0.0 { item.font_size.clamp(0.8, 12.0) } else { 1.8 };
                    s.push_str(&format!("q /{gs} gs\n"));
                    draw_line(&mut s, x1, y1, x2, y2, lw, item.color);
                    s.push_str("Q\n");
                }
                _ => {}
            }
        }

        let cid = writer.add_stream("", s.as_bytes(), true);
        let res = format!(
            "<< /Font {}{} >>",
            fonts.resource_dict(),
            gs_resource_dict(&gs_map)
        );
        let pid = writer.add(
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}] /Resources {res} /Contents {cid} 0 R >>",
                rf(pw),
                rf(ph)
            )
            .into_bytes(),
        );
        page_ids.push(pid);
    }

    let kids: Vec<String> = page_ids.iter().map(|id| format!("{id} 0 R")).collect();
    writer.set(
        pages_id,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            page_ids.len()
        )
        .into_bytes(),
    );
    let cat_id = writer.add(format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").into_bytes());
    writer.finish(cat_id, None)
}

/// Alias/helper for text overlay PDF generation.
pub fn build_text_overlay_pdf(page_sizes: &[(f64, f64)], items: &[OverlayItem]) -> Vec<u8> {
    build_overlay_pdf(page_sizes, items)
}

/// Build a single-centered or tiled diagonal watermark overlay PDF.
#[allow(clippy::too_many_arguments)]
pub fn build_watermark_pdf(
    page_sizes: &[(f64, f64)],
    text: &str,
    target_pages: &[usize],
    tiled: bool,
    angle: f64,
    font_size: f64,
    opacity: f64,
    color: (f64, f64, f64),
) -> Vec<u8> {
    let mut writer = PdfWriter::new();
    let fonts = writer.add_base_fonts();
    let pages_id = writer.alloc();
    let mut gs_map = BTreeMap::new();
    let gs = ensure_alpha_gs(&mut writer, &mut gs_map, opacity);
    let fsize = font_size.clamp(6.0, 200.0);
    let rad = angle.to_radians();
    let (sn, cs) = rad.sin_cos();
    let tw = estimate_text_width(text, fsize, false);
    let esc = escape_pdf_string(text);

    let mut page_ids = Vec::with_capacity(page_sizes.len());
    for (idx, &(pw, ph)) in page_sizes.iter().enumerate() {
        let pnum = idx + 1;
        let mut s = String::new();
        if target_pages.contains(&pnum) && !text.is_empty() {
            s.push_str(&format!("q /{gs} gs {} rg\n", cfmt(color)));
            if tiled {
                let step_x = (tw + 90.0).max(160.0);
                let step_y = (fsize * 3.8).max(110.0);
                let mut row = 0usize;
                let mut y = -40.0;
                while y < ph + step_y {
                    let offset_x = if row % 2 == 1 { step_x * 0.5 } else { 0.0 };
                    let mut x = -step_x + offset_x;
                    while x < pw + step_x {
                        s.push_str(&format!(
                            "BT /F2 {} Tf {} {} {} {} {} {} Tm ({esc}) Tj ET\n",
                            rf(fsize),
                            rf(cs),
                            rf(sn),
                            rf(-sn),
                            rf(cs),
                            rf(x),
                            rf(y)
                        ));
                        x += step_x;
                    }
                    y += step_y;
                    row += 1;
                }
            } else {
                // Center text around (pw/2, ph/2) after rotation.
                let cx = pw * 0.5;
                let cy = ph * 0.5;
                let ox = -tw * 0.5;
                let oy = -fsize * 0.33;
                let tx = cx + ox * cs - oy * sn;
                let ty = cy + ox * sn + oy * cs;
                s.push_str(&format!(
                    "BT /F2 {} Tf {} {} {} {} {} {} Tm ({esc}) Tj ET\n",
                    rf(fsize),
                    rf(cs),
                    rf(sn),
                    rf(-sn),
                    rf(cs),
                    rf(tx),
                    rf(ty)
                ));
            }
            s.push_str("Q\n");
        }
        let cid = writer.add_stream("", s.as_bytes(), true);
        let res = format!(
            "<< /Font {}{} >>",
            fonts.resource_dict(),
            gs_resource_dict(&gs_map)
        );
        let pid = writer.add(
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}] /Resources {res} /Contents {cid} 0 R >>",
                rf(pw),
                rf(ph)
            )
            .into_bytes(),
        );
        page_ids.push(pid);
    }

    let kids: Vec<String> = page_ids.iter().map(|id| format!("{id} 0 R")).collect();
    writer.set(
        pages_id,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            page_ids.len()
        )
        .into_bytes(),
    );
    let cat_id = writer.add(format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").into_bytes());
    writer.finish(cat_id, None)
}

/// Build a Bates numbering overlay PDF.
#[allow(clippy::too_many_arguments)]
pub fn build_bates_pdf(
    page_sizes: &[(f64, f64)],
    prefix: &str,
    suffix: &str,
    start: u64,
    digits: usize,
    position: &str,
    font_size: f64,
    color: (f64, f64, f64),
    target_pages: &[usize],
) -> Vec<u8> {
    let fsize = font_size.clamp(6.0, 48.0);
    let pad = digits.clamp(1, 16);
    let pos = position.trim().to_ascii_lowercase();
    let mut seq = start;
    let mut items = Vec::new();

    for (idx, &(pw, ph)) in page_sizes.iter().enumerate() {
        let pnum = idx + 1;
        if !target_pages.contains(&pnum) {
            continue;
        }
        let label = format!("{prefix}{seq:0pad$}{suffix}");
        seq = seq.saturating_add(1);
        let tw = estimate_text_width(&label, fsize, true);
        let m = 28.0;
        let (x, y_top) = match pos.as_str() {
            "top-left" | "tl" => (m, m - fsize * 0.2),
            "top-center" | "tc" => ((pw - tw) * 0.5, m - fsize * 0.2),
            "top-right" | "tr" => (pw - tw - m, m - fsize * 0.2),
            "bottom-left" | "bl" => (m, ph - m - fsize),
            "bottom-center" | "bc" => ((pw - tw) * 0.5, ph - m - fsize),
            _ => (pw - tw - m, ph - m - fsize), // bottom-right default
        };
        items.push(OverlayItem {
            kind: "text".to_string(),
            page: pnum,
            x,
            y: y_top,
            w: tw + 12.0,
            h: fsize + 6.0,
            text: label,
            font_size: fsize,
            color,
            bg: None,
            opacity: 1.0,
            border: false,
            points: Vec::new(),
            angle: 0.0,
            tiled: false,
        });
    }
    build_overlay_pdf(page_sizes, &items)
}

/// Build a header/footer overlay PDF, expanding `{page}`, `{total}`, `{date}`, and `{file}` tokens.
#[allow(clippy::too_many_arguments)]
pub fn build_header_footer_pdf(
    page_sizes: &[(f64, f64)],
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
    date_str: &str,
    target_pages: &[usize],
) -> Vec<u8> {
    let total = page_sizes.len();
    let fsize = font_size.clamp(6.0, 36.0);
    let m = margin.clamp(12.0, 144.0);
    let expand = |tmpl: &str, pnum: usize| -> String {
        tmpl.replace("{page}", &pnum.to_string())
            .replace("{total}", &total.to_string())
            .replace("{date}", date_str)
            .replace("{file}", file_name)
    };

    let mut writer = PdfWriter::new();
    let fonts = writer.add_base_fonts();
    let pages_id = writer.alloc();
    let mut page_ids = Vec::with_capacity(total);

    for (idx, &(pw, ph)) in page_sizes.iter().enumerate() {
        let pnum = idx + 1;
        let mut s = String::new();
        if target_pages.contains(&pnum) {
            let hy = ph - m - fsize * 0.85;
            let fy = m;
            let slots = [
                (expand(hl, pnum), hy, 0),
                (expand(hc, pnum), hy, 1),
                (expand(hr, pnum), hy, 2),
                (expand(fl, pnum), fy, 0),
                (expand(fc, pnum), fy, 1),
                (expand(fr, pnum), fy, 2),
            ];
            for (txt, y, align) in slots {
                if txt.is_empty() {
                    continue;
                }
                let tw = estimate_text_width(&txt, fsize, false);
                let x = match align {
                    0 => m,
                    1 => (pw - tw) * 0.5,
                    _ => pw - m - tw,
                };
                draw_text(&mut s, "F1", fsize, x, y, color, &txt);
            }
        }
        let cid = writer.add_stream("", s.as_bytes(), true);
        let res = format!("<< /Font {} >>", fonts.resource_dict());
        let pid = writer.add(
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}] /Resources {res} /Contents {cid} 0 R >>",
                rf(pw),
                rf(ph)
            )
            .into_bytes(),
        );
        page_ids.push(pid);
    }

    let kids: Vec<String> = page_ids.iter().map(|id| format!("{id} 0 R")).collect();
    writer.set(
        pages_id,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            page_ids.len()
        )
        .into_bytes(),
    );
    let cat_id = writer.add(format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").into_bytes());
    writer.finish(cat_id, None)
}

/// Build an opaque redaction cover overlay PDF. Box tuple: `(page, x_top, y_top, w, h, label)`.
pub fn build_redaction_cover_pdf(
    page_sizes: &[(f64, f64)],
    boxes: &[(usize, f64, f64, f64, f64, String)],
    color: (f64, f64, f64),
    label_color: (f64, f64, f64),
) -> Vec<u8> {
    let mut writer = PdfWriter::new();
    let fonts = writer.add_base_fonts();
    let pages_id = writer.alloc();
    let mut page_ids = Vec::with_capacity(page_sizes.len());

    for (idx, &(pw, ph)) in page_sizes.iter().enumerate() {
        let pnum = idx + 1;
        let mut s = String::new();
        for (bp, x, y_top, w, h, label) in boxes {
            if *bp != pnum {
                continue;
            }
            let py = ph - *y_top - *h;
            draw_rect_fill(&mut s, *x, py, w.max(2.0), h.max(2.0), color);
            if !label.is_empty() && *w >= 18.0 && *h >= 7.0 {
                let ls = (*h * 0.52).clamp(5.0, 10.0);
                let tw = estimate_text_width(label, ls, false);
                let tx = *x + ((*w - tw) * 0.5).max(2.0);
                let ty = py + (*h - ls * 0.72) * 0.5;
                draw_text(&mut s, "F2", ls, tx, ty, label_color, label);
            }
        }
        let cid = writer.add_stream("", s.as_bytes(), true);
        let res = format!("<< /Font {} >>", fonts.resource_dict());
        let pid = writer.add(
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}] /Resources {res} /Contents {cid} 0 R >>",
                rf(pw),
                rf(ph)
            )
            .into_bytes(),
        );
        page_ids.push(pid);
    }

    let kids: Vec<String> = page_ids.iter().map(|id| format!("{id} 0 R")).collect();
    writer.set(
        pages_id,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            page_ids.len()
        )
        .into_bytes(),
    );
    let cat_id = writer.add(format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").into_bytes());
    writer.finish(cat_id, None)
}

/// Build a solid background color PDF matching `page_sizes` (useful for `qpdf --underlay`).
pub fn build_solid_bg_pdf(page_sizes: &[(f64, f64)], color: (f64, f64, f64)) -> Vec<u8> {
    let mut writer = PdfWriter::new();
    let pages_id = writer.alloc();
    let mut page_ids = Vec::with_capacity(page_sizes.len());

    for &(pw, ph) in page_sizes {
        let mut s = String::new();
        draw_rect_fill(&mut s, 0.0, 0.0, pw, ph, color);
        let cid = writer.add_stream("", s.as_bytes(), true);
        let pid = writer.add(
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}] /Resources << >> /Contents {cid} 0 R >>",
                rf(pw),
                rf(ph)
            )
            .into_bytes(),
        );
        page_ids.push(pid);
    }

    let kids: Vec<String> = page_ids.iter().map(|id| format!("{id} 0 R")).collect();
    writer.set(
        pages_id,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            page_ids.len()
        )
        .into_bytes(),
    );
    let cat_id = writer.add(format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").into_bytes());
    writer.finish(cat_id, None)
}

// ---------------------------------------------------------------------------
// Showcase 6-Page Editorial Demo PDF
// ---------------------------------------------------------------------------

/// Generate the showcase 6-page "codename:rusty pdf" specimen PDF featuring Swiss
/// typography, budget table & vector bar chart, clearly synthetic PII redaction sandbox,
/// hierarchical spec headings + sticky note, interactive AcroForm fields, imposition
/// specimen + vector matrix, bookmark outlines, metadata, and XMP stream.
pub fn build_demo_pdf() -> Vec<u8> {
    let (pw, ph) = (612.0, 792.0);
    let ink = (0.090, 0.086, 0.078);       // #171614
    let muted = (0.392, 0.380, 0.353);     // #64615A
    let subtle = (0.58, 0.56, 0.52);
    let rule = (0.87, 0.85, 0.81);         // #DDD9CF
    let paper_tint = (0.965, 0.953, 0.929);// #F6F3ED
    let accent = (0.851, 0.306, 0.157);    // #D94E28 vermilion
    let sage = (0.180, 0.435, 0.369);      // #2E6F5E
    let slate = (0.231, 0.384, 0.569);     // #3B6291
    let ochre = (0.722, 0.525, 0.176);     // #B8862D
    let amber_bg = (0.992, 0.957, 0.882);  // #FDF4E1
    let white = (1.0, 1.0, 1.0);

    let mut w = PdfWriter::new();
    let fonts = w.add_base_fonts();
    let pages_id = w.alloc();

    let chrome = |s: &mut String, section: &str, pnum: usize| {
        draw_rect_fill(s, 0.0, ph - 6.0, pw, 6.0, accent);
        draw_text(s, "F5", 7.5, 48.0, ph - 34.0, muted, "CODENAME:RUSTY PDF");
        draw_text(s, "F3", 7.5, 170.0, ph - 34.0, subtle, section);
        draw_line(s, 48.0, ph - 44.0, pw - 48.0, ph - 44.0, 0.6, rule);
        draw_line(s, 48.0, 42.0, pw - 48.0, 42.0, 0.6, rule);
        draw_text(s, "F3", 7.5, 48.0, 28.0, subtle, "ARCHITECTURE & FORENSIC SPEC  //  REV 1.0");
        let pg = format!("Page {pnum} of 6");
        let pgw = estimate_text_width(&pg, 7.5, true);
        draw_text(s, "F5", 7.5, pw - 48.0 - pgw, 28.0, ink, &pg);
    };

    // ----- PAGE 1: Cover & Executive Overview -----
    let mut p1 = String::new();
    draw_rect_fill(&mut p1, 0.0, ph - 12.0, pw, 12.0, accent);
    draw_rect_fill(&mut p1, 0.0, 0.0, 14.0, ph, ink);
    draw_text(&mut p1, "F5", 8.5, 54.0, ph - 68.0, accent, "TECHNICAL SPECIMEN  \u{00B7}  REV 1.0  \u{00B7}  ZERO-DEPENDENCY RUST");
    draw_line(&mut p1, 54.0, ph - 82.0, pw - 48.0, ph - 82.0, 0.8, rule);

    draw_text(&mut p1, "F1", 34.0, 52.0, ph - 138.0, muted, "codename:");
    draw_text(&mut p1, "F2", 62.0, 50.0, ph - 196.0, ink, "rusty pdf");
    draw_text(&mut p1, "F4", 16.0, 54.0, ph - 228.0, muted, "Architecture, Forensic Audit, Table Extraction & Vector Studio");

    // 3-column metrics strip
    let metrics = [
        ("0", "EXTERNAL CRATES", "Pure std Rust core"),
        ("PDF 1.7", "WRITER / PARSER", "Classic & ObjStm tolerant"),
        ("6 PAGES", "SPECIMEN DECK", "Tables, PII, Forms, Spec"),
    ];
    let strip_y = ph - 318.0;
    draw_rect_fill(&mut p1, 54.0, strip_y, pw - 102.0, 66.0, paper_tint);
    draw_line(&mut p1, 54.0, strip_y + 66.0, pw - 48.0, strip_y + 66.0, 1.4, ink);
    draw_line(&mut p1, 54.0, strip_y, pw - 48.0, strip_y, 0.6, rule);
    for (i, (val, lbl, sub)) in metrics.iter().enumerate() {
        let bx = 70.0 + i as f64 * 168.0;
        if i > 0 {
            draw_line(&mut p1, bx - 16.0, strip_y + 12.0, bx - 16.0, strip_y + 54.0, 0.6, rule);
        }
        draw_text(&mut p1, "F2", 20.0, bx, strip_y + 38.0, if i == 0 { accent } else { ink }, val);
        draw_text(&mut p1, "F5", 7.0, bx, strip_y + 23.0, muted, lbl);
        draw_text(&mut p1, "F1", 8.0, bx, strip_y + 11.0, subtle, sub);
    }

    // Executive overview copy
    draw_text(&mut p1, "F5", 8.0, 54.0, ph - 354.0, accent, "EXECUTIVE OVERVIEW");
    let intro = "This specimen document exercises every capability of codename:rusty pdf in a single self-contained file. It ships structured tabular financial data (Page 2), a clearly labeled synthetic PII redaction sandbox (Page 3), hierarchical specification headings with an embedded note annotation (Page 4), interactive AcroForm fields (Page 5), and a print imposition & typography showcase (Page 6).";
    for (i, line) in wrap_text(intro, pw - 102.0, 10.5).iter().enumerate() {
        draw_text(&mut p1, "F1", 10.5, 54.0, ph - 374.0 - i as f64 * 15.5, ink, line);
    }

    // Vector architecture diagram
    let dy = 212.0;
    draw_text(&mut p1, "F5", 8.0, 54.0, dy + 118.0, accent, "SYSTEM PIPELINE ARCHITECTURE");
    draw_rect_fill(&mut p1, 54.0, dy, pw - 102.0, 108.0, white);
    draw_rect_stroke(&mut p1, 54.0, dy, pw - 102.0, 108.0, 0.8, rule);
    let boxes = [
        (72.0, dy + 30.0, 96.0, 48.0, "INPUT PDF", "Classic / ObjStm", ink, white),
        (196.0, dy + 30.0, 104.0, 48.0, "RUST PARSER", "Flate / Lexer / AST", accent, white),
        (328.0, dy + 54.0, 100.0, 34.0, "CONTENT OPS", "Replace & Recolor", paper_tint, ink),
        (328.0, dy + 14.0, 100.0, 34.0, "FORENSIC X-RAY", "PII & Risk Flags", paper_tint, ink),
        (454.0, dy + 30.0, 92.0, 48.0, "STUDIO UI", "REST + Canvas", sage, white),
    ];
    for (bx, by, bw, bh, title, sub, fill, fg) in boxes {
        draw_rect_fill(&mut p1, bx, by, bw, bh, fill);
        if fill == paper_tint {
            draw_rect_stroke(&mut p1, bx, by, bw, bh, 0.8, rule);
        }
        let tc = fg;
        let sc = if fill == paper_tint { muted } else { (0.94, 0.92, 0.90) };
        let ty = by + bh * 0.54;
        let sy = by + bh * 0.24;
        draw_text(&mut p1, "F5", 7.2, bx + 8.0, ty, tc, title);
        draw_text(&mut p1, "F1", 6.8, bx + 8.0, sy, sc, sub);
    }
    // Arrows
    let arrow = |s: &mut String, x1: f64, y1: f64, x2: f64, y2: f64| {
        draw_line(s, x1, y1, x2, y2, 1.0, muted);
        s.push_str(&format!(
            "{} rg {} {} m {} {} l {} {} l f\n",
            cfmt(muted),
            rf(x2),
            rf(y2),
            rf(x2 - 5.0),
            rf(y2 + 2.8),
            rf(x2 - 5.0),
            rf(y2 - 2.8)
        ));
    };
    arrow(&mut p1, 168.0, dy + 54.0, 196.0, dy + 54.0);
    arrow(&mut p1, 300.0, dy + 60.0, 328.0, dy + 71.0);
    arrow(&mut p1, 300.0, dy + 48.0, 328.0, dy + 31.0);
    arrow(&mut p1, 428.0, dy + 71.0, 454.0, dy + 60.0);
    arrow(&mut p1, 428.0, dy + 31.0, 454.0, dy + 48.0);

    // Contents index + clickable URI link
    draw_text(&mut p1, "F5", 8.0, 54.0, 178.0, accent, "SPECIMEN CONTENTS");
    let toc_lines = [
        ("02", "Q4 Engineering Budget Table & Vector Variance Chart"),
        ("03", "Redaction Sandbox  —  Synthetic PII Test Corpus"),
        ("04", "Engineering Specification  —  Auto-TOC & Sticky Note"),
        ("05", "Interactive AcroForm Onboarding Form (Fillable Widgets)"),
        ("06", "Print Imposition, Crop Marks & Typography Specimen"),
    ];
    for (i, (num, title)) in toc_lines.iter().enumerate() {
        let yy = 158.0 - i as f64 * 16.5;
        draw_text(&mut p1, "F5", 8.5, 54.0, yy, accent, num);
        draw_text(&mut p1, "F1", 9.0, 78.0, yy, ink, title);
    }

    draw_line(&mut p1, 54.0, 62.0, pw - 48.0, 62.0, 0.6, rule);
    draw_text(&mut p1, "F3", 7.8, 54.0, 44.0, muted, "Reference runtime:");
    draw_text(&mut p1, "F5", 7.8, 150.0, 44.0, slate, "https://github.com/rust-lang/rust");
    draw_line(&mut p1, 150.0, 42.0, 304.0, 42.0, 0.6, slate);
    let p1_pg = "Page 1 of 6";
    let p1_pgw = estimate_text_width(p1_pg, 7.5, true);
    draw_text(&mut p1, "F5", 7.5, pw - 48.0 - p1_pgw, 44.0, ink, p1_pg);

    // ----- PAGE 2: Q4 Budget Table & Vector Bar Chart -----
    let mut p2 = String::new();
    chrome(&mut p2, "//  01  Q4 BUDGET & VARIANCE", 2);
    draw_text(&mut p2, "F2", 22.0, 48.0, ph - 88.0, ink, "Q4 Engineering Budget");
    draw_text(&mut p2, "F1", 10.0, 48.0, ph - 108.0, muted, "Aligned financial ledger designed for clean CSV, TSV, and Markdown table extraction.");

    let col_x = [48.0, 198.0, 318.0, 404.0, 488.0, 564.0];
    let headers = ["Department", "Owner", "Budget", "Actual", "Variance"];
    let tbl_top = ph - 134.0;
    let row_h = 26.0;
    draw_rect_fill(&mut p2, col_x[0], tbl_top - row_h, col_x[5] - col_x[0], row_h, ink);
    for (ci, h) in headers.iter().enumerate() {
        draw_text(&mut p2, "F2", 8.5, col_x[ci] + 8.0, tbl_top - 17.0, white, h);
    }

    let rows: [(&str, &str, &str, &str, &str, f64, f64); 8] = [
        ("Core Runtime", "A. Vance", "$140,000", "$132,400", "-$7,600", 140.0, 132.4),
        ("Parser & Codecs", "M. Sato", "$95,000", "$91,800", "-$3,200", 95.0, 91.8),
        ("Security Audit", "R. Okafor", "$80,000", "$86,500", "+$6,500", 80.0, 86.5),
        ("Studio Interface", "L. Chen", "$110,000", "$104,200", "-$5,800", 110.0, 104.2),
        ("QA Automation", "D. Novak", "$62,000", "$58,900", "-$3,100", 62.0, 58.9),
        ("Print Engine", "S. Patel", "$48,000", "$45,600", "-$2,400", 48.0, 45.6),
        ("Docs & Spec", "E. Morales", "$34,000", "$33,100", "-$900", 34.0, 33.1),
        ("Infrastructure", "K. Lindqvist", "$76,000", "$79,200", "+$3,200", 76.0, 79.2),
    ];

    for (ri, (dept, owner, bud, act, var, _, _)) in rows.iter().enumerate() {
        let ry = tbl_top - (ri as f64 + 2.0) * row_h;
        if ri % 2 == 1 {
            draw_rect_fill(&mut p2, col_x[0], ry, col_x[5] - col_x[0], row_h, paper_tint);
        }
        draw_line(&mut p2, col_x[0], ry, col_x[5], ry, 0.5, rule);
        draw_text(&mut p2, "F2", 8.5, col_x[0] + 8.0, ry + 9.0, ink, dept);
        draw_text(&mut p2, "F1", 8.5, col_x[1] + 8.0, ry + 9.0, muted, owner);
        draw_text(&mut p2, "F3", 8.5, col_x[2] + 8.0, ry + 9.0, ink, bud);
        draw_text(&mut p2, "F3", 8.5, col_x[3] + 8.0, ry + 9.0, ink, act);
        let vc = if var.starts_with('+') { accent } else { sage };
        draw_text(&mut p2, "F5", 8.5, col_x[4] + 8.0, ry + 9.0, vc, var);
    }
    let tot_y = tbl_top - 10.0 * row_h;
    draw_rect_fill(&mut p2, col_x[0], tot_y, col_x[5] - col_x[0], row_h, (0.93, 0.91, 0.87));
    draw_line(&mut p2, col_x[0], tot_y + row_h, col_x[5], tot_y + row_h, 1.0, ink);
    draw_line(&mut p2, col_x[0], tot_y, col_x[5], tot_y, 1.2, ink);
    draw_text(&mut p2, "F2", 9.0, col_x[0] + 8.0, tot_y + 9.0, ink, "Total Q4");
    draw_text(&mut p2, "F1", 8.5, col_x[1] + 8.0, tot_y + 9.0, muted, "8 Teams");
    draw_text(&mut p2, "F5", 8.5, col_x[2] + 8.0, tot_y + 9.0, ink, "$645,000");
    draw_text(&mut p2, "F5", 8.5, col_x[3] + 8.0, tot_y + 9.0, ink, "$631,700");
    draw_text(&mut p2, "F5", 8.5, col_x[4] + 8.0, tot_y + 9.0, sage, "-$13,300");

    // Vertical gridlines
    for &cx in &col_x {
        draw_line(&mut p2, cx, tot_y, cx, tbl_top, 0.4, rule);
    }

    // Vector Bar Chart: Budget vs Actual ($K)
    draw_text(&mut p2, "F5", 8.0, 48.0, 344.0, accent, "BUDGET VS. ACTUAL SPEND ($K USD)");
    // Legend
    draw_rect_fill(&mut p2, 398.0, 343.0, 10.0, 8.0, (0.76, 0.74, 0.70));
    draw_text(&mut p2, "F1", 7.8, 412.0, 344.0, muted, "Budget");
    draw_rect_fill(&mut p2, 464.0, 343.0, 10.0, 8.0, accent);
    draw_text(&mut p2, "F1", 7.8, 478.0, 344.0, muted, "Actual");

    let chart_x = 82.0;
    let chart_y = 112.0;
    let chart_w = 480.0;
    let chart_h = 200.0;
    let max_val = 160.0;
    for step in 0..=4 {
        let val = step as f64 * 40.0;
        let gy = chart_y + (val / max_val) * chart_h;
        draw_line(&mut p2, chart_x, gy, chart_x + chart_w, gy, 0.45, rule);
        draw_text(&mut p2, "F3", 7.0, 48.0, gy - 2.5, subtle, &format!("${val:.0}k"));
    }
    draw_line(&mut p2, chart_x, chart_y, chart_x + chart_w, chart_y, 0.9, ink);
    let slot_w = chart_w / rows.len() as f64;
    let short_names = ["Core", "Parser", "Audit", "UI", "QA", "Print", "Docs", "Infra"];
    for (i, (_, _, _, _, _, bv, av)) in rows.iter().enumerate() {
        let sx = chart_x + i as f64 * slot_w + 10.0;
        let bh = (*bv / max_val) * chart_h;
        let ah = (*av / max_val) * chart_h;
        draw_rect_fill(&mut p2, sx, chart_y, 16.0, bh, (0.76, 0.74, 0.70));
        draw_rect_fill(&mut p2, sx + 18.0, chart_y, 16.0, ah, if av > bv { accent } else { sage });
        draw_text(&mut p2, "F3", 7.0, sx + 2.0, chart_y + ah.max(bh) + 4.0, muted, &format!("{av:.0}"));
        draw_text(&mut p2, "F1", 7.5, sx + 3.0, chart_y - 14.0, ink, short_names[i]);
    }
    draw_text(&mut p2, "F1", 8.5, 48.0, 72.0, muted, "Summary: Total spend landed 2.1% under Q4 allocation. Security Audit variance reflects fuzzing & pen-test expansion.");

    // ----- PAGE 3: Redaction Sandbox (Synthetic PII) -----
    let mut p3 = String::new();
    chrome(&mut p3, "//  02  REDACTION SANDBOX", 3);
    draw_text(&mut p3, "F2", 22.0, 48.0, ph - 88.0, ink, "Redaction Sandbox");
    draw_text(&mut p3, "F1", 10.0, 48.0, ph - 108.0, muted, "Run PII Scan to auto-detect synthetic identifiers, then execute true burn-in redaction.");

    // Warning banner
    draw_rect_fill(&mut p3, 48.0, ph - 166.0, pw - 96.0, 42.0, amber_bg);
    draw_rect_stroke(&mut p3, 48.0, ph - 166.0, pw - 96.0, 42.0, 1.0, ochre);
    draw_rect_fill(&mut p3, 48.0, ph - 166.0, 5.0, 42.0, ochre);
    draw_text(&mut p3, "F5", 8.5, 62.0, ph - 142.0, (0.48, 0.30, 0.04), "[SYNTHETIC TEST DATA ONLY — ALL VALUES BELOW ARE FAKE]");
    draw_text(&mut p3, "F1", 8.5, 62.0, ph - 156.0, (0.48, 0.30, 0.04), "No real individuals, accounts, credentials, or secrets appear anywhere in this specimen.");

    // Two-column dossier cards
    let fields_left = [
        ("PRIMARY EMAIL [SYNTHETIC]", "alice.vance@example.invalid"),
        ("SECONDARY EMAIL [SYNTHETIC]", "sec-ops@demo.invalid"),
        ("PHONE NUMBER [SYNTHETIC]", "(555) 019-2834"),
        ("MOBILE NUMBER [SYNTHETIC]", "+1 555-014-8821"),
        ("SOCIAL SECURITY [SYNTHETIC]", "123-45-6789"),
    ];
    let fields_right = [
        ("TEST CARD (LUHN) [SYNTHETIC]", "4242 4242 4242 4242"),
        ("DOC IPV4 (RFC 5737) [SYNTHETIC]", "192.0.2.42"),
        ("BACKUP IPV4 [SYNTHETIC]", "198.51.100.17"),
        ("FAKE API KEY [SYNTHETIC]", "sk-rustyTest0000000000000000demo"),
    ];

    for (i, (label, val)) in fields_left.iter().enumerate() {
        let cy = ph - 236.0 - i as f64 * 62.0;
        draw_rect_fill(&mut p3, 48.0, cy, 248.0, 50.0, paper_tint);
        draw_rect_stroke(&mut p3, 48.0, cy, 248.0, 50.0, 0.6, rule);
        draw_text(&mut p3, "F5", 6.8, 60.0, cy + 34.0, subtle, label);
        draw_text(&mut p3, "F5", 10.5, 60.0, cy + 14.0, ink, val);
    }
    for (i, (label, val)) in fields_right.iter().enumerate() {
        let cy = ph - 236.0 - i as f64 * 62.0;
        draw_rect_fill(&mut p3, 316.0, cy, 248.0, 50.0, paper_tint);
        draw_rect_stroke(&mut p3, 316.0, cy, 248.0, 50.0, 0.6, rule);
        draw_text(&mut p3, "F5", 6.8, 328.0, cy + 34.0, subtle, label);
        draw_text(&mut p3, "F5", 9.6, 328.0, cy + 14.0, ink, val);
    }
    // Wide JWT token card
    let jwt_y = ph - 236.0 - 4.0 * 62.0;
    draw_rect_fill(&mut p3, 316.0, jwt_y, 248.0, 50.0, paper_tint);
    draw_rect_stroke(&mut p3, 316.0, jwt_y, 248.0, 50.0, 0.6, rule);
    draw_text(&mut p3, "F5", 6.8, 328.0, jwt_y + 34.0, subtle, "FAKE JWT TOKEN [SYNTHETIC]");
    draw_text(&mut p3, "F3", 6.4, 328.0, jwt_y + 16.0, ink, "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJkZW1vIn0.demoSigValue123456");

    // Sanitization workflow box
    let wf_y = 92.0;
    draw_text(&mut p3, "F5", 8.0, 48.0, wf_y + 146.0, accent, "TRUE REDACTION VERIFICATION CHECKLIST");
    draw_rect_fill(&mut p3, 48.0, wf_y, pw - 96.0, 134.0, white);
    draw_rect_stroke(&mut p3, 48.0, wf_y, pw - 96.0, 134.0, 0.8, rule);
    let steps = [
        ("01", "Scan & Stage", "Detect synthetic SSN, email, phone, card, IP, API key, and JWT patterns."),
        ("02", "Burn-In Mode", "Rasterize target page at high DPI, erase underlying glyphs, composite black bars."),
        ("03", "Scrub Metadata", "Remove /Info, /Metadata XMP, annotations, and stale incremental revisions."),
        ("04", "Re-Verify", "Search PDF text layer after redaction to confirm zero leaked strings remain."),
    ];
    for (i, (num, title, desc)) in steps.iter().enumerate() {
        let sy = wf_y + 104.0 - i as f64 * 29.0;
        draw_rect_fill(&mut p3, 62.0, sy - 2.0, 22.0, 16.0, ink);
        draw_text(&mut p3, "F5", 7.8, 68.0, sy + 3.0, white, num);
        draw_text(&mut p3, "F2", 9.0, 96.0, sy + 3.0, ink, title);
        draw_text(&mut p3, "F1", 8.6, 188.0, sy + 3.0, muted, desc);
    }

    // ----- PAGE 4: Engineering Specification (Auto-TOC + Sticky Note Annotation) -----
    let mut p4 = String::new();
    chrome(&mut p4, "//  03  ENGINEERING SPECIFICATION", 4);
    let mut cy = ph - 90.0;
    draw_text(&mut p4, "F2", 20.0, 48.0, cy, ink, "1. Architecture Overview");
    draw_line(&mut p4, 48.0, cy - 8.0, pw - 48.0, cy - 8.0, 1.0, accent);
    cy -= 30.0;
    let b1 = "codename:rusty pdf separates pure-Rust structural manipulation from optional system rasterizers. The core crate compiles with zero external dependencies against Rust std only, while gracefully delegating high-resolution rendering, linearization, and encryption to qpdf and poppler when installed.";
    for line in wrap_text(b1, 444.0, 9.8) {
        draw_text(&mut p4, "F1", 9.8, 48.0, cy, ink, &line);
        cy -= 14.5;
    }

    cy -= 14.0;
    draw_text(&mut p4, "F2", 14.0, 48.0, cy, ink, "1.1 Zero-Dependency Parser");
    cy -= 19.0;
    let b2 = "The parser combines a classic xref and trailer walker with a resilient full-file indirect object scanner and PDF 1.5+ ObjStm extractor. Embedded RFC 1950/1951 DEFLATE decompression supports stored, fixed Huffman, and dynamic Huffman blocks alongside PNG Predictor 10-15 unfiltering.";
    for line in wrap_text(b2, 444.0, 9.5) {
        draw_text(&mut p4, "F1", 9.5, 48.0, cy, muted, &line);
        cy -= 13.8;
    }

    cy -= 12.0;
    draw_text(&mut p4, "F2", 14.0, 48.0, cy, ink, "1.2 Content Stream Engine");
    cy -= 19.0;
    let b3 = "Every page content stream can be tokenized into human-readable operators for Developer X-Ray inspection, patched in-place for literal text search-and-replace across Tj/TJ strings, recolored for dark-invert/sepia/ink-saver/grayscale exports, or stripped of invisible OCR text layers (3 Tr).";
    for line in wrap_text(b3, 444.0, 9.5) {
        draw_text(&mut p4, "F1", 9.5, 48.0, cy, muted, &line);
        cy -= 13.8;
    }

    cy -= 20.0;
    draw_text(&mut p4, "F2", 20.0, 48.0, cy, ink, "2. Security & Forensic Pipeline");
    draw_line(&mut p4, 48.0, cy - 8.0, pw - 48.0, cy - 8.0, 1.0, accent);
    cy -= 30.0;
    draw_text(&mut p4, "F2", 14.0, 48.0, cy, ink, "2.1 True Burn-In Redaction");
    cy -= 19.0;
    let b4 = "Visual overlays alone never delete underlying PDF text. True burn-in redaction stamps opaque cover bars, rasterizes only the affected pages at configurable DPI, reconstructs clean image-only pages, and purges residual object streams and text coordinates.";
    for line in wrap_text(b4, 444.0, 9.5) {
        draw_text(&mut p4, "F1", 9.5, 48.0, cy, muted, &line);
        cy -= 13.8;
    }

    cy -= 12.0;
    draw_text(&mut p4, "F2", 14.0, 48.0, cy, ink, "2.2 Risk Flag Heuristics");
    cy -= 19.0;
    let b5 = "Forensic Audit inspects trailer and object dictionaries for active or hidden structures including JavaScript, OpenAction, AA, Launch, URI links, EmbeddedFiles, AcroForm, XFA, encryption, and incremental revision history (multiple %%EOF markers).";
    for line in wrap_text(b5, 444.0, 9.5) {
        draw_text(&mut p4, "F1", 9.5, 48.0, cy, muted, &line);
        cy -= 13.8;
    }

    // Callout panel at bottom
    draw_rect_fill(&mut p4, 48.0, 74.0, pw - 96.0, 68.0, paper_tint);
    draw_rect_fill(&mut p4, 48.0, 74.0, 4.0, 68.0, sage);
    draw_rect_stroke(&mut p4, 48.0, 74.0, pw - 96.0, 68.0, 0.6, rule);
    draw_text(&mut p4, "F5", 8.0, 64.0, 122.0, sage, "NOTE: STICKY ANNOTATION & AUTO-TOC");
    draw_text(&mut p4, "F1", 8.8, 64.0, 105.0, ink, "This page contains a real PDF /Text sticky note annotation in the right margin and graduated");
    draw_text(&mut p4, "F1", 8.8, 64.0, 91.0, ink, "20pt / 14pt headings so Auto-TOC synthesis and Forensic Audit both exercise live metadata.");

    // Margin marker label near sticky note anchor (x=518, y_top=140 -> pdf_y=652)
    draw_text(&mut p4, "F3", 6.5, 506.0, 616.0, subtle, "Sticky Note");
    draw_text(&mut p4, "F3", 6.5, 506.0, 606.0, subtle, "(Annotation)");

    // ----- PAGE 5: Interactive AcroForm Onboarding Form -----
    let mut p5 = String::new();
    chrome(&mut p5, "//  04  INTERACTIVE ACROFORM", 5);
    draw_text(&mut p5, "F2", 22.0, 48.0, ph - 88.0, ink, "Operator Onboarding Form");
    draw_text(&mut p5, "F1", 10.0, 48.0, ph - 108.0, muted, "Real fillable PDF /AcroForm text fields and checkboxes. Edit via Form Inspector or viewer.");

    draw_rect_fill(&mut p5, 48.0, 118.0, pw - 96.0, 534.0, paper_tint);
    draw_rect_stroke(&mut p5, 48.0, 118.0, pw - 96.0, 534.0, 0.8, rule);
    draw_text(&mut p5, "F5", 8.0, 72.0, 624.0, accent, "SECTION A  \u{00B7}  IDENTITY & ACCESS");
    draw_line(&mut p5, 72.0, 616.0, pw - 72.0, 616.0, 0.6, rule);

    // Field labels matching AcroForm widget rectangles
    draw_text(&mut p5, "F2", 9.0, 72.0, 594.0, ink, "Full Name");
    draw_text(&mut p5, "F2", 9.0, 318.0, 594.0, ink, "Badge ID");
    draw_text(&mut p5, "F2", 9.0, 72.0, 526.0, ink, "Work Email (synthetic)");
    draw_text(&mut p5, "F2", 9.0, 72.0, 458.0, ink, "Department");
    draw_text(&mut p5, "F2", 9.0, 72.0, 386.0, ink, "Security Notes / Clearance Scope");

    draw_text(&mut p5, "F5", 8.0, 72.0, 268.0, accent, "SECTION B  \u{00B7}  COMPLIANCE ACKNOWLEDGEMENTS");
    draw_line(&mut p5, 72.0, 260.0, pw - 72.0, 260.0, 0.6, rule);

    draw_text(&mut p5, "F1", 9.5, 102.0, 229.0, ink, "I agree to handle exported PDFs under zero-trust retention rules.");
    draw_text(&mut p5, "F1", 9.5, 102.0, 193.0, ink, "Enable immutable SHA-256 snapshot audit log for this workspace.");
    draw_text(&mut p5, "F1", 9.5, 102.0, 157.0, ink, "Hardware security key provisioned for document signing workflows.");

    draw_text(&mut p5, "F3", 7.8, 48.0, 88.0, subtle, "Form Hint: Click 'Load Fields' in Data > Forms to inspect, fill, or flatten these AcroForm widgets.");

    // ----- PAGE 6: Print Imposition, Crop Marks & Typography Specimen -----
    let mut p6 = String::new();
    chrome(&mut p6, "//  05  TYPOGRAPHY & PRINT SPECIMEN", 6);
    // Corner crop marks
    let cm_len = 22.0;
    let inset = 20.0;
    let crop_marks = [
        (inset, ph - inset - cm_len, inset, ph - inset - 6.0),
        (inset, ph - inset, inset + cm_len, ph - inset),
        (pw - inset - cm_len, ph - inset, pw - inset, ph - inset),
        (pw - inset, ph - inset - cm_len, pw - inset, ph - inset - 6.0),
        (inset, inset + cm_len, inset, inset + 6.0),
        (inset, inset, inset + cm_len, inset),
        (pw - inset - cm_len, inset, pw - inset, inset),
        (pw - inset, inset + cm_len, pw - inset, inset + 6.0),
    ];
    for (x1, y1, x2, y2) in crop_marks {
        draw_line(&mut p6, x1, y1, x2, y2, 0.5, muted);
    }

    draw_text(&mut p6, "F2", 22.0, 48.0, ph - 88.0, ink, "Typography & Print Specimen");
    draw_text(&mut p6, "F1", 10.0, 48.0, ph - 108.0, muted, "Base-14 Type1 font metrics, palette swatches, crop marks, and vector matrix verification.");

    // Typeface scale
    let specimens = [
        ("F2", 24.0, ink, "Helvetica-Bold 24pt — AaBbCc 0123456789"),
        ("F1", 16.0, ink, "Helvetica 16pt — Crisp technical Swiss sans-serif."),
        ("F6", 12.0, muted, "Helvetica-Oblique 12pt — Editorial captions and marginalia."),
        ("F4", 13.0, ink, "Times-Roman 13pt — Archival serif specimen for legal filings."),
        ("F3", 10.0, ink, "Courier 10pt — 0000000000 65535 f  // xref offsets"),
        ("F5", 9.0, accent, "Courier-Bold 9pt — SHA-256: e3b0c442...991b7852b855"),
    ];
    let mut ty = ph - 156.0;
    for (font, sz, col, sample) in specimens {
        draw_text(&mut p6, font, sz, 48.0, ty, col, sample);
        draw_line(&mut p6, 48.0, ty - 7.0, pw - 48.0, ty - 7.0, 0.4, rule);
        ty -= sz * 1.45 + 10.0;
    }

    // Color swatches
    draw_text(&mut p6, "F5", 8.0, 48.0, 366.0, accent, "EDITORIAL PALETTE SWATCHES");
    let swatches = [
        ("INK", "#171614", ink),
        ("VERMILION", "#D94E28", accent),
        ("SAGE", "#2E6F5E", sage),
        ("SLATE", "#3B6291", slate),
        ("OCHRE", "#B8862D", ochre),
        ("PAPER", "#F6F3ED", paper_tint),
    ];
    for (i, (name, hex, col)) in swatches.iter().enumerate() {
        let sx = 48.0 + i as f64 * 87.5;
        draw_rect_fill(&mut p6, sx, 304.0, 78.0, 50.0, *col);
        draw_rect_stroke(&mut p6, sx, 304.0, 78.0, 50.0, 0.5, rule);
        draw_text(&mut p6, "F5", 7.0, sx, 292.0, ink, name);
        draw_text(&mut p6, "F3", 7.0, sx, 281.0, subtle, hex);
    }

    // Deterministic 21x21 QR-like vector matrix
    let mx = 48.0;
    let my = 104.0;
    let cell = 6.5;
    draw_rect_fill(&mut p6, mx - 8.0, my - 8.0, 21.0 * cell + 16.0, 21.0 * cell + 16.0, white);
    draw_rect_stroke(&mut p6, mx - 8.0, my - 8.0, 21.0 * cell + 16.0, 21.0 * cell + 16.0, 0.8, rule);
    let draw_finder = |s: &mut String, gx: usize, gy: usize| {
        for r in 0..7 {
            for c in 0..7 {
                let outer = r == 0 || r == 6 || c == 0 || c == 6;
                let inner = r >= 2 && r <= 4 && c >= 2 && c <= 4;
                if outer || inner {
                    draw_rect_fill(
                        s,
                        mx + (gx + c) as f64 * cell,
                        my + (20 - (gy + r)) as f64 * cell,
                        cell,
                        cell,
                        ink,
                    );
                }
            }
        }
    };
    draw_finder(&mut p6, 0, 0);
    draw_finder(&mut p6, 14, 0);
    draw_finder(&mut p6, 0, 14);
    let mut seed: u32 = 0xC0DE_CAFE;
    for r in 0..21usize {
        for c in 0..21usize {
            let in_tl = r < 8 && c < 8;
            let in_tr = r < 8 && c >= 13;
            let in_bl = r >= 13 && c < 8;
            if in_tl || in_tr || in_bl {
                continue;
            }
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if (seed >> 24) & 1 == 1 {
                draw_rect_fill(
                    &mut p6,
                    mx + c as f64 * cell,
                    my + (20 - r) as f64 * cell,
                    cell,
                    cell,
                    ink,
                );
            }
        }
    }
    draw_text(&mut p6, "F5", 7.0, mx, my - 22.0, muted, "DEMO SPECIMEN MATRIX (VECTOR)");

    // Signature block & bezier curve
    draw_text(&mut p6, "F5", 8.0, 236.0, 224.0, accent, "SPECIMEN APPROVAL");
    draw_rect_fill(&mut p6, 236.0, 108.0, 328.0, 104.0, paper_tint);
    draw_rect_stroke(&mut p6, 236.0, 108.0, 328.0, 104.0, 0.7, rule);
    p6.push_str(&format!(
        "q 1.8 w 1 J 1 j {} RG 262 152 m 278 190 292 140 306 168 c 318 192 326 144 344 162 c 360 176 382 150 408 164 c 424 172 440 154 456 158 c S Q\n",
        cfmt(ink)
    ));
    draw_line(&mut p6, 256.0, 144.0, 540.0, 144.0, 0.7, muted);
    draw_text(&mut p6, "F1", 8.0, 256.0, 128.0, muted, "Authorized Specimen Signatory");
    draw_text(&mut p6, "F3", 8.0, 444.0, 128.0, subtle, "REV 1.0 // VERIFIED");

    // -----------------------------------------------------------------------
    // Assemble PDF objects: pages, annotations, AcroForm, outlines, XMP, Info
    // -----------------------------------------------------------------------
    let contents = [
        w.add_stream("", p1.as_bytes(), true),
        w.add_stream("", p2.as_bytes(), true),
        w.add_stream("", p3.as_bytes(), true),
        w.add_stream("", p4.as_bytes(), true),
        w.add_stream("", p5.as_bytes(), true),
        w.add_stream("", p6.as_bytes(), true),
    ];

    let page_ids: Vec<u32> = (0..6).map(|_| w.alloc()).collect();

    // Page 1 URI link annotation
    let link_annot = w.add(
        b"<< /Type /Annot /Subtype /Link /Rect [148 38 308 56] /Border [0 0 0] /A << /S /URI /URI (https://github.com/rust-lang/rust) >> >>".to_vec(),
    );

    // Page 4 sticky note annotation
    let note_annot = w.add(
        b"<< /Type /Annot /Subtype /Text /Rect [512 630 538 656] /Open false /Name /Comment /C [0.851 0.306 0.157] /T (Reviewer Note) /Contents (Synthetic demo annotation: verify Auto-TOC heading extraction and Forensic Audit detection.) >>".to_vec(),
    );

    // Page 5 AcroForm widgets (text fields + checkboxes with appearance streams!)
    let tx_field = |w: &mut PdfWriter, name: &str, rect: &str, val: &str, multi: bool| -> u32 {
        let ff = if multi { 4096 } else { 0 };
        let val_entry = if val.is_empty() {
            String::new()
        } else {
            format!(" /V ({})", escape_pdf_string(val))
        };
        w.add(
            format!(
                "<< /Type /Annot /Subtype /Widget /FT /Tx /P {} 0 R /T ({}) /Rect [{}] /Ff {ff}{val_entry} /DA (/F1 10 Tf 0.09 0.086 0.078 rg) /BS << /W 1 /S /S >> /MK << /BC [0.68 0.66 0.62] /BG [1 1 1] >> /F 4 >>",
                page_ids[4],
                escape_pdf_string(name),
                rect
            )
            .into_bytes(),
        )
    };

    let ap_off = w.add_stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 18 18]",
        b"1 1 1 rg 0 0 18 18 re f 0.45 0.43 0.40 RG 1 w 0.5 0.5 17 17 re S",
        false,
    );
    let ap_yes = w.add_stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 18 18]",
        b"0.851 0.306 0.157 rg 0 0 18 18 re f 1 1 1 RG 2 w 1 J 1 j 4 9.5 m 7.5 5.5 l 14 13.5 l S",
        false,
    );

    let chk_field = |w: &mut PdfWriter, name: &str, rect: &str, checked: bool| -> u32 {
        let st = if checked { "Yes" } else { "Off" };
        w.add(
            format!(
                "<< /Type /Annot /Subtype /Widget /FT /Btn /P {} 0 R /T ({}) /Rect [{}] /V /{st} /AS /{st} /BS << /W 1 /S /S >> /MK << /BC [0.45 0.43 0.40] /BG [1 1 1] /CA (4) >> /AP << /N << /Yes {ap_yes} 0 R /Off {ap_off} 0 R >> >> /F 4 >>",
                page_ids[4],
                escape_pdf_string(name),
                rect
            )
            .into_bytes(),
        )
    };

    let f_name = tx_field(&mut w, "full_name", "72 560 302 586", "Alex Mercer", false);
    let f_badge = tx_field(&mut w, "badge_id", "318 560 540 586", "RST-2048", false);
    let f_email = tx_field(&mut w, "work_email", "72 492 540 518", "alex.mercer@example.invalid", false);
    let f_dept = tx_field(&mut w, "department", "72 424 540 450", "Platform Security", false);
    let f_notes = tx_field(&mut w, "notes", "72 304 540 378", "Authorized for demo workspace redaction tests.", true);
    let c_policy = chk_field(&mut w, "agree_policy", "72 223 90 241", true);
    let c_audit = chk_field(&mut w, "enable_audit_log", "72 187 90 205", true);
    let c_hwkey = chk_field(&mut w, "hardware_key", "72 151 90 169", false);
    let form_refs = [f_name, f_badge, f_email, f_dept, f_notes, c_policy, c_audit, c_hwkey];

    let font_res = fonts.resource_dict();
    for (i, &pid) in page_ids.iter().enumerate() {
        let annots = match i {
            0 => format!(" /Annots [{link_annot} 0 R]"),
            3 => format!(" /Annots [{note_annot} 0 R]"),
            4 => format!(
                " /Annots [{}]",
                form_refs
                    .iter()
                    .map(|id| format!("{id} 0 R"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            _ => String::new(),
        };
        w.set(
            pid,
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 612 792] /Resources << /Font {font_res} >> /Contents {} 0 R{annots} >>",
                contents[i]
            )
            .into_bytes(),
        );
    }

    let kids = page_ids
        .iter()
        .map(|id| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    w.set(
        pages_id,
        format!("<< /Type /Pages /Kids [{kids}] /Count 6 >>").into_bytes(),
    );

    // AcroForm dictionary (include ZapfDingbats /ZaDb for checkbox appearance generation)
    let zadb_id = w.add(b"<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>".to_vec());
    let acro_fonts = format!(
        "<< /F1 {} 0 R /F2 {} 0 R /F3 {} 0 R /F4 {} 0 R /F5 {} 0 R /F6 {} 0 R /ZaDb {zadb_id} 0 R >>",
        fonts.f1, fonts.f2, fonts.f3, fonts.f4, fonts.f5, fonts.f6
    );
    let fields_str = form_refs
        .iter()
        .map(|id| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let acroform_id = w.add(
        format!(
            "<< /Fields [{fields_str}] /NeedAppearances true /DA (/F1 10 Tf 0 0 0 rg) /DR << /Font {acro_fonts} >> >>"
        )
        .into_bytes(),
    );

    // Hierarchical /Outlines bookmark tree
    let outlines_id = w.alloc();
    let ol: Vec<u32> = (0..6).map(|_| w.alloc()).collect();
    let sub1 = w.alloc();
    let sub2 = w.alloc();

    w.set(
        sub1,
        format!(
            "<< /Title (1. Architecture Overview) /Parent {} 0 R /Next {sub2} 0 R /Dest [{} 0 R /Fit] >>",
            ol[3], page_ids[3]
        )
        .into_bytes(),
    );
    w.set(
        sub2,
        format!(
            "<< /Title (2. Security & Forensic Pipeline) /Parent {} 0 R /Prev {sub1} 0 R /Dest [{} 0 R /Fit] >>",
            ol[3], page_ids[3]
        )
        .into_bytes(),
    );

    let ol_titles = [
        "Cover & Executive Overview",
        "Q4 Engineering Budget",
        "Redaction Sandbox (Synthetic PII)",
        "Engineering Specification",
        "Interactive AcroForm",
        "Typography & Print Specimen",
    ];
    for i in 0..6 {
        let prev = if i > 0 {
            format!(" /Prev {} 0 R", ol[i - 1])
        } else {
            String::new()
        };
        let next = if i < 5 {
            format!(" /Next {} 0 R", ol[i + 1])
        } else {
            String::new()
        };
        let kids_part = if i == 3 {
            format!(" /First {sub1} 0 R /Last {sub2} 0 R /Count 2")
        } else {
            String::new()
        };
        w.set(
            ol[i],
            format!(
                "<< /Title ({}) /Parent {outlines_id} 0 R{prev}{next}{kids_part} /Dest [{} 0 R /Fit] >>",
                escape_pdf_string(ol_titles[i]),
                page_ids[i]
            )
            .into_bytes(),
        );
    }
    w.set(
        outlines_id,
        format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count 8 >>",
            ol[0], ol[5]
        )
        .into_bytes(),
    );

    // Benign XMP metadata stream (uncompressed so raw inspection shows clean XML)
    let xmp = br#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/">
   <dc:title><rdf:Alt><rdf:li xml:lang="x-default">codename:rusty pdf - Architecture &amp; Forensic Spec</rdf:li></rdf:Alt></dc:title>
   <dc:creator><rdf:Seq><rdf:li>codename:rusty pdf Studio</rdf:li></rdf:Seq></dc:creator>
   <dc:description><rdf:Alt><rdf:li xml:lang="x-default">Six-page pure-Rust specimen PDF with synthetic test data.</rdf:li></rdf:Alt></dc:description>
   <xmp:CreatorTool>codename:rusty pdf (pure Rust generator)</xmp:CreatorTool>
   <xmp:CreateDate>2026-12-25T00:00:00Z</xmp:CreateDate>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;
    let xmp_id = w.add_stream("/Type /Metadata /Subtype /XML", xmp, false);

    let info_id = w.add(
        b"<< /Title (codename:rusty pdf - Architecture & Forensic Spec) /Author (rusty pdf Specimen Team) /Subject (Zero-dependency PDF studio showcase with synthetic data) /Keywords (rust, pdf, forensic, redaction, acroform, specimen) /Creator (codename:rusty pdf Studio) /Producer (rusty-pdf pure Rust 1.7 writer) /CreationDate (D:20261225000000Z) /ModDate (D:20261225000000Z) >>".to_vec(),
    );

    let catalog_id = w.add(
        format!(
            "<< /Type /Catalog /Pages {pages_id} 0 R /Outlines {outlines_id} 0 R /AcroForm {acroform_id} 0 R /Metadata {xmp_id} 0 R /PageMode /UseOutlines /ViewerPreferences << /DisplayDocTitle true >> >>"
        )
        .into_bytes(),
    );

    w.finish(catalog_id, Some(info_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::parser::PdfDocument;

    #[test]
    fn test_parse_page_spec() {
        assert_eq!(parse_page_spec("all", 5).unwrap(), vec![1, 2, 3, 4, 5]);
        assert_eq!(parse_page_spec("odd", 5).unwrap(), vec![1, 3, 5]);
        assert_eq!(parse_page_spec("even", 5).unwrap(), vec![2, 4]);
        assert_eq!(parse_page_spec("last", 5).unwrap(), vec![5]);
        assert_eq!(parse_page_spec("1-3,5,2", 5).unwrap(), vec![1, 2, 3, 5]);
        assert_eq!(parse_page_spec("4..2", 5).unwrap(), vec![4, 3, 2]);
        assert!(parse_page_spec("6", 5).is_err());
        assert!(parse_page_spec("even", 1).is_err());
    }

    #[test]
    fn test_demo_and_template_pdfs_parse_cleanly() {
        let demo = build_demo_pdf();
        assert!(demo.starts_with(b"%PDF-1.7"));
        let doc = PdfDocument::parse(&demo).unwrap();
        assert_eq!(doc.ordered_page_ids().len(), 6);
        assert_eq!(doc.xref_kind, "classic");

        for tmpl in ["blank", "lined", "grid", "dot", "cornell"] {
            let (pw, ph) = page_size_preset("a4");
            let bytes = build_template_pdf(2, pw, ph, tmpl);
            let d = PdfDocument::parse(&bytes).unwrap();
            assert_eq!(d.ordered_page_ids().len(), 2);
        }
    }

    #[test]
    fn test_overlay_watermark_bates_hf_redact_bg() {
        let sizes = vec![(612.0, 792.0), (595.28, 841.89)];
        let items = vec![
            OverlayItem {
                kind: "text".to_string(),
                page: 1,
                x: 50.0,
                y: 60.0,
                w: 200.0,
                h: 30.0,
                text: "Hello Overlay".to_string(),
                font_size: 12.0,
                color: (0.1, 0.1, 0.1),
                bg: Some((1.0, 0.95, 0.8)),
                opacity: 0.9,
                border: true,
                points: vec![],
                angle: 0.0,
                tiled: false,
            },
            OverlayItem {
                kind: "ink".to_string(),
                page: 2,
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
                text: String::new(),
                font_size: 2.5,
                color: (0.85, 0.3, 0.15),
                bg: None,
                opacity: 0.8,
                border: false,
                points: vec![(40.0, 40.0), (80.0, 60.0), (120.0, 50.0)],
                angle: 0.0,
                tiled: false,
            },
        ];
        assert_eq!(PdfDocument::parse(&build_overlay_pdf(&sizes, &items)).unwrap().ordered_page_ids().len(), 2);
        assert_eq!(PdfDocument::parse(&build_watermark_pdf(&sizes, "DRAFT", &[1, 2], true, 35.0, 32.0, 0.25, (0.5, 0.5, 0.5))).unwrap().ordered_page_ids().len(), 2);
        assert_eq!(PdfDocument::parse(&build_bates_pdf(&sizes, "EX-", "", 1, 6, "bottom-right", 9.0, (0.0, 0.0, 0.0), &[1, 2])).unwrap().ordered_page_ids().len(), 2);
        assert_eq!(PdfDocument::parse(&build_header_footer_pdf(&sizes, "{file}", "", "{date}", "", "Page {page} of {total}", "", 9.0, (0.2, 0.2, 0.2), 28.0, "spec.pdf", "2026-12-25", &[1, 2])).unwrap().ordered_page_ids().len(), 2);
        assert_eq!(PdfDocument::parse(&build_redaction_cover_pdf(&sizes, &[(1, 50.0, 100.0, 120.0, 18.0, "REDACTED".to_string())], (0.0, 0.0, 0.0), (1.0, 1.0, 1.0))).unwrap().ordered_page_ids().len(), 2);
        assert_eq!(PdfDocument::parse(&build_solid_bg_pdf(&sizes, (0.08, 0.08, 0.09))).unwrap().ordered_page_ids().len(), 2);
    }
}
