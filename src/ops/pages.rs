// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Page architecture operations: reorder, rotate, delete, duplicate, reverse,
//! template insert, crop (auto via Ghostscript bbox or manual), resize, vector n-up,
//! saddle-stitch booklet imposition, extract, merge, blank detection/removal.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use crate::json_obj;
use crate::ops::backends::{
    collect_page_ids, has_bin, obj_as_f64, obj_as_rect, parse_pdf_full, path_str, pdf_page_count,
    pdf_page_sizes, pure_rust_page_boxes, qpdf_recompress, resolve_inherited, resolve_obj,
    run_cmd_owned, run_qpdf_owned, write_tmp,
};
use crate::pdf::builder::{build_template_pdf, page_size_preset, parse_page_spec};
use crate::pdf::flate::zlib_compress;
use crate::pdf::{PdfDocument, PdfObj};
use crate::util::{AppError, AppResult, Json, TempDir};

/// Reorder pages according to 1-indexed `order` (may duplicate or drop pages).
pub fn reorder(pdf: &[u8], order: &[usize]) -> AppResult<Vec<u8>> {
    let total = pdf_page_count(pdf)?;
    if order.is_empty() {
        return Err(AppError::invalid("page order cannot be empty"));
    }
    for &p in order {
        if p == 0 || p > total {
            return Err(AppError::invalid(format!(
                "page {p} out of range (1..={total})"
            )));
        }
    }
    let range = order
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    qpdf_select_pages(pdf, &range)
}

fn qpdf_select_pages(pdf: &[u8], range: &str) -> AppResult<Vec<u8>> {
    let tmp = TempDir::new("rusty-sel")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");
    let args = [
        path_str(&in_p)?.to_string(),
        "--pages".to_string(),
        ".".to_string(),
        range.to_string(),
        "--".to_string(),
        path_str(&out_p)?.to_string(),
    ];
    run_qpdf_owned(&args)?;
    Ok(fs::read(&out_p)?)
}

/// Rotate selected pages by a relative multiple of 90 degrees (`90`, `-90`, `180`, `270`).
pub fn rotate(pdf: &[u8], page_spec: &str, degrees: i32) -> AppResult<Vec<u8>> {
    let total = pdf_page_count(pdf)?;
    let pages = parse_page_spec(page_spec, total)?;
    if pages.is_empty() {
        return Err(AppError::invalid("no pages selected for rotation"));
    }
    let norm = ((degrees % 360) + 360) % 360;
    if norm % 90 != 0 {
        return Err(AppError::invalid("rotation degrees must be a multiple of 90"));
    }
    if norm == 0 {
        return Ok(pdf.to_vec());
    }
    let rot_arg = match norm {
        270 => "-90".to_string(),
        other => format!("+{other}"),
    };
    let range = pages
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let tmp = TempDir::new("rusty-rot")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");
    let args = [
        format!("--rotate={rot_arg}:{range}"),
        path_str(&in_p)?.to_string(),
        path_str(&out_p)?.to_string(),
    ];
    run_qpdf_owned(&args)?;
    Ok(fs::read(&out_p)?)
}

/// Delete selected pages (refuses to delete all pages).
pub fn delete(pdf: &[u8], page_spec: &str) -> AppResult<Vec<u8>> {
    let total = pdf_page_count(pdf)?;
    let to_del: BTreeSet<usize> = parse_page_spec(page_spec, total)?.into_iter().collect();
    let keep: Vec<usize> = (1..=total).filter(|p| !to_del.contains(p)).collect();
    if keep.is_empty() {
        return Err(AppError::invalid("cannot delete every page in the document"));
    }
    reorder(pdf, &keep)
}

/// Duplicate each selected page immediately after itself.
pub fn duplicate(pdf: &[u8], page_spec: &str) -> AppResult<Vec<u8>> {
    let total = pdf_page_count(pdf)?;
    let sel: BTreeSet<usize> = parse_page_spec(page_spec, total)?.into_iter().collect();
    let mut order = Vec::with_capacity(total + sel.len());
    for p in 1..=total {
        order.push(p);
        if sel.contains(&p) {
            order.push(p);
        }
    }
    reorder(pdf, &order)
}

/// Reverse the entire page order.
pub fn reverse(pdf: &[u8]) -> AppResult<Vec<u8>> {
    let total = pdf_page_count(pdf)?;
    let order: Vec<usize> = (1..=total).rev().collect();
    reorder(pdf, &order)
}

/// Insert template pages (`blank`, `lined`, `grid`, `dot`, `cornell`) after page `after` (0..=N).
pub fn insert_template(
    pdf: &[u8],
    after: usize,
    count: usize,
    template: &str,
    size: &str,
) -> AppResult<Vec<u8>> {
    if count == 0 {
        return Ok(pdf.to_vec());
    }
    let total = pdf_page_count(pdf)?;
    let pos = after.min(total);
    let (w, h) = page_size_preset(size);
    let tmpl = build_template_pdf(count, w, h, template);

    let tmp = TempDir::new("rusty-ins")?;
    let base_p = write_tmp(&tmp, "base.pdf", pdf)?;
    let tmpl_p = write_tmp(&tmp, "tmpl.pdf", &tmpl)?;
    let out_p = tmp.join("out.pdf");

    let mut args = vec![
        path_str(&base_p)?.to_string(),
        "--pages".to_string(),
    ];
    if pos >= 1 {
        args.push(path_str(&base_p)?.to_string());
        args.push(format!("1-{pos}"));
    }
    args.push(path_str(&tmpl_p)?.to_string());
    args.push(format!("1-{count}"));
    if pos < total {
        args.push(path_str(&base_p)?.to_string());
        args.push(format!("{}-{total}", pos + 1));
    }
    args.push("--".to_string());
    args.push(path_str(&out_p)?.to_string());

    run_qpdf_owned(&args)?;
    Ok(fs::read(&out_p)?)
}

/// Auto-crop margins via Ghostscript `-sDEVICE=bbox` or manually inset each edge in points.
#[allow(clippy::too_many_arguments)]
pub fn crop(
    pdf: &[u8],
    page_spec: &str,
    mode: &str,
    margin_pt: f64,
    top: f64,
    right: f64,
    bottom: f64,
    left: f64,
) -> AppResult<Vec<u8>> {
    let total = pdf_page_count(pdf)?;
    let target: BTreeSet<usize> = parse_page_spec(page_spec, total)?.into_iter().collect();
    if target.is_empty() {
        return Ok(pdf.to_vec());
    }

    let auto_boxes = if mode == "auto" {
        detect_gs_bboxes(pdf)?
    } else {
        Vec::new()
    };

    let mut doc = parse_pdf_full(pdf)?;
    let page_ids = collect_page_ids(&doc);
    if page_ids.is_empty() {
        return Err(AppError::parse("no /Page objects found for cropping"));
    }

    for (idx, &pid) in page_ids.iter().enumerate() {
        let pnum = idx + 1;
        if !target.contains(&pnum) {
            continue;
        }
        let media = resolve_inherited(&doc, pid, "MediaBox")
            .map(|o| resolve_obj(&doc, o))
            .and_then(obj_as_rect)
            .unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let cur_crop = resolve_inherited(&doc, pid, "CropBox")
            .map(|o| resolve_obj(&doc, o))
            .and_then(obj_as_rect)
            .unwrap_or(media);
        let m_llx = media[0].min(media[2]);
        let m_lly = media[1].min(media[3]);
        let m_urx = media[0].max(media[2]);
        let m_ury = media[1].max(media[3]);

        let c_llx = cur_crop[0].min(cur_crop[2]).max(m_llx);
        let c_lly = cur_crop[1].min(cur_crop[3]).max(m_lly);
        let c_urx = cur_crop[0].max(cur_crop[2]).min(m_urx);
        let c_ury = cur_crop[1].max(cur_crop[3]).min(m_ury);

        let rot_raw = resolve_inherited(&doc, pid, "Rotate")
            .map(|o| resolve_obj(&doc, o))
            .and_then(|o| match o {
                PdfObj::Int(i) => Some(*i as i32),
                PdfObj::Real(r) => Some(*r as i32),
                _ => None,
            })
            .unwrap_or(0);
        let rot = ((rot_raw % 360) + 360) % 360;

        let new_box = if mode == "auto" {
            if let Some(Some((b0, b1, b2, b3))) = auto_boxes.get(idx) {
                let pad = margin_pt.max(0.0);
                // Map bbox coordinates safely within current media bounds.
                let bw = (b2 - b0).abs();
                let bh = (b3 - b1).abs();
                if bw < 2.0 || bh < 2.0 {
                    // Empty/blank page: keep existing box
                    [c_llx, c_lly, c_urx, c_ury]
                } else {
                    let nlx = (b0.min(*b2) - pad).max(m_llx);
                    let nly = (b1.min(*b3) - pad).max(m_lly);
                    let nux = (b0.max(*b2) + pad).min(m_urx);
                    let nuy = (b1.max(*b3) + pad).min(m_ury);
                    if nux - nlx >= 18.0 && nuy - nly >= 18.0 {
                        [nlx, nly, nux, nuy]
                    } else {
                        [c_llx, c_lly, c_urx, c_ury]
                    }
                }
            } else {
                // Fallback symmetric margin trim if Ghostscript bbox unavailable
                let t = margin_pt.max(0.0);
                let nlx = (c_llx + t).min(c_urx - 18.0);
                let nly = (c_lly + t).min(c_ury - 18.0);
                let nux = (c_urx - t).max(nlx + 18.0);
                let nuy = (c_ury - t).max(nly + 18.0);
                [nlx, nly, nux, nuy]
            }
        } else {
            // Map visual (top, right, bottom, left) to unrotated CropBox edges.
            let (dl, db, dr, dt) = match rot {
                90 => (top, left, bottom, right),
                180 => (right, top, left, bottom),
                270 => (bottom, right, top, left),
                _ => (left, bottom, right, top),
            };
            let nlx = (c_llx + dl).max(m_llx);
            let nly = (c_lly + db).max(m_lly);
            let nux = (c_urx - dr).min(m_urx);
            let nuy = (c_ury - dt).min(m_ury);
            if nux - nlx < 18.0 || nuy - nly < 18.0 {
                return Err(AppError::invalid(format!(
                    "crop margins leave page {pnum} too small (< 18 pt)"
                )));
            }
            [nlx, nly, nux, nuy]
        };

        if let Some((_, PdfObj::Dict(d))) = doc.objects.get_mut(&pid) {
            d.insert(
                "CropBox".to_string(),
                PdfObj::Arr(vec![
                    PdfObj::Real(round2(new_box[0])),
                    PdfObj::Real(round2(new_box[1])),
                    PdfObj::Real(round2(new_box[2])),
                    PdfObj::Real(round2(new_box[3])),
                ]),
            );
        }
    }

    let raw = doc.serialize();
    qpdf_recompress(&raw).or(Ok(raw))
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Detect exact vector+text bounding box per page using Ghostscript `-sDEVICE=bbox`.
fn detect_gs_bboxes(pdf: &[u8]) -> AppResult<Vec<Option<(f64, f64, f64, f64)>>> {
    if !has_bin("gs") {
        return Ok(Vec::new());
    }
    let tmp = TempDir::new("rusty-bbox")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let args = [
        "-q".to_string(),
        "-dNOPAUSE".to_string(),
        "-dBATCH".to_string(),
        "-dSAFER".to_string(),
        "-sDEVICE=bbox".to_string(),
        path_str(&in_p)?.to_string(),
    ];
    let out = run_cmd_owned("gs", &args)?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut boxes = Vec::new();
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("%%HiResBoundingBox:") {
            let nums: Vec<f64> = rest
                .split_whitespace()
                .filter_map(|s| s.parse::<f64>().ok())
                .collect();
            if nums.len() >= 4 {
                boxes.push(Some((nums[0], nums[1], nums[2], nums[3])));
            } else {
                boxes.push(None);
            }
        }
    }
    Ok(boxes)
}

/// Scale/fit selected pages to target preset size (`letter`, `a4`, `legal`, `a3`, `a5`).
pub fn resize(pdf: &[u8], page_spec: &str, size: &str) -> AppResult<Vec<u8>> {
    let total = pdf_page_count(pdf)?;
    let target_pages = parse_page_spec(page_spec, total)?;
    if target_pages.is_empty() {
        return Ok(pdf.to_vec());
    }
    let (tw, th) = page_size_preset(size);
    let target_set: BTreeSet<usize> = target_pages.iter().copied().collect();

    if has_bin("gs") {
        let tmp = TempDir::new("rusty-resize")?;
        let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
        if target_set.len() == total {
            let out_p = tmp.join("out.pdf");
            gs_fit_pdf(&in_p, &out_p, tw, th)?;
            return Ok(fs::read(&out_p)?);
        }
        // Resize only selected pages, keeping unselected pages untouched.
        let resized_p = tmp.join("resized.pdf");
        gs_fit_pdf(&in_p, &resized_p, tw, th)?;
        let out_p = tmp.join("out.pdf");
        let mut args = vec!["--empty".to_string(), "--pages".to_string()];
        let mut p = 1;
        while p <= total {
            let is_sel = target_set.contains(&p);
            let start = p;
            while p <= total && target_set.contains(&p) == is_sel {
                p += 1;
            }
            let end = p - 1;
            args.push(path_str(if is_sel { &resized_p } else { &in_p })?.to_string());
            args.push(format!("{start}-{end}"));
        }
        args.push("--".to_string());
        args.push(path_str(&out_p)?.to_string());
        run_qpdf_owned(&args)?;
        return Ok(fs::read(&out_p)?);
    }

    // Pure-Rust Form XObject fallback if Ghostscript is absent.
    let placements: Vec<Vec<Option<usize>>> = (1..=total)
        .map(|p| vec![Some(p)])
        .collect();
    let _ = target_set;
    impose_form_xobjects(pdf, &placements, 1, 1, tw, th, 0.0)
}

fn gs_fit_pdf(in_p: &std::path::Path, out_p: &std::path::Path, tw: f64, th: f64) -> AppResult<()> {
    let args = [
        "-q".to_string(),
        "-dNOPAUSE".to_string(),
        "-dBATCH".to_string(),
        "-dSAFER".to_string(),
        "-sDEVICE=pdfwrite".to_string(),
        "-dPDFFitPage".to_string(),
        "-dFIXEDMEDIA".to_string(),
        format!("-dDEVICEWIDTHPOINTS={tw}"),
        format!("-dDEVICEHEIGHTPOINTS={th}"),
        format!("-sOutputFile={}", path_str(out_p)?),
        path_str(in_p)?.to_string(),
    ];
    run_cmd_owned("gs", &args)?;
    Ok(())
}

/// Arrange pages in an `N x M` grid (`2x1`, `2x2`, `3x3`, etc.) preserving vector fidelity.
pub fn nup(pdf: &[u8], grid: &str, size: &str, margin: f64) -> AppResult<Vec<u8>> {
    let (cols, rows) = parse_grid(grid)?;
    let (bw, bh) = page_size_preset(size);
    // Landscape sheet when placing more columns than rows (e.g., 2x1).
    let (sw, sh) = if cols > rows {
        (bw.max(bh), bw.min(bh))
    } else {
        (bw.min(bh), bw.max(bh))
    };
    let total = pdf_page_count(pdf)?;
    let per_sheet = cols * rows;
    let mut sheets = Vec::new();
    let mut cur = 1usize;
    while cur <= total {
        let mut cells = Vec::with_capacity(per_sheet);
        for _ in 0..per_sheet {
            if cur <= total {
                cells.push(Some(cur));
                cur += 1;
            } else {
                cells.push(None);
            }
        }
        sheets.push(cells);
    }
    impose_form_xobjects(pdf, &sheets, cols, rows, sw, sh, margin.max(0.0))
}

fn parse_grid(grid: &str) -> AppResult<(usize, usize)> {
    let lower = grid.trim().to_ascii_lowercase();
    let (c_s, r_s) = lower
        .split_once('x')
        .ok_or_else(|| AppError::invalid(format!("invalid n-up grid `{grid}` (expected e.g. 2x2)")))?;
    let cols: usize = c_s
        .trim()
        .parse()
        .map_err(|_| AppError::invalid("invalid grid column count"))?;
    let rows: usize = r_s
        .trim()
        .parse()
        .map_err(|_| AppError::invalid("invalid grid row count"))?;
    if cols == 0 || rows == 0 || cols > 8 || rows > 8 {
        return Err(AppError::invalid("grid dimensions must be between 1 and 8"));
    }
    Ok((cols, rows))
}

/// Saddle-stitch 2-up signature imposition (pads to multiple of 4).
pub fn booklet(pdf: &[u8], size: &str) -> AppResult<Vec<u8>> {
    let total = pdf_page_count(pdf)?;
    let padded = ((total + 3) / 4) * 4;
    let (bw, bh) = page_size_preset(size);
    let sw = bw.max(bh);
    let sh = bw.min(bh);

    let mut sheets = Vec::with_capacity(padded / 2);
    let num_signatures = padded / 4;
    for s in 0..num_signatures {
        let p_front_l = padded - 2 * s;
        let p_front_r = 1 + 2 * s;
        let p_back_l = 2 + 2 * s;
        let p_back_r = padded - 1 - 2 * s;
        sheets.push(vec![
            (p_front_l <= total).then_some(p_front_l),
            (p_front_r <= total).then_some(p_front_r),
        ]);
        sheets.push(vec![
            (p_back_l <= total).then_some(p_back_l),
            (p_back_r <= total).then_some(p_back_r),
        ]);
    }
    impose_form_xobjects(pdf, &sheets, 2, 1, sw, sh, 12.0)
}

/// Pure-Rust lossless vector imposition wrapping source pages into `/Form` XObjects.
fn impose_form_xobjects(
    pdf: &[u8],
    sheets: &[Vec<Option<usize>>],
    cols: usize,
    rows: usize,
    sheet_w: f64,
    sheet_h: f64,
    margin: f64,
) -> AppResult<Vec<u8>> {
    let mut doc = parse_pdf_full(pdf)?;
    let page_ids = collect_page_ids(&doc);
    if page_ids.is_empty() {
        return Err(AppError::parse("no /Page objects found for imposition"));
    }

    let mut next_id = doc.objects.keys().copied().max().unwrap_or(0) + 1;
    let mut alloc = || {
        let id = next_id;
        next_id += 1;
        id
    };

    // Convert each needed source page into a reusable Form XObject.
    let mut needed: BTreeSet<usize> = BTreeSet::new();
    for sheet in sheets {
        for cell in sheet.iter().flatten() {
            needed.insert(*cell);
        }
    }

    struct FormInfo {
        id: u32,
        eff_w: f64,
        eff_h: f64,
    }
    let mut forms: BTreeMap<usize, FormInfo> = BTreeMap::new();
    for pnum in needed {
        let Some(&pid) = page_ids.get(pnum - 1) else {
            continue;
        };
        let box_arr = resolve_inherited(&doc, pid, "CropBox")
            .or_else(|| resolve_inherited(&doc, pid, "MediaBox"))
            .map(|o| resolve_obj(&doc, o))
            .and_then(obj_as_rect)
            .unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let llx = box_arr[0].min(box_arr[2]);
        let lly = box_arr[1].min(box_arr[3]);
        let urx = box_arr[0].max(box_arr[2]);
        let ury = box_arr[1].max(box_arr[3]);
        let bw = (urx - llx).max(1.0);
        let bh = (ury - lly).max(1.0);

        let rot_raw = resolve_inherited(&doc, pid, "Rotate")
            .map(|o| resolve_obj(&doc, o))
            .and_then(|o| match o {
                PdfObj::Int(i) => Some(*i as i32),
                PdfObj::Real(r) => Some(*r as i32),
                _ => None,
            })
            .unwrap_or(0);
        let rot = ((rot_raw % 360) + 360) % 360;
        let (matrix, eff_w, eff_h) = match rot {
            90 => ([0.0, -1.0, 1.0, 0.0, -lly, urx], bh, bw),
            180 => ([-1.0, 0.0, 0.0, -1.0, urx, ury], bw, bh),
            270 => ([0.0, 1.0, -1.0, 0.0, ury, -llx], bh, bw),
            _ => ([1.0, 0.0, 0.0, 1.0, -llx, -lly], bw, bh),
        };

        let resources = resolve_inherited(&doc, pid, "Resources")
            .cloned()
            .unwrap_or_else(|| PdfObj::Dict(BTreeMap::new()));

        let content_bytes = collect_page_content_bytes(&doc, pid);
        let compressed = zlib_compress(&content_bytes);

        let mut fdict = BTreeMap::new();
        fdict.insert("Type".to_string(), PdfObj::Name("XObject".to_string()));
        fdict.insert("Subtype".to_string(), PdfObj::Name("Form".to_string()));
        fdict.insert("FormType".to_string(), PdfObj::Int(1));
        fdict.insert(
            "BBox".to_string(),
            PdfObj::Arr(vec![
                PdfObj::Real(llx),
                PdfObj::Real(lly),
                PdfObj::Real(urx),
                PdfObj::Real(ury),
            ]),
        );
        fdict.insert(
            "Matrix".to_string(),
            PdfObj::Arr(matrix.iter().map(|v| PdfObj::Real(*v)).collect()),
        );
        fdict.insert("Resources".to_string(), resources);
        fdict.insert("Filter".to_string(), PdfObj::Name("FlateDecode".to_string()));
        fdict.insert("Length".to_string(), PdfObj::Int(compressed.len() as i64));

        let fid = alloc();
        doc.objects.insert(
            fid,
            (
                0,
                PdfObj::Stream {
                    dict: fdict,
                    data: compressed,
                },
            ),
        );
        forms.insert(
            pnum,
            FormInfo {
                id: fid,
                eff_w,
                eff_h,
            },
        );
    }

    let pages_root_id = alloc();
    let mut new_page_refs = Vec::with_capacity(sheets.len());
    let gap = margin * 0.5;
    let avail_w = (sheet_w - 2.0 * margin - gap * (cols.saturating_sub(1) as f64)).max(1.0);
    let avail_h = (sheet_h - 2.0 * margin - gap * (rows.saturating_sub(1) as f64)).max(1.0);
    let cell_w = avail_w / cols as f64;
    let cell_h = avail_h / rows as f64;

    for sheet in sheets {
        let mut xobjs = BTreeMap::new();
        let mut stream = String::new();
        // Solid white background for crisp printing/viewing
        stream.push_str(&format!(
            "q 1 1 1 rg 0 0 {sheet_w:.3} {sheet_h:.3} re f Q\n"
        ));

        for (slot, maybe_p) in sheet.iter().enumerate() {
            let Some(pnum) = maybe_p else { continue };
            let Some(fi) = forms.get(pnum) else { continue };
            let col = slot % cols;
            let row = slot / cols;
            if row >= rows {
                break;
            }
            let cx = margin + col as f64 * (cell_w + gap);
            let cy = sheet_h - margin - (row + 1) as f64 * cell_h - row as f64 * gap;
            let scale = (cell_w / fi.eff_w).min(cell_h / fi.eff_h);
            let dw = fi.eff_w * scale;
            let dh = fi.eff_h * scale;
            let tx = cx + (cell_w - dw) * 0.5;
            let ty = cy + (cell_h - dh) * 0.5;
            let name = format!("P{slot}");
            xobjs.insert(name.clone(), PdfObj::Ref(fi.id, 0));
            stream.push_str(&format!(
                "q {cx:.3} {cy:.3} {cell_w:.3} {cell_h:.3} re W n {scale:.6} 0 0 {scale:.6} {tx:.3} {ty:.3} cm /{name} Do Q\n"
            ));
            // Subtle hairline border around cell when placing multiple pages per sheet
            if cols * rows > 1 {
                stream.push_str(&format!(
                    "q 0.85 0.85 0.83 RG 0.4 w {tx:.3} {ty:.3} {dw:.3} {dh:.3} re S Q\n"
                ));
            }
        }

        let comp = zlib_compress(stream.as_bytes());
        let mut sdict = BTreeMap::new();
        sdict.insert("Filter".to_string(), PdfObj::Name("FlateDecode".to_string()));
        sdict.insert("Length".to_string(), PdfObj::Int(comp.len() as i64));
        let sid = alloc();
        doc.objects.insert(
            sid,
            (
                0,
                PdfObj::Stream {
                    dict: sdict,
                    data: comp,
                },
            ),
        );

        let mut res_dict = BTreeMap::new();
        res_dict.insert("XObject".to_string(), PdfObj::Dict(xobjs));
        let mut pdict = BTreeMap::new();
        pdict.insert("Type".to_string(), PdfObj::Name("Page".to_string()));
        pdict.insert("Parent".to_string(), PdfObj::Ref(pages_root_id, 0));
        pdict.insert(
            "MediaBox".to_string(),
            PdfObj::Arr(vec![
                PdfObj::Int(0),
                PdfObj::Int(0),
                PdfObj::Real(round2(sheet_w)),
                PdfObj::Real(round2(sheet_h)),
            ]),
        );
        pdict.insert("Resources".to_string(), PdfObj::Dict(res_dict));
        pdict.insert("Contents".to_string(), PdfObj::Ref(sid, 0));

        let new_pid = alloc();
        doc.objects.insert(new_pid, (0, PdfObj::Dict(pdict)));
        new_page_refs.push(PdfObj::Ref(new_pid, 0));
    }

    let mut pages_dict = BTreeMap::new();
    pages_dict.insert("Type".to_string(), PdfObj::Name("Pages".to_string()));
    pages_dict.insert("Count".to_string(), PdfObj::Int(new_page_refs.len() as i64));
    pages_dict.insert("Kids".to_string(), PdfObj::Arr(new_page_refs));
    doc.objects
        .insert(pages_root_id, (0, PdfObj::Dict(pages_dict)));

    // Point Catalog at the new /Pages root and drop stale outlines/page labels.
    if let Some(PdfObj::Ref(root_id, _)) = doc.trailer.get("Root").cloned() {
        if let Some((_, PdfObj::Dict(cat))) = doc.objects.get_mut(&root_id) {
            cat.insert("Pages".to_string(), PdfObj::Ref(pages_root_id, 0));
            cat.remove("Outlines");
            cat.remove("PageLabels");
            cat.remove("AcroForm");
        }
    }

    let raw = doc.serialize();
    qpdf_recompress(&raw).or(Ok(raw))
}

fn collect_page_content_bytes(doc: &PdfDocument, page_id: u32) -> Vec<u8> {
    let Some((_, PdfObj::Dict(d))) = doc.objects.get(&page_id) else {
        return Vec::new();
    };
    let Some(contents) = d.get("Contents") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match contents {
        PdfObj::Ref(id, _) => match doc.objects.get(id).map(|(_, o)| o) {
            Some(PdfObj::Arr(arr)) => {
                for item in arr {
                    let obj = resolve_obj(doc, item);
                    if let Some(dec) = doc.decode_stream(obj) {
                        out.extend_from_slice(&dec);
                        out.push(b'\n');
                    }
                }
            }
            Some(obj) => {
                if let Some(dec) = doc.decode_stream(obj) {
                    out.extend_from_slice(&dec);
                }
            }
            None => {}
        },
        PdfObj::Arr(arr) => {
            for item in arr {
                let obj = resolve_obj(doc, item);
                if let Some(dec) = doc.decode_stream(obj) {
                    out.extend_from_slice(&dec);
                    out.push(b'\n');
                }
            }
        }
        other => {
            if let Some(dec) = doc.decode_stream(other) {
                out.extend_from_slice(&dec);
            }
        }
    }
    out
}

/// Extract selected pages into a new standalone PDF. Returns `(bytes, page_count)`.
pub fn extract(pdf: &[u8], page_spec: &str) -> AppResult<(Vec<u8>, usize)> {
    let total = pdf_page_count(pdf)?;
    let pages = parse_page_spec(page_spec, total)?;
    if pages.is_empty() {
        return Err(AppError::invalid("no pages selected to extract"));
    }
    let out = reorder(pdf, &pages)?;
    Ok((out, pages.len()))
}

/// Merge `other` into `base`: `"end"`, `"start"`, `"interleave"`, or `"interleave_rev"`.
pub fn merge(base: &[u8], other: &[u8], position: &str) -> AppResult<Vec<u8>> {
    let n_base = pdf_page_count(base)?;
    let n_other = pdf_page_count(other)?;
    let tmp = TempDir::new("rusty-merge")?;
    let base_p = write_tmp(&tmp, "base.pdf", base)?;
    let other_p = write_tmp(&tmp, "other.pdf", other)?;
    let out_p = tmp.join("out.pdf");
    let base_s = path_str(&base_p)?;
    let other_s = path_str(&other_p)?;
    let out_s = path_str(&out_p)?;

    let mut page_args = Vec::new();
    match position {
        "end" => {
            page_args.push(base_s.to_string());
            page_args.push(format!("1-{n_base}"));
            page_args.push(other_s.to_string());
            page_args.push(format!("1-{n_other}"));
        }
        "start" => {
            page_args.push(other_s.to_string());
            page_args.push(format!("1-{n_other}"));
            page_args.push(base_s.to_string());
            page_args.push(format!("1-{n_base}"));
        }
        "interleave" => {
            let max_n = n_base.max(n_other);
            for i in 1..=max_n {
                if i <= n_base {
                    page_args.push(base_s.to_string());
                    page_args.push(i.to_string());
                }
                if i <= n_other {
                    page_args.push(other_s.to_string());
                    page_args.push(i.to_string());
                }
            }
        }
        "interleave_rev" => {
            let max_n = n_base.max(n_other);
            for i in 1..=max_n {
                if i <= n_base {
                    page_args.push(base_s.to_string());
                    page_args.push(i.to_string());
                }
                if i <= n_other {
                    page_args.push(other_s.to_string());
                    page_args.push((n_other + 1 - i).to_string());
                }
            }
        }
        _ => {
            return Err(AppError::invalid(format!(
                "unknown merge position `{position}` (use end, start, interleave, interleave_rev)"
            )));
        }
    }

    // Use qpdf @argfile for large interleaves to avoid OS ARG_MAX limits.
    if page_args.len() > 200 {
        let mut arg_txt = String::new();
        for a in &page_args {
            arg_txt.push_str(a);
            arg_txt.push('\n');
        }
        let argfile = write_tmp(&tmp, "pages.args", arg_txt.as_bytes())?;
        let args = [
            base_s.to_string(),
            "--pages".to_string(),
            format!("@{}", path_str(&argfile)?),
            "--".to_string(),
            out_s.to_string(),
        ];
        run_qpdf_owned(&args)?;
    } else {
        let mut args = vec![base_s.to_string(), "--pages".to_string()];
        args.extend(page_args);
        args.push("--".to_string());
        args.push(out_s.to_string());
        run_qpdf_owned(&args)?;
    }
    Ok(fs::read(&out_p)?)
}

/// Detect blank or near-blank pages via Ghostscript `inkcov` (fallback: low-DPI RGB whiteness).
/// Returns `{ blanks: [n], segments: [{ label, range, pageCount }] }`.
pub fn detect_blanks(pdf: &[u8], threshold: f64) -> AppResult<Json> {
    let thresh = threshold.clamp(0.5, 1.0);
    let total = pdf_page_count(pdf)?;
    let mut blanks = Vec::new();

    if has_bin("gs") {
        let tmp = TempDir::new("rusty-inkcov")?;
        let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
        let args = [
            "-q".to_string(),
            "-o".to_string(),
            "-".to_string(),
            "-sDEVICE=inkcov".to_string(),
            path_str(&in_p)?.to_string(),
        ];
        if let Ok(out) = run_cmd_owned("gs", &args) {
            let txt = String::from_utf8_lossy(&out.stdout);
            let mut p = 0usize;
            for line in txt.lines() {
                let nums: Vec<f64> = line
                    .split_whitespace()
                    .take(4)
                    .filter_map(|s| s.parse::<f64>().ok())
                    .collect();
                if nums.len() == 4 {
                    p += 1;
                    let total_ink = (nums[0] + nums[1] + nums[2] + nums[3]).min(1.0);
                    let white_ratio = 1.0 - total_ink;
                    if white_ratio >= thresh {
                        blanks.push(p);
                    }
                }
            }
        }
    } else {
        for p in 1..=total {
            if let Ok((w, h, rgb)) = crate::ops::backends::render_page_rgb(pdf, p, 24) {
                let px = (w * h).max(1) as f64;
                let mut white = 0usize;
                for c in rgb.chunks_exact(3) {
                    if c[0] >= 245 && c[1] >= 245 && c[2] >= 245 {
                        white += 1;
                    }
                }
                if (white as f64 / px) >= thresh {
                    blanks.push(p);
                }
            }
        }
    }

    // Build contiguous non-blank segments separated by blank sheets.
    let blank_set: BTreeSet<usize> = blanks.iter().copied().collect();
    let mut segments = Vec::new();
    let mut seg_start: Option<usize> = None;
    let mut seg_idx = 0usize;
    for p in 1..=total + 1 {
        let is_blank = p > total || blank_set.contains(&p);
        match (seg_start, is_blank) {
            (None, false) => seg_start = Some(p),
            (Some(s), true) => {
                seg_idx += 1;
                let e = p - 1;
                let range = if s == e {
                    format!("{s}")
                } else {
                    format!("{s}-{e}")
                };
                segments.push(json_obj! {
                    "label" => Json::s(format!("Section {seg_idx}")),
                    "range" => Json::s(range),
                    "pageCount" => Json::usize(e - s + 1),
                });
                seg_start = None;
            }
            _ => {}
        }
    }

    Ok(json_obj! {
        "blanks" => Json::arr(blanks.into_iter().map(Json::usize).collect()),
        "segments" => Json::arr(segments),
    })
}

/// Remove detected blank pages from the document. Returns `(bytes, removed_pages)`.
pub fn remove_blanks(pdf: &[u8], threshold: f64) -> AppResult<(Vec<u8>, Vec<usize>)> {
    let info = detect_blanks(pdf, threshold)?;
    let blanks: Vec<usize> = info
        .get_arr("blanks")
        .map(|a| a.iter().filter_map(|v| v.as_usize()).collect())
        .unwrap_or_default();
    if blanks.is_empty() {
        return Ok((pdf.to_vec(), Vec::new()));
    }
    let total = pdf_page_count(pdf)?;
    let blank_set: BTreeSet<usize> = blanks.iter().copied().collect();
    let keep: Vec<usize> = (1..=total).filter(|p| !blank_set.contains(p)).collect();
    if keep.is_empty() {
        return Err(AppError::invalid("every page appears blank; refusing to remove all pages"));
    }
    let out = reorder(pdf, &keep)?;
    Ok((out, blanks))
}

#[allow(dead_code)]
fn _keep_helpers_used() {
    let _ = (obj_as_f64, pdf_page_sizes, pure_rust_page_boxes);
}
