// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Safe subprocess wrappers for system PDF engines (qpdf, Ghostscript, Poppler)
//! plus pure-Rust fallbacks, rendering, word-bbox extraction, search, and PNG/PPM codecs.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::json_obj;
use crate::ops::WordBox;
use crate::pdf::flate::zlib_compress;
use crate::pdf::{PdfDocument, PdfObj};
use crate::util::{xml_unescape, AppError, AppResult, Json, TempDir};

/// Availability map for external PDF CLI engines discovered on `PATH`.
#[derive(Debug, Clone)]
pub struct Engines {
    pub qpdf: bool,
    pub gs: bool,
    pub pdftocairo: bool,
    pub pdftoppm: bool,
    pub pdfinfo: bool,
    pub pdftotext: bool,
    pub pdfimages: bool,
    pub pdfdetach: bool,
    pub pdfunite: bool,
    pub pdfseparate: bool,
    pub libreoffice: bool,
    pub tesseract: bool,
    pub ocrmypdf: bool,
}

impl Engines {
    pub fn detect() -> Engines {
        Engines {
            qpdf: has_bin("qpdf"),
            gs: has_bin("gs"),
            pdftocairo: has_bin("pdftocairo"),
            pdftoppm: has_bin("pdftoppm"),
            pdfinfo: has_bin("pdfinfo"),
            pdftotext: has_bin("pdftotext"),
            pdfimages: has_bin("pdfimages"),
            pdfdetach: has_bin("pdfdetach"),
            pdfunite: has_bin("pdfunite"),
            pdfseparate: has_bin("pdfseparate"),
            libreoffice: has_bin("libreoffice"),
            tesseract: has_bin("tesseract"),
            ocrmypdf: has_bin("ocrmypdf"),
        }
    }

    pub fn to_json(&self) -> Json {
        json_obj! {
            "qpdf" => Json::b(self.qpdf),
            "gs" => Json::b(self.gs),
            "pdftocairo" => Json::b(self.pdftocairo),
            "pdftoppm" => Json::b(self.pdftoppm),
            "pdfinfo" => Json::b(self.pdfinfo),
            "pdftotext" => Json::b(self.pdftotext),
            "pdfimages" => Json::b(self.pdfimages),
            "pdfdetach" => Json::b(self.pdfdetach),
            "pdfunite" => Json::b(self.pdfunite),
            "pdfseparate" => Json::b(self.pdfseparate),
            "libreoffice" => Json::b(self.libreoffice),
            "tesseract" => Json::b(self.tesseract),
            "ocrmypdf" => Json::b(self.ocrmypdf),
        }
    }
}

/// Pure-Rust PATH lookup checking executable permission without spawning a shell.
pub fn has_bin(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if let Ok(meta) = fs::metadata(&candidate) {
            if meta.is_file() && (meta.permissions().mode() & 0o111 != 0) {
                return true;
            }
        }
    }
    false
}

/// Execute a binary directly with an argument slice (no shell interpolation).
pub fn run_cmd(bin: &str, args: &[&str]) -> AppResult<Output> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| AppError::backend(format!("failed to execute `{bin}`: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("exit code {:?}", out.status.code())
        };
        return Err(AppError::backend(format!("{bin} failed: {detail}")));
    }
    Ok(out)
}

/// Execute `qpdf`, treating exit code 3 (warnings emitted, output still written) as success.
pub fn run_qpdf(args: &[&str]) -> AppResult<Output> {
    let out = Command::new("qpdf")
        .args(args)
        .output()
        .map_err(|e| AppError::backend(format!("failed to execute `qpdf`: {e}")))?;
    let code = out.status.code();
    if out.status.success() || code == Some(3) {
        Ok(out)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("exit code {code:?}")
        } else {
            stderr
        };
        Err(AppError::backend(format!("qpdf failed: {detail}")))
    }
}

/// Execute `qpdf` with owned `String` arguments.
pub fn run_qpdf_owned(args: &[String]) -> AppResult<Output> {
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run_qpdf(&refs)
}

/// Execute any binary with owned `String` arguments.
pub fn run_cmd_owned(bin: &str, args: &[String]) -> AppResult<Output> {
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run_cmd(bin, &refs)
}

pub(crate) fn write_tmp(dir: &TempDir, name: &str, data: &[u8]) -> AppResult<PathBuf> {
    let p = dir.join(name);
    fs::write(&p, data)?;
    Ok(p)
}

pub(crate) fn path_str(p: &Path) -> AppResult<&str> {
    p.to_str()
        .ok_or_else(|| AppError::invalid("non-UTF-8 temporary path"))
}

/// Render a single 1-indexed PDF page to PNG bytes at the requested DPI.
pub fn render_page_png(pdf: &[u8], page: usize, dpi: u32) -> AppResult<Vec<u8>> {
    if page == 0 {
        return Err(AppError::invalid("page number must be >= 1"));
    }
    let dpi = dpi.clamp(12, 600);
    let tmp = TempDir::new("rusty-render")?;
    let in_pdf = write_tmp(&tmp, "in.pdf", pdf)?;
    let in_s = path_str(&in_pdf)?;
    let prefix = tmp.join("page");
    let prefix_s = path_str(&prefix)?;
    let png_path = tmp.join("page.png");
    let p_s = page.to_string();
    let d_s = dpi.to_string();

    if has_bin("pdftocairo") {
        let res = run_cmd(
            "pdftocairo",
            &["-png", "-r", &d_s, "-f", &p_s, "-l", &p_s, "-singlefile", in_s, prefix_s],
        );
        if res.is_ok() && png_path.exists() {
            return Ok(fs::read(&png_path)?);
        }
    }
    if has_bin("pdftoppm") {
        let res = run_cmd(
            "pdftoppm",
            &["-png", "-r", &d_s, "-f", &p_s, "-l", &p_s, "-singlefile", in_s, prefix_s],
        );
        if res.is_ok() && png_path.exists() {
            return Ok(fs::read(&png_path)?);
        }
    }
    if has_bin("gs") {
        let out_s = path_str(&png_path)?;
        let args = [
            "-q".to_string(),
            "-dNOPAUSE".to_string(),
            "-dBATCH".to_string(),
            "-dSAFER".to_string(),
            "-sDEVICE=png16m".to_string(),
            format!("-r{dpi}"),
            format!("-dFirstPage={page}"),
            format!("-dLastPage={page}"),
            format!("-sOutputFile={out_s}"),
            in_s.to_string(),
        ];
        run_cmd_owned("gs", &args)?;
        if png_path.exists() {
            return Ok(fs::read(&png_path)?);
        }
    }
    Err(AppError::backend(
        "no PDF renderer available (need pdftocairo, pdftoppm, or gs)",
    ))
}

/// Render a single 1-indexed PDF page to raw RGB pixels `(width, height, rgb_bytes)`.
pub fn render_page_rgb(pdf: &[u8], page: usize, dpi: u32) -> AppResult<(usize, usize, Vec<u8>)> {
    if page == 0 {
        return Err(AppError::invalid("page number must be >= 1"));
    }
    let dpi = dpi.clamp(12, 400);
    let tmp = TempDir::new("rusty-ppm")?;
    let in_pdf = write_tmp(&tmp, "in.pdf", pdf)?;
    let in_s = path_str(&in_pdf)?;
    let prefix = tmp.join("page");
    let prefix_s = path_str(&prefix)?;
    let ppm_path = tmp.join("page.ppm");
    let p_s = page.to_string();
    let d_s = dpi.to_string();

    if has_bin("pdftoppm") {
        let res = run_cmd(
            "pdftoppm",
            &["-r", &d_s, "-f", &p_s, "-l", &p_s, "-singlefile", in_s, prefix_s],
        );
        if res.is_ok() && ppm_path.exists() {
            let bytes = fs::read(&ppm_path)?;
            return parse_ppm_p6(&bytes);
        }
    }
    if has_bin("gs") {
        let out_s = path_str(&ppm_path)?;
        let args = [
            "-q".to_string(),
            "-dNOPAUSE".to_string(),
            "-dBATCH".to_string(),
            "-dSAFER".to_string(),
            "-sDEVICE=ppmraw".to_string(),
            format!("-r{dpi}"),
            format!("-dFirstPage={page}"),
            format!("-dLastPage={page}"),
            format!("-sOutputFile={out_s}"),
            in_s.to_string(),
        ];
        run_cmd_owned("gs", &args)?;
        if ppm_path.exists() {
            let bytes = fs::read(&ppm_path)?;
            return parse_ppm_p6(&bytes);
        }
    }
    Err(AppError::backend(
        "no PPM renderer available (need pdftoppm or gs)",
    ))
}

/// Parse binary PPM (`P6`) into `(width, height, rgb)`.
pub fn parse_ppm_p6(data: &[u8]) -> AppResult<(usize, usize, Vec<u8>)> {
    let mut pos = 0usize;
    let next_tok = |pos: &mut usize| -> AppResult<String> {
        loop {
            while *pos < data.len() && data[*pos].is_ascii_whitespace() {
                *pos += 1;
            }
            if *pos < data.len() && data[*pos] == b'#' {
                while *pos < data.len() && data[*pos] != b'\n' {
                    *pos += 1;
                }
                continue;
            }
            break;
        }
        let start = *pos;
        while *pos < data.len() && !data[*pos].is_ascii_whitespace() && data[*pos] != b'#' {
            *pos += 1;
        }
        if start == *pos {
            return Err(AppError::parse("truncated PPM header"));
        }
        Ok(String::from_utf8_lossy(&data[start..*pos]).into_owned())
    };
    let magic = next_tok(&mut pos)?;
    if magic != "P6" {
        return Err(AppError::parse(format!("unsupported PPM magic: {magic}")));
    }
    let width: usize = next_tok(&mut pos)?
        .parse()
        .map_err(|_| AppError::parse("invalid PPM width"))?;
    let height: usize = next_tok(&mut pos)?
        .parse()
        .map_err(|_| AppError::parse("invalid PPM height"))?;
    let maxval: u32 = next_tok(&mut pos)?
        .parse()
        .map_err(|_| AppError::parse("invalid PPM maxval"))?;
    if maxval != 255 {
        return Err(AppError::parse(format!("unsupported PPM maxval: {maxval}")));
    }
    // Exactly one whitespace byte separates maxval from raw pixel data.
    if pos < data.len() && data[pos].is_ascii_whitespace() {
        pos += 1;
    }
    let expected = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| AppError::parse("PPM dimensions overflow"))?;
    if data.len() < pos + expected {
        return Err(AppError::parse("truncated PPM pixel payload"));
    }
    Ok((width, height, data[pos..pos + expected].to_vec()))
}

/// Pure-Rust IEEE 802.3 CRC32 for PNG chunk checksums.
fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn push_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let c = crc32(&out[start..]);
    out.extend_from_slice(&c.to_be_bytes());
}

/// Pure-Rust PNG encoder for 24-bit RGB buffers using `crate::pdf::flate::zlib_compress`.
pub fn encode_png_rgb(width: usize, height: usize, rgb: &[u8]) -> AppResult<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err(AppError::invalid("PNG dimensions must be > 0"));
    }
    let row_bytes = width
        .checked_mul(3)
        .ok_or_else(|| AppError::invalid("PNG width overflow"))?;
    if rgb.len() < row_bytes * height {
        return Err(AppError::invalid("RGB buffer shorter than width*height*3"));
    }
    let mut raw = Vec::with_capacity((row_bytes + 1) * height);
    for y in 0..height {
        raw.push(0); // filter type: None
        let off = y * row_bytes;
        raw.extend_from_slice(&rgb[off..off + row_bytes]);
    }
    let compressed = zlib_compress(&raw);

    let mut out = Vec::with_capacity(compressed.len() + 64);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&(width as u32).to_be_bytes());
    ihdr[4..8].copy_from_slice(&(height as u32).to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 2; // RGB color type
    ihdr[10] = 0; // compression deflate
    ihdr[11] = 0; // filter adaptive
    ihdr[12] = 0; // no interlace
    push_png_chunk(&mut out, b"IHDR", &ihdr);
    push_png_chunk(&mut out, b"IDAT", &compressed);
    push_png_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

/// Return page count for a PDF using `pdfinfo`, falling back to `qpdf` or pure Rust.
pub fn pdf_page_count(pdf: &[u8]) -> AppResult<usize> {
    if has_bin("pdfinfo") {
        let tmp = TempDir::new("rusty-pages")?;
        let in_pdf = write_tmp(&tmp, "in.pdf", pdf)?;
        if let Ok(out) = run_cmd("pdfinfo", &[path_str(&in_pdf)?]) {
            let txt = String::from_utf8_lossy(&out.stdout);
            for line in txt.lines() {
                if let Some(rest) = line.strip_prefix("Pages:") {
                    if let Ok(n) = rest.trim().parse::<usize>() {
                        if n > 0 {
                            return Ok(n);
                        }
                    }
                }
            }
        }
    }
    if has_bin("qpdf") {
        let tmp = TempDir::new("rusty-npages")?;
        let in_pdf = write_tmp(&tmp, "in.pdf", pdf)?;
        if let Ok(out) = run_qpdf(&["--show-npages", path_str(&in_pdf)?]) {
            let s = String::from_utf8_lossy(&out.stdout);
            if let Ok(n) = s.trim().parse::<usize>() {
                if n > 0 {
                    return Ok(n);
                }
            }
        }
    }
    let sizes = pure_rust_page_sizes(pdf)?;
    if sizes.is_empty() {
        return Err(AppError::parse("could not determine PDF page count"));
    }
    Ok(sizes.len())
}

/// Return `(effective_width_pt, effective_height_pt, rotation_deg)` per page.
pub fn pdf_page_sizes(pdf: &[u8]) -> AppResult<Vec<(f64, f64, i32)>> {
    if has_bin("pdfinfo") {
        let tmp = TempDir::new("rusty-sizes")?;
        let in_pdf = write_tmp(&tmp, "in.pdf", pdf)?;
        let in_s = path_str(&in_pdf)?;
        if let Ok(out) = run_cmd("pdfinfo", &[in_s]) {
            let txt = String::from_utf8_lossy(&out.stdout);
            let mut count = 0usize;
            for line in txt.lines() {
                if let Some(rest) = line.strip_prefix("Pages:") {
                    count = rest.trim().parse().unwrap_or(0);
                    break;
                }
            }
            if count > 0 {
                let last_s = count.to_string();
                if let Ok(out2) = run_cmd("pdfinfo", &["-f", "1", "-l", &last_s, in_s]) {
                    let t2 = String::from_utf8_lossy(&out2.stdout);
                    let mut sizes: BTreeMap<usize, (f64, f64, i32)> = BTreeMap::new();
                    let mut default_size: Option<(f64, f64)> = None;
                    let mut default_rot = 0i32;
                    for line in t2.lines() {
                        if let Some(rest) = line.strip_prefix("Page size:") {
                            default_size = parse_wh_pts(rest);
                        } else if let Some(rest) = line.strip_prefix("Page rot:") {
                            default_rot = rest.trim().parse().unwrap_or(0);
                        } else if let Some(rest) = line.strip_prefix("Page ") {
                            let rest = rest.trim_start();
                            if let Some((num_s, after)) = rest.split_once(' ') {
                                if let Ok(pnum) = num_s.parse::<usize>() {
                                    let entry = sizes.entry(pnum).or_insert((612.0, 792.0, 0));
                                    if let Some(sz) = after.strip_prefix("size:") {
                                        if let Some((w, h)) = parse_wh_pts(sz) {
                                            entry.0 = w;
                                            entry.1 = h;
                                        }
                                    } else if let Some(rt) = after.strip_prefix("rot:") {
                                        entry.2 = rt.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if !sizes.is_empty() {
                        let mut result = Vec::with_capacity(count);
                        for p in 1..=count {
                            let (mut w, mut h, mut rot) =
                                sizes.get(&p).copied().unwrap_or((612.0, 792.0, 0));
                            rot = ((rot % 360) + 360) % 360;
                            // Poppler prints unrotated dimensions for `Page N size:` in some builds,
                            // wait: actually poppler `Page N size:` prints MediaBox/CropBox unrotated
                            // or rotated depending on version; check CropBox vs MediaBox below.
                            // For 90/270 degrees, poppler `pdfinfo` prints rotated box in PDFBox?
                            // Poppler 25.03 prints unrotated size OR rotated size — we'll normalize
                            // using pure-Rust MediaBox comparison when available, else trust poppler.
                            if w <= 0.0 || h <= 0.0 {
                                if let Some((dw, dh)) = default_size {
                                    w = dw;
                                    h = dh;
                                } else {
                                    w = 612.0;
                                    h = 792.0;
                                }
                            }
                            result.push((w, h, rot));
                        }
                        // Poppler `pdfinfo -f 1 -l N` reports unrotated CropBox/MediaBox dimensions,
                        // so swap W/H when rotation is 90 or 270? Actually verify by comparing with
                        // raw CropBox/MediaBox: if poppler matches raw unrotated box and rot%180!=0, swap.
                        if result.iter().any(|r| r.2 == 90 || r.2 == 270) {
                            if let Ok(raw_boxes) = pure_rust_page_boxes(pdf) {
                                for (i, entry) in result.iter_mut().enumerate() {
                                    if (entry.2 == 90 || entry.2 == 270) && i < raw_boxes.len() {
                                        let rb = raw_boxes[i];
                                        let rw = (rb.2 - rb.0).abs();
                                        let rh = (rb.3 - rb.1).abs();
                                        if (entry.0 - rw).abs() < 2.0 && (entry.1 - rh).abs() < 2.0 {
                                            std::mem::swap(&mut entry.0, &mut entry.1);
                                        }
                                    }
                                }
                            } else {
                                for entry in &mut result {
                                    if entry.2 == 90 || entry.2 == 270 {
                                        std::mem::swap(&mut entry.0, &mut entry.1);
                                    }
                                }
                            }
                        }
                        return Ok(result);
                    } else if let Some((dw, dh)) = default_size {
                        let rot = ((default_rot % 360) + 360) % 360;
                        let (mut ew, mut eh) = (dw, dh);
                        if rot == 90 || rot == 270 {
                            std::mem::swap(&mut ew, &mut eh);
                        }
                        return Ok(vec![(ew, eh, rot); count]);
                    }
                }
            }
        }
    }
    pure_rust_page_sizes(pdf)
}

fn parse_wh_pts(s: &str) -> Option<(f64, f64)> {
    let mut parts = s.split_whitespace();
    let w: f64 = parts.next()?.parse().ok()?;
    let x = parts.next()?;
    if x != "x" {
        return None;
    }
    let h: f64 = parts.next()?.parse().ok()?;
    Some((w, h))
}

/// Normalize PDF to classic xref tables (no object streams) so pure-Rust `PdfDocument` sees all objects.
pub fn qpdf_normalize_classic(pdf: &[u8]) -> AppResult<Vec<u8>> {
    if !has_bin("qpdf") {
        return Ok(pdf.to_vec());
    }
    let tmp = TempDir::new("rusty-norm")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");
    run_qpdf(&["--object-streams=disable", path_str(&in_p)?, path_str(&out_p)?])?;
    Ok(fs::read(&out_p)?)
}

/// Decompress all PDF streams and expand object streams for pure-Rust content editing.
pub fn qpdf_uncompress_streams(pdf: &[u8]) -> AppResult<Vec<u8>> {
    if !has_bin("qpdf") {
        return Ok(pdf.to_vec());
    }
    let tmp = TempDir::new("rusty-unc")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");
    run_qpdf(&[
        "--stream-data=uncompress",
        "--object-streams=disable",
        path_str(&in_p)?,
        path_str(&out_p)?,
    ])?;
    Ok(fs::read(&out_p)?)
}

/// Recompress PDF streams and pack object streams cleanly via `qpdf`.
pub fn qpdf_recompress(pdf: &[u8]) -> AppResult<Vec<u8>> {
    if !has_bin("qpdf") {
        return Ok(pdf.to_vec());
    }
    let tmp = TempDir::new("rusty-recomp")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let out_p = tmp.join("out.pdf");
    run_qpdf(&[
        "--object-streams=generate",
        "--recompress-flate",
        "--compression-level=9",
        path_str(&in_p)?,
        path_str(&out_p)?,
    ])?;
    Ok(fs::read(&out_p)?)
}

/// Parse PDF into `PdfDocument`, normalizing via `qpdf --object-streams=disable` if needed.
pub(crate) fn parse_pdf_full(pdf: &[u8]) -> AppResult<PdfDocument> {
    match PdfDocument::parse(pdf) {
        Ok(doc) if !doc.objects.is_empty() && doc.xref_kind != "stream" => Ok(doc),
        Ok(doc) => {
            if has_bin("qpdf") {
                if let Ok(norm) = qpdf_normalize_classic(pdf) {
                    if let Ok(ndoc) = PdfDocument::parse(&norm) {
                        if !ndoc.objects.is_empty() {
                            return Ok(ndoc);
                        }
                    }
                }
            }
            Ok(doc)
        }
        Err(orig_err) => {
            if has_bin("qpdf") {
                let norm = qpdf_normalize_classic(pdf)?;
                PdfDocument::parse(&norm)
            } else {
                Err(orig_err)
            }
        }
    }
}

/// Walk the `/Pages` tree in pure Rust and return object IDs of leaf `/Page` dicts in order.
pub(crate) fn collect_page_ids(doc: &PdfDocument) -> Vec<u32> {
    let root_id = match doc.trailer.get("Root") {
        Some(PdfObj::Ref(id, _)) => *id,
        _ => return Vec::new(),
    };
    let catalog = match doc.objects.get(&root_id).map(|(_, o)| o) {
        Some(PdfObj::Dict(d)) => d,
        _ => return Vec::new(),
    };
    let pages_id = match catalog.get("Pages") {
        Some(PdfObj::Ref(id, _)) => *id,
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut visited = std::collections::BTreeSet::new();
    walk_pages_node(doc, pages_id, &mut visited, &mut out);
    out
}

fn walk_pages_node(
    doc: &PdfDocument,
    id: u32,
    visited: &mut std::collections::BTreeSet<u32>,
    out: &mut Vec<u32>,
) {
    if !visited.insert(id) {
        return;
    }
    let Some((_, PdfObj::Dict(dict))) = doc.objects.get(&id) else {
        return;
    };
    let node_type = dict.get("Type").and_then(|o| match o {
        PdfObj::Name(n) => Some(n.as_str()),
        _ => None,
    });
    if node_type == Some("Pages") || dict.contains_key("Kids") {
        if let Some(PdfObj::Arr(kids)) = dict.get("Kids") {
            for k in kids {
                if let PdfObj::Ref(kid_id, _) = k {
                    walk_pages_node(doc, *kid_id, visited, out);
                }
            }
        }
    } else {
        out.push(id);
    }
}

/// Resolve an inheritable page attribute (like `MediaBox`, `CropBox`, `Rotate`, `Resources`).
pub(crate) fn resolve_inherited<'a>(doc: &'a PdfDocument, page_id: u32, key: &str) -> Option<&'a PdfObj> {
    let mut cur = page_id;
    for _ in 0..32 {
        let (_, PdfObj::Dict(d)) = doc.objects.get(&cur)? else {
            return None;
        };
        if let Some(v) = d.get(key) {
            return Some(v);
        }
        match d.get("Parent") {
            Some(PdfObj::Ref(pid, _)) => cur = *pid,
            _ => return None,
        }
    }
    None
}

pub(crate) fn obj_as_f64(o: &PdfObj) -> Option<f64> {
    match o {
        PdfObj::Int(i) => Some(*i as f64),
        PdfObj::Real(r) => Some(*r),
        _ => None,
    }
}

pub(crate) fn obj_as_rect(o: &PdfObj) -> Option<[f64; 4]> {
    let PdfObj::Arr(a) = o else { return None };
    if a.len() < 4 {
        return None;
    }
    Some([
        obj_as_f64(&a[0])?,
        obj_as_f64(&a[1])?,
        obj_as_f64(&a[2])?,
        obj_as_f64(&a[3])?,
    ])
}

pub(crate) fn resolve_obj<'a>(doc: &'a PdfDocument, obj: &'a PdfObj) -> &'a PdfObj {
    let mut cur = obj;
    for _ in 0..16 {
        match cur {
            PdfObj::Ref(id, _) => match doc.objects.get(id) {
                Some((_, next)) => cur = next,
                None => return cur,
            },
            _ => return cur,
        }
    }
    cur
}

pub(crate) fn pure_rust_page_boxes(pdf: &[u8]) -> AppResult<Vec<(f64, f64, f64, f64)>> {
    let doc = parse_pdf_full(pdf)?;
    let page_ids = collect_page_ids(&doc);
    let mut boxes = Vec::with_capacity(page_ids.len());
    for pid in page_ids {
        let b = resolve_inherited(&doc, pid, "CropBox")
            .or_else(|| resolve_inherited(&doc, pid, "MediaBox"))
            .map(|o| resolve_obj(&doc, o))
            .and_then(obj_as_rect)
            .unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let llx = b[0].min(b[2]);
        let lly = b[1].min(b[3]);
        let urx = b[0].max(b[2]);
        let ury = b[1].max(b[3]);
        boxes.push((llx, lly, urx, ury));
    }
    Ok(boxes)
}

fn pure_rust_page_sizes(pdf: &[u8]) -> AppResult<Vec<(f64, f64, i32)>> {
    let doc = parse_pdf_full(pdf)?;
    let page_ids = collect_page_ids(&doc);
    let mut out = Vec::with_capacity(page_ids.len());
    for pid in page_ids {
        let b = resolve_inherited(&doc, pid, "CropBox")
            .or_else(|| resolve_inherited(&doc, pid, "MediaBox"))
            .map(|o| resolve_obj(&doc, o))
            .and_then(obj_as_rect)
            .unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let mut w = (b[2] - b[0]).abs();
        let mut h = (b[3] - b[1]).abs();
        let rot_raw = resolve_inherited(&doc, pid, "Rotate")
            .map(|o| resolve_obj(&doc, o))
            .and_then(|o| match o {
                PdfObj::Int(i) => Some(*i as i32),
                PdfObj::Real(r) => Some(*r as i32),
                _ => None,
            })
            .unwrap_or(0);
        let rot = ((rot_raw % 360) + 360) % 360;
        if rot == 90 || rot == 270 {
            std::mem::swap(&mut w, &mut h);
        }
        out.push((w, h, rot));
    }
    Ok(out)
}

/// Extracted line group with words and top-left line bbox.
#[derive(Debug, Clone)]
pub struct LayoutLine {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub words: Vec<WordBox>,
}

/// Extract word bounding boxes + reconstructed layout lines for a 1-indexed page.
pub fn extract_page_layout(
    pdf: &[u8],
    page: usize,
) -> AppResult<(f64, f64, String, Vec<WordBox>, Vec<LayoutLine>)> {
    if page == 0 {
        return Err(AppError::invalid("page number must be >= 1"));
    }
    let tmp = TempDir::new("rusty-text")?;
    let in_pdf = write_tmp(&tmp, "in.pdf", pdf)?;
    let in_s = path_str(&in_pdf)?;
    let p_s = page.to_string();

    if has_bin("pdftotext") {
        if let Ok(out) = run_cmd(
            "pdftotext",
            &["-f", &p_s, "-l", &p_s, "-bbox-layout", in_s, "-"],
        ) {
            let xml = String::from_utf8_lossy(&out.stdout);
            if xml.contains("<page") {
                let parsed = parse_bbox_layout_xml(&xml);
                if parsed.0 > 0.0 || !parsed.3.is_empty() {
                    return Ok(parsed);
                }
            }
        }
        // Fallback to plain layout text.
        if let Ok(out) = run_cmd("pdftotext", &["-f", &p_s, "-l", &p_s, "-layout", in_s, "-"]) {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let (pw, ph) = pdf_page_sizes(pdf)
                .ok()
                .and_then(|v| v.get(page - 1).map(|t| (t.0, t.1)))
                .unwrap_or((612.0, 792.0));
            return Ok((pw, ph, text, Vec::new(), Vec::new()));
        }
    }
    let (pw, ph) = pdf_page_sizes(pdf)
        .ok()
        .and_then(|v| v.get(page - 1).map(|t| (t.0, t.1)))
        .unwrap_or((612.0, 792.0));
    Ok((pw, ph, String::new(), Vec::new(), Vec::new()))
}

/// Extract `(width, height, full_text, words)` for a 1-indexed page in top-left pt coordinates.
pub fn extract_words_page(
    pdf: &[u8],
    page: usize,
) -> AppResult<(f64, f64, String, Vec<WordBox>)> {
    let (w, h, text, words, _lines) = extract_page_layout(pdf, page)?;
    Ok((w, h, text, words))
}

fn xml_attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(xml_unescape(&rest[..end]))
}

fn parse_bbox_layout_xml(xml: &str) -> (f64, f64, String, Vec<WordBox>, Vec<LayoutLine>) {
    let mut pw = 612.0f64;
    let mut ph = 792.0f64;
    let mut words = Vec::new();
    let mut lines = Vec::new();
    let mut full_text = String::new();
    let mut cur_line: Option<(f64, f64, f64, f64, Vec<WordBox>)> = None;

    let mut pos = 0usize;
    let bytes = xml.as_bytes();
    while pos < bytes.len() {
        let Some(lt_rel) = xml[pos..].find('<') else {
            break;
        };
        let lt = pos + lt_rel;
        let Some(gt_rel) = xml[lt..].find('>') else {
            break;
        };
        let gt = lt + gt_rel;
        let tag = &xml[lt + 1..gt];
        pos = gt + 1;

        if tag.starts_with("page ") || tag == "page" {
            if let Some(w) = xml_attr(tag, "width").and_then(|s| s.parse().ok()) {
                pw = w;
            }
            if let Some(h) = xml_attr(tag, "height").and_then(|s| s.parse().ok()) {
                ph = h;
            }
        } else if tag.starts_with("line ") || tag == "line" {
            let x0 = xml_attr(tag, "xMin").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let y0 = xml_attr(tag, "yMin").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let x1 = xml_attr(tag, "xMax").and_then(|s| s.parse().ok()).unwrap_or(x0);
            let y1 = xml_attr(tag, "yMax").and_then(|s| s.parse().ok()).unwrap_or(y0);
            cur_line = Some((x0, y0, x1, y1, Vec::new()));
        } else if tag == "/line" {
            if let Some((x0, y0, x1, y1, lwords)) = cur_line.take() {
                if !lwords.is_empty() {
                    if !full_text.is_empty() {
                        full_text.push('\n');
                    }
                    for (i, w) in lwords.iter().enumerate() {
                        if i > 0 {
                            full_text.push(' ');
                        }
                        full_text.push_str(&w.text);
                    }
                    lines.push(LayoutLine {
                        x: x0,
                        y: y0,
                        w: (x1 - x0).max(0.0),
                        h: (y1 - y0).max(0.0),
                        words: lwords,
                    });
                }
            }
        } else if tag == "/block" && !full_text.is_empty() && !full_text.ends_with("\n\n") {
            full_text.push('\n');
        } else if tag.starts_with("word ") || tag == "word" {
            let x0 = xml_attr(tag, "xMin").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let y0 = xml_attr(tag, "yMin").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let x1 = xml_attr(tag, "xMax").and_then(|s| s.parse().ok()).unwrap_or(x0);
            let y1 = xml_attr(tag, "yMax").and_then(|s| s.parse().ok()).unwrap_or(y0);
            if let Some(close_rel) = xml[pos..].find("</word>") {
                let raw = &xml[pos..pos + close_rel];
                let text = xml_unescape(raw).trim().to_string();
                pos += close_rel + 7;
                if !text.is_empty() {
                    let wb = WordBox {
                        text,
                        x: x0,
                        y: y0,
                        w: (x1 - x0).max(1.0),
                        h: (y1 - y0).max(1.0),
                    };
                    words.push(wb.clone());
                    if let Some((_, _, _, _, ref mut lwords)) = cur_line {
                        lwords.push(wb);
                    } else {
                        if !full_text.is_empty() {
                            full_text.push(' ');
                        }
                        full_text.push_str(&wb.text);
                    }
                }
            }
        }
    }
    (pw, ph, full_text.trim_end().to_string(), words, lines)
}

/// Full-text search across every PDF page returning bounding boxes & snippets.
pub fn search_pdf(pdf: &[u8], query: &str, case_sensitive: bool) -> AppResult<Json> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(json_obj! {
            "query" => Json::s(query),
            "total" => Json::usize(0),
            "matches" => Json::arr(Vec::new()),
        });
    }
    let page_count = pdf_page_count(pdf)?;
    let q_cmp = if case_sensitive {
        q.to_string()
    } else {
        q.to_lowercase()
    };
    let q_tokens: Vec<&str> = q_cmp.split_whitespace().collect();
    let mut matches = Vec::new();

    for p in 1..=page_count {
        let (_pw, _ph, _full, words) = extract_words_page(pdf, p)?;
        if words.is_empty() || q_tokens.is_empty() {
            continue;
        }
        let cmp_words: Vec<String> = words
            .iter()
            .map(|w| {
                if case_sensitive {
                    w.text.clone()
                } else {
                    w.text.to_lowercase()
                }
            })
            .collect();

        if q_tokens.len() == 1 {
            let needle = q_tokens[0];
            for (i, cw) in cmp_words.iter().enumerate() {
                if cw.contains(needle) {
                    let wb = &words[i];
                    let snippet = build_snippet(&words, i, i + 1);
                    matches.push(json_obj! {
                        "page" => Json::usize(p),
                        "text" => Json::s(&wb.text),
                        "snippet" => Json::s(snippet),
                        "x" => Json::n(wb.x),
                        "y" => Json::n(wb.y),
                        "w" => Json::n(wb.w),
                        "h" => Json::n(wb.h),
                    });
                }
            }
        } else {
            let span = q_tokens.len();
            let mut i = 0;
            while i + span <= cmp_words.len() {
                let mut ok = true;
                for k in 0..span {
                    if k == 0 {
                        if !cmp_words[i + k].ends_with(q_tokens[k])
                            && !cmp_words[i + k].contains(q_tokens[k])
                        {
                            ok = false;
                            break;
                        }
                    } else if k + 1 == span {
                        if !cmp_words[i + k].starts_with(q_tokens[k])
                            && !cmp_words[i + k].contains(q_tokens[k])
                        {
                            ok = false;
                            break;
                        }
                    } else if strip_edge_punct(&cmp_words[i + k]) != strip_edge_punct(q_tokens[k]) {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    let slice = &words[i..i + span];
                    let mut x0 = f64::INFINITY;
                    let mut y0 = f64::INFINITY;
                    let mut x1 = f64::NEG_INFINITY;
                    let mut y1 = f64::NEG_INFINITY;
                    let mut joined = String::new();
                    for (k, w) in slice.iter().enumerate() {
                        if k > 0 {
                            joined.push(' ');
                        }
                        joined.push_str(&w.text);
                        x0 = x0.min(w.x);
                        y0 = y0.min(w.y);
                        x1 = x1.max(w.x + w.w);
                        y1 = y1.max(w.y + w.h);
                    }
                    let snippet = build_snippet(&words, i, i + span);
                    matches.push(json_obj! {
                        "page" => Json::usize(p),
                        "text" => Json::s(joined),
                        "snippet" => Json::s(snippet),
                        "x" => Json::n(x0),
                        "y" => Json::n(y0),
                        "w" => Json::n((x1 - x0).max(1.0)),
                        "h" => Json::n((y1 - y0).max(1.0)),
                    });
                    i += span;
                } else {
                    i += 1;
                }
            }
        }
    }

    Ok(json_obj! {
        "query" => Json::s(query),
        "total" => Json::usize(matches.len()),
        "matches" => Json::arr(matches),
    })
}

fn strip_edge_punct(s: &str) -> &str {
    s.trim_matches(|c: char| !c.is_alphanumeric())
}

fn build_snippet(words: &[WordBox], start: usize, end: usize) -> String {
    let lo = start.saturating_sub(5);
    let hi = (end + 5).min(words.len());
    let mut s = String::new();
    if lo > 0 {
        s.push_str("… ");
    }
    for (i, w) in words[lo..hi].iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&w.text);
    }
    if hi < words.len() {
        s.push_str(" …");
    }
    s
}

/// Overlay or underlay `overlay_pdf` onto `base_pdf` using `qpdf` 12.
pub fn qpdf_overlay(base_pdf: &[u8], overlay_pdf: &[u8], underlay: bool) -> AppResult<Vec<u8>> {
    let base_pages = pdf_page_count(base_pdf)?;
    let ov_pages = pdf_page_count(overlay_pdf)?;
    let tmp = TempDir::new("rusty-overlay")?;
    let base_p = write_tmp(&tmp, "base.pdf", base_pdf)?;
    let ov_p = write_tmp(&tmp, "ov.pdf", overlay_pdf)?;
    let out_p = tmp.join("out.pdf");

    let flag = if underlay { "--underlay" } else { "--overlay" };
    let mut args = vec![
        path_str(&base_p)?.to_string(),
        flag.to_string(),
        path_str(&ov_p)?.to_string(),
    ];
    if ov_pages == 1 && base_pages > 1 {
        args.push("--repeat=1".to_string());
    } else if ov_pages < base_pages {
        args.push(format!("--to=1-{ov_pages}"));
    }
    args.push("--".to_string());
    args.push(path_str(&out_p)?.to_string());

    run_qpdf_owned(&args)?;
    Ok(fs::read(&out_p)?)
}

/// Format a Unicode string as a PDF/pdfmark literal or UTF-16BE hex string.
pub(crate) fn pdfmark_string(s: &str) -> String {
    if s.is_ascii() {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('(');
        for b in s.bytes() {
            match b {
                b'\\' => out.push_str("\\\\"),
                b'(' => out.push_str("\\("),
                b')' => out.push_str("\\)"),
                b'\r' => out.push_str("\\r"),
                b'\n' => out.push_str("\\n"),
                b'\t' => out.push_str("\\t"),
                c if c >= 0x20 && c < 0x7F => out.push(c as char),
                c => out.push_str(&format!("\\{:03o}", c)),
            }
        }
        out.push(')');
        out
    } else {
        let mut out = String::from("<FEFF");
        for u in s.encode_utf16() {
            out.push_str(&format!("{u:04X}"));
        }
        out.push('>');
        out
    }
}

/// Execute Ghostscript `pdfwrite` with a generated `pdfmark` script.
pub(crate) fn run_gs_pdfmark(pdf: &[u8], pdfmark: &str) -> AppResult<Vec<u8>> {
    if !has_bin("gs") {
        return Err(AppError::backend("Ghostscript (`gs`) is required for this operation"));
    }
    let tmp = TempDir::new("rusty-pdfmark")?;
    let in_p = write_tmp(&tmp, "in.pdf", pdf)?;
    let pm_p = write_tmp(&tmp, "mark.ps", pdfmark.as_bytes())?;
    let out_p = tmp.join("out.pdf");
    let args = [
        "-q".to_string(),
        "-dNOPAUSE".to_string(),
        "-dBATCH".to_string(),
        "-dSAFER".to_string(),
        "-sDEVICE=pdfwrite".to_string(),
        "-dCompatibilityLevel=1.7".to_string(),
        format!("-sOutputFile={}", path_str(&out_p)?),
        path_str(&in_p)?.to_string(),
        path_str(&pm_p)?.to_string(),
    ];
    run_cmd_owned("gs", &args)?;
    Ok(fs::read(&out_p)?)
}
