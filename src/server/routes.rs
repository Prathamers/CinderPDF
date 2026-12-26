// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! REST API route dispatch implementing every endpoint in `docs/API_CONTRACT.md`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::json_obj;
use crate::ops::{annotations, backends, diff, inspect, pages, pipeline, security, OutlineItem, RedactBox};
use crate::pdf::builder::{self, OverlayItem};
use crate::server::{AppState, HttpRequest, HttpResponse, VERSION};
use crate::util::{
    base64_decode, base64_encode, parse_hex_color, safe_filename, sha256_hex, AppError, AppResult,
    Json,
};

const DEFAULT_PII_KINDS: &[&str] = &[
    "email", "phone", "ssn", "card", "ipv4", "apikey", "jwt", "iban", "date",
];

pub fn handle(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> HttpResponse {
    match dispatch(req, state) {
        Ok(resp) => resp,
        Err(err) => HttpResponse::from_err(err),
    }
}

fn dispatch(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let m = req.method.as_str();
    let p = req.path.as_str();

    // Dynamic path segments first.
    if let Some(rest) = p.strip_prefix("/api/page/") {
        if let Some((num_str, action)) = rest.split_once('/') {
            let page: usize = num_str
                .parse()
                .map_err(|_| AppError::invalid("invalid page number"))?;
            if page == 0 {
                return Err(AppError::invalid("page number must be >= 1"));
            }
            return match (m, action) {
                ("GET", "render") => page_render(req, state, page, 144, 24, 360),
                ("GET", "thumb") => page_render(req, state, page, 42, 18, 160),
                ("GET", "text") => page_text(state, page),
                _ => Err(AppError::not_found(format!("unknown route {m} {p}"))),
            };
        }
    }

    if let Some(id_str) = p.strip_prefix("/api/xray/object/") {
        let id: u32 = id_str
            .parse()
            .map_err(|_| AppError::invalid("invalid PDF object id"))?;
        return match m {
            "GET" => xray_object_detail(state, id),
            _ => Err(AppError::not_found(format!("unknown route {m} {p}"))),
        };
    }

    if let Some(page_str) = p.strip_prefix("/api/diff/image/") {
        let page: usize = page_str
            .parse()
            .map_err(|_| AppError::invalid("invalid diff page number"))?;
        if page == 0 {
            return Err(AppError::invalid("page number must be >= 1"));
        }
        return match m {
            "GET" => diff_image(req, state, page),
            _ => Err(AppError::not_found(format!("unknown route {m} {p}"))),
        };
    }

    match (m, p) {
        // Session & Health
        ("GET", "/api/status") => status(state),
        ("POST", "/api/doc/demo") => doc_demo(state),
        ("POST", "/api/doc/blank") => doc_blank(req, state),
        ("POST", "/api/doc/upload") => doc_upload(req, state),
        ("POST", "/api/doc/open") => doc_open(req, state),
        ("GET", "/api/doc/download") => doc_download(req, state),
        ("POST", "/api/doc/save") => doc_save(req, state),

        // History / Time-Travel
        ("GET", "/api/history") => history_get(state),
        ("POST", "/api/history/undo") => history_undo(state),
        ("POST", "/api/history/redo") => history_redo(state),
        ("POST", "/api/history/jump") => history_jump(req, state),
        ("POST", "/api/history/checkpoint") => history_checkpoint(req, state),

        // Search
        ("GET", "/api/search") => search(req, state),

        // Page Architect
        ("POST", "/api/pages/reorder") => pages_reorder(req, state),
        ("POST", "/api/pages/rotate") => pages_rotate(req, state),
        ("POST", "/api/pages/delete") => pages_delete(req, state),
        ("POST", "/api/pages/duplicate") => pages_duplicate(req, state),
        ("POST", "/api/pages/reverse") => pages_reverse(state),
        ("POST", "/api/pages/insert") => pages_insert(req, state),
        ("POST", "/api/pages/crop") => pages_crop(req, state),
        ("POST", "/api/pages/resize") => pages_resize(req, state),
        ("POST", "/api/pages/nup") => pages_nup(req, state),
        ("POST", "/api/pages/booklet") => pages_booklet(req, state),
        ("POST", "/api/pages/extract") => pages_extract(req, state),
        ("POST", "/api/pages/merge") => pages_merge(req, state),
        ("POST", "/api/pages/split_blanks") => pages_split_blanks(req, state),

        // Annotations, Watermark, Bates, Header/Footer, Replace, Theme Export
        ("POST", "/api/edit/overlay") => edit_overlay(req, state),
        ("POST", "/api/edit/watermark") => edit_watermark(req, state),
        ("POST", "/api/edit/bates") => edit_bates(req, state),
        ("POST", "/api/edit/header_footer") => edit_header_footer(req, state),
        ("POST", "/api/edit/replace_text") => edit_replace_text(req, state),
        ("POST", "/api/edit/theme_export") => edit_theme_export(req, state),

        // Security, PII Redaction & Forensic Scrub
        ("GET", "/api/security/audit") => security_audit(state),
        ("POST", "/api/security/pii_scan") => security_pii_scan(req, state),
        ("POST", "/api/security/redact") => security_redact(req, state),
        ("POST", "/api/security/scrub") => security_scrub(req, state),
        ("POST", "/api/security/metadata") => security_metadata(req, state),
        ("POST", "/api/security/encrypt") => security_encrypt(req, state),
        ("POST", "/api/security/decrypt") => security_decrypt(req, state),

        // Outline / Bookmarks
        ("GET", "/api/outline") => outline_get(state),
        ("POST", "/api/outline/auto") => outline_auto(state),
        ("POST", "/api/outline/save") => outline_save(req, state),

        // Data Extraction, Forms, Compression & Prepress
        ("GET", "/api/data/tables") => data_tables(req, state),
        ("GET", "/api/data/images") => data_images(state),
        ("GET", "/api/data/links") => data_links(state),
        ("GET", "/api/data/fonts") => data_fonts(state),
        ("GET", "/api/data/attachments") => data_attachments_list(state),
        ("POST", "/api/data/attachments/add") => data_attachments_add(req, state),
        ("POST", "/api/data/attachments/remove") => data_attachments_remove(req, state),
        ("GET", "/api/data/attachments/get") => data_attachments_get(req, state),
        ("GET", "/api/data/xray_size") => data_xray_size(state),
        ("GET", "/api/data/prepress") => data_prepress(state),
        ("GET", "/api/forms") => forms_list(state),
        ("POST", "/api/forms/fill") => forms_fill(req, state),
        ("POST", "/api/forms/flatten") => forms_flatten(state),
        ("POST", "/api/optimize/compress") => optimize_compress(req, state),
        ("POST", "/api/optimize/linearize") => optimize_linearize(state),
        ("POST", "/api/optimize/repair") => optimize_repair(state),
        ("POST", "/api/optimize/pdfa") => optimize_pdfa(state),

        // OCR
        ("GET", "/api/ocr/status") => ocr_status(),
        ("POST", "/api/ocr/run") => ocr_run(req, state),

        // Developer X-Ray Mode
        ("GET", "/api/xray/objects") => xray_objects(req, state),
        ("POST", "/api/xray/patch") => xray_patch(req, state),
        ("GET", "/api/xray/qpdf_json") => xray_qpdf_json(state),

        // Diff Engine
        ("POST", "/api/diff/snapshot") => diff_snapshot(req, state),
        ("POST", "/api/diff/upload") => diff_upload(req, state),

        // Flow / Macro Pipeline
        ("POST", "/api/pipeline/run") => pipeline_run(req, state),

        _ => Err(AppError::not_found(format!("unknown endpoint: {m} {p}"))),
    }
}

// ---------------------------------------------------------------------------
// State helpers
// ---------------------------------------------------------------------------

fn lock_state(state: &Arc<Mutex<AppState>>) -> AppResult<std::sync::MutexGuard<'_, AppState>> {
    state
        .lock()
        .map_err(|_| AppError::backend("application state lock poisoned"))
}

fn require_doc(state: &Arc<Mutex<AppState>>) -> AppResult<(Vec<u8>, String, Option<String>, bool)> {
    let st = lock_state(state)?;
    let bytes = st
        .doc_bytes
        .clone()
        .ok_or_else(|| AppError::not_found("no document is currently loaded"))?;
    Ok((bytes, st.doc_name.clone(), st.source_path.clone(), st.dirty))
}

fn state_response(state: &Arc<Mutex<AppState>>, extra: Vec<(&str, Json)>) -> AppResult<Json> {
    let (doc_opt, name, source_path, dirty, history_json) = {
        let st = lock_state(state)?;
        (
            st.doc_bytes.clone(),
            st.doc_name.clone(),
            st.source_path.clone(),
            st.dirty,
            st.history.to_json(),
        )
    };
    let doc_json = match doc_opt {
        Some(bytes) => inspect::doc_summary(&bytes, &name, source_path.as_deref(), dirty)?,
        None => Json::Null,
    };
    let mut out = json_obj! {
        "ok" => Json::b(true),
        "doc" => doc_json,
        "history" => history_json,
    };
    for (k, v) in extra {
        out.insert(k, v);
    }
    Ok(out)
}

fn load_new_doc(
    state: &Arc<Mutex<AppState>>,
    bytes: Vec<u8>,
    name: String,
    source_path: Option<String>,
    label: &str,
) -> AppResult<HttpResponse> {
    if bytes.is_empty() {
        return Err(AppError::invalid("PDF payload is empty"));
    }
    let summary = inspect::doc_summary(&bytes, &name, source_path.as_deref(), false)?;
    let page_count = summary.get_usize("pageCount").unwrap_or(0);
    let history_json = {
        let mut st = lock_state(state)?;
        st.set_new_doc(bytes, name, source_path, label, page_count);
        st.history.to_json()
    };
    Ok(HttpResponse::json_ok(json_obj! {
        "ok" => Json::b(true),
        "doc" => summary,
        "history" => history_json,
    }))
}

fn commit_revision(
    state: &Arc<Mutex<AppState>>,
    new_bytes: Vec<u8>,
    label: &str,
    extra: Vec<(&str, Json)>,
) -> AppResult<HttpResponse> {
    let (name, source_path) = {
        let st = lock_state(state)?;
        (st.doc_name.clone(), st.source_path.clone())
    };
    let summary = inspect::doc_summary(&new_bytes, &name, source_path.as_deref(), true)?;
    let page_count = summary.get_usize("pageCount").unwrap_or(0);
    let history_json = {
        let mut st = lock_state(state)?;
        st.push_revision(new_bytes, label, page_count);
        st.history.to_json()
    };
    let mut out = json_obj! {
        "ok" => Json::b(true),
        "doc" => summary,
        "history" => history_json,
    };
    for (k, v) in extra {
        out.insert(k, v);
    }
    Ok(HttpResponse::json_ok(out))
}

fn decode_base64_field(raw: &str) -> AppResult<Vec<u8>> {
    let payload = if let Some((_, b64)) = raw.split_once(";base64,") {
        b64
    } else {
        raw
    };
    base64_decode(payload)
}

fn is_json_request(req: &HttpRequest) -> bool {
    if req
        .header("content-type")
        .map(|ct| ct.to_ascii_lowercase().contains("application/json"))
        .unwrap_or(false)
    {
        return true;
    }
    req.body
        .iter()
        .find(|b| !b.is_ascii_whitespace())
        .map(|&b| b == b'{')
        .unwrap_or(false)
}

fn extract_binary_payload(
    req: &HttpRequest,
    default_name: &str,
) -> AppResult<(Vec<u8>, String, Option<Json>)> {
    let q_name = req.query_param("name").map(|s| s.to_string());
    if is_json_request(req) && !req.body.starts_with(b"%PDF-") {
        let body = req.json_body()?;
        let b64 = body
            .get_str("base64")
            .ok_or_else(|| AppError::invalid("missing 'base64' field in JSON body"))?;
        let bytes = decode_base64_field(b64)?;
        let raw_name = body
            .get_str("name")
            .map(|s| s.to_string())
            .or(q_name)
            .unwrap_or_else(|| default_name.to_string());
        let name = safe_filename(&raw_name, default_name);
        return Ok((bytes, name, Some(body)));
    }
    if req.body.is_empty() {
        return Err(AppError::invalid("request body is empty"));
    }
    let name = safe_filename(q_name.as_deref().unwrap_or(default_name), default_name);
    Ok((req.body.clone(), name, None))
}

fn json_scalar_to_string(v: &Json) -> Option<String> {
    match v {
        Json::Str(s) => Some(s.clone()),
        Json::Num(n) => {
            if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
                Some(format!("{}", *n as i64))
            } else {
                Some(format!("{n}"))
            }
        }
        Json::Bool(b) => Some(if *b { "true" } else { "false" }.to_string()),
        Json::Null => Some("null".to_string()),
        _ => None,
    }
}

fn write_file_atomic(target: &Path, bytes: &[u8]) -> AppResult<()> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            let tmp_name = format!(
                ".{}.rusty-tmp",
                target
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("doc.pdf")
            );
            let tmp_path = parent.join(tmp_name);
            if fs::write(&tmp_path, bytes).is_ok() {
                if fs::rename(&tmp_path, target).is_ok() {
                    return Ok(());
                }
                let _ = fs::remove_file(&tmp_path);
            }
        }
    }
    fs::write(target, bytes).map_err(|e| AppError::io(format!("failed to write file: {e}")))
}

// ---------------------------------------------------------------------------
// Session & Health
// ---------------------------------------------------------------------------

fn status(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (engines_json, doc_opt, name, source_path, dirty, history_json) = {
        let st = lock_state(state)?;
        (
            st.engines.to_json(),
            st.doc_bytes.clone(),
            st.doc_name.clone(),
            st.source_path.clone(),
            st.dirty,
            st.history.to_json(),
        )
    };
    let has_doc = doc_opt.is_some();
    let doc_json = match doc_opt {
        Some(bytes) => inspect::doc_summary(&bytes, &name, source_path.as_deref(), dirty)?,
        None => Json::Null,
    };
    Ok(HttpResponse::json_ok(json_obj! {
        "ok" => Json::b(true),
        "app" => Json::s("codename:rusty pdf"),
        "version" => Json::s(VERSION),
        "engines" => engines_json,
        "hasDoc" => Json::b(has_doc),
        "doc" => doc_json,
        "history" => history_json,
    }))
}

fn doc_demo(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let bytes = builder::build_demo_pdf();
    load_new_doc(
        state,
        bytes,
        "rusty-showcase.pdf".to_string(),
        None,
        "Loaded demo showcase",
    )
}

fn doc_blank(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let body = req.json_body()?;
    let page_count = body.get_usize("pages").unwrap_or(1).clamp(1, 200);
    let width = body.get_f64("width").unwrap_or(612.0).clamp(72.0, 4000.0);
    let height = body.get_f64("height").unwrap_or(792.0).clamp(72.0, 4000.0);
    let template = body.get_str("template").unwrap_or("blank");
    let bytes = builder::build_template_pdf(page_count, width, height, template);
    let name = format!("{template}.pdf");
    load_new_doc(
        state,
        bytes,
        name,
        None,
        &format!("New {template} ({page_count}p)"),
    )
}

fn doc_upload(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, name, _) = extract_binary_payload(req, "uploaded.pdf")?;
    load_new_doc(state, bytes, name.clone(), None, &format!("Opened {name}"))
}

fn doc_open(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let body = req.json_body()?;
    let raw_path = body
        .get_str("path")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::invalid("missing 'path' field"))?;
    let p = Path::new(raw_path);
    let canonical = fs::canonicalize(p)
        .map_err(|e| AppError::not_found(format!("cannot access {raw_path}: {e}")))?;
    let bytes = fs::read(&canonical)
        .map_err(|e| AppError::io(format!("failed reading {}: {e}", canonical.display())))?;
    let name = canonical
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("document.pdf")
        .to_string();
    let src = canonical.to_string_lossy().into_owned();
    load_new_doc(state, bytes, name.clone(), Some(src), &format!("Opened {name}"))
}

fn doc_download(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, current_name, _, _) = require_doc(state)?;
    let name = req
        .query_param("name")
        .filter(|s| !s.trim().is_empty())
        .map(|s| safe_filename(s, "document.pdf"))
        .unwrap_or_else(|| safe_filename(&current_name, "document.pdf"));
    Ok(HttpResponse::download("application/pdf", &name, bytes))
}

fn doc_save(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let body = req.json_body()?;
    let (bytes, _, source_path, _) = require_doc(state)?;
    let dest = body
        .get_str("path")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or(source_path)
        .ok_or_else(|| {
            AppError::invalid("no save path provided and current document has no source path")
        })?;
    let dest_path = Path::new(&dest);
    write_file_atomic(dest_path, &bytes)?;
    let final_path = fs::canonicalize(dest_path)
        .unwrap_or_else(|_| dest_path.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let new_name = dest_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("document.pdf")
        .to_string();
    let digest = sha256_hex(&bytes);
    {
        let mut st = lock_state(state)?;
        st.source_path = Some(final_path.clone());
        st.doc_name = new_name;
        st.dirty = false;
    }
    Ok(HttpResponse::json_ok(json_obj! {
        "ok" => Json::b(true),
        "path" => Json::s(final_path),
        "size" => Json::usize(bytes.len()),
        "sha256" => Json::s(digest),
    }))
}

// ---------------------------------------------------------------------------
// History / Time-Travel
// ---------------------------------------------------------------------------

fn history_get(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let history = lock_state(state)?.history.to_json();
    Ok(HttpResponse::json_ok(json_obj! {
        "ok" => Json::b(true),
        "history" => history,
    }))
}

fn history_undo(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    {
        let mut st = lock_state(state)?;
        let bytes = st
            .history
            .undo()
            .ok_or_else(|| AppError::conflict("nothing to undo"))?;
        st.doc_bytes = Some(bytes);
        st.dirty = true;
    }
    Ok(HttpResponse::json_ok(state_response(state, vec![])?))
}

fn history_redo(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    {
        let mut st = lock_state(state)?;
        let bytes = st
            .history
            .redo()
            .ok_or_else(|| AppError::conflict("nothing to redo"))?;
        st.doc_bytes = Some(bytes);
        st.dirty = true;
    }
    Ok(HttpResponse::json_ok(state_response(state, vec![])?))
}

fn history_jump(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let body = req.json_body()?;
    let index = body
        .get_usize("index")
        .ok_or_else(|| AppError::invalid("missing or invalid 'index'"))?;
    {
        let mut st = lock_state(state)?;
        let bytes = st
            .history
            .jump(index)
            .ok_or_else(|| AppError::not_found(format!("history index {index} out of range")))?;
        st.doc_bytes = Some(bytes);
        st.dirty = true;
    }
    Ok(HttpResponse::json_ok(state_response(state, vec![])?))
}

fn history_checkpoint(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let body = req.json_body()?;
    let label = body.get_str("label").unwrap_or("Checkpoint");
    let history = {
        let mut st = lock_state(state)?;
        if !st.history.checkpoint(label) {
            return Err(AppError::not_found("no active snapshot to checkpoint"));
        }
        st.history.to_json()
    };
    Ok(HttpResponse::json_ok(json_obj! {
        "ok" => Json::b(true),
        "history" => history,
    }))
}

// ---------------------------------------------------------------------------
// Rendering, Text Geometry & Search
// ---------------------------------------------------------------------------

fn page_render(
    req: &HttpRequest,
    state: &Arc<Mutex<AppState>>,
    page: usize,
    default_dpi: u32,
    min_dpi: u32,
    max_dpi: u32,
) -> AppResult<HttpResponse> {
    let dpi = req
        .query_param("dpi")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(default_dpi)
        .clamp(min_dpi, max_dpi);

    let (bytes, cache_key) = {
        let mut st = lock_state(state)?;
        let short_hash = st.current_short_hash().unwrap_or_default();
        if !short_hash.is_empty() {
            if let Some(cached) = st.render_cache.get(&short_hash, page, dpi) {
                return Ok(HttpResponse::bytes(200, "image/png", cached));
            }
        }
        let doc = st
            .doc_bytes
            .clone()
            .ok_or_else(|| AppError::not_found("no document is currently loaded"))?;
        (doc, short_hash)
    };

    let png = backends::render_page_png(&bytes, page, dpi)?;
    if !cache_key.is_empty() {
        if let Ok(mut st) = state.lock() {
            st.render_cache.insert(cache_key, page, dpi, png.clone());
        }
    }
    Ok(HttpResponse::bytes(200, "image/png", png))
}

fn page_text(state: &Arc<Mutex<AppState>>, page: usize) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let (width, height, full_text, words) = backends::extract_words_page(&bytes, page)?;
    let word_json: Vec<Json> = words
        .into_iter()
        .map(|w| {
            json_obj! {
                "text" => Json::s(w.text),
                "x" => Json::n(w.x),
                "y" => Json::n(w.y),
                "w" => Json::n(w.w),
                "h" => Json::n(w.h),
            }
        })
        .collect();
    Ok(HttpResponse::json_ok(json_obj! {
        "ok" => Json::b(true),
        "page" => Json::usize(page),
        "width" => Json::n(width),
        "height" => Json::n(height),
        "fullText" => Json::s(full_text),
        "words" => Json::arr(word_json),
    }))
}

fn search(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let query = req.query_param("q").unwrap_or("");
    let case_sensitive = matches!(req.query_param("case"), Some("1") | Some("true"));
    let mut res = backends::search_pdf(&bytes, query, case_sensitive)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

// ---------------------------------------------------------------------------
// Page Architect
// ---------------------------------------------------------------------------

fn pages_reorder(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let order_arr = body
        .get_arr("order")
        .ok_or_else(|| AppError::invalid("missing 'order' array"))?;
    let mut order = Vec::with_capacity(order_arr.len());
    for v in order_arr {
        let p = v
            .as_usize()
            .filter(|&n| n >= 1)
            .ok_or_else(|| AppError::invalid("page order entries must be 1-indexed integers"))?;
        order.push(p);
    }
    let out = pages::reorder(&bytes, &order)?;
    commit_revision(state, out, "Reorder pages", vec![])
}

fn pages_rotate(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let spec = body.get_str("pages").unwrap_or("all");
    let degrees = body.get_i64("degrees").unwrap_or(90) as i32;
    let out = pages::rotate(&bytes, spec, degrees)?;
    commit_revision(state, out, &format!("Rotate {spec} ({degrees}°)"), vec![])
}

fn pages_delete(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let spec = body
        .get_str("pages")
        .ok_or_else(|| AppError::invalid("missing 'pages' spec"))?;
    let out = pages::delete(&bytes, spec)?;
    commit_revision(state, out, &format!("Delete pages {spec}"), vec![])
}

fn pages_duplicate(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let spec = body
        .get_str("pages")
        .ok_or_else(|| AppError::invalid("missing 'pages' spec"))?;
    let out = pages::duplicate(&bytes, spec)?;
    commit_revision(state, out, &format!("Duplicate pages {spec}"), vec![])
}

fn pages_reverse(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let out = pages::reverse(&bytes)?;
    commit_revision(state, out, "Reverse pages", vec![])
}

fn pages_insert(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let after = body.get_usize("after").unwrap_or(0);
    let count = body.get_usize("count").unwrap_or(1).clamp(1, 100);
    let template = body.get_str("template").unwrap_or("blank");
    let size = body.get_str("size").unwrap_or("letter");
    let out = pages::insert_template(&bytes, after, count, template, size)?;
    commit_revision(
        state,
        out,
        &format!("Insert {count} {template} after p.{after}"),
        vec![],
    )
}

fn pages_crop(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let spec = body.get_str("pages").unwrap_or("all");
    let mode = body.get_str("mode").unwrap_or("auto");
    let margin_pt = body.get_f64("marginPt").unwrap_or(18.0);
    let top = body.get_f64("top").unwrap_or(0.0);
    let right = body.get_f64("right").unwrap_or(0.0);
    let bottom = body.get_f64("bottom").unwrap_or(0.0);
    let left = body.get_f64("left").unwrap_or(0.0);
    let out = pages::crop(&bytes, spec, mode, margin_pt, top, right, bottom, left)?;
    commit_revision(state, out, &format!("Crop ({mode})"), vec![])
}

fn pages_resize(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let spec = body.get_str("pages").unwrap_or("all");
    let size = body.get_str("size").unwrap_or("letter");
    let out = pages::resize(&bytes, spec, size)?;
    commit_revision(state, out, &format!("Resize {spec} → {size}"), vec![])
}

fn pages_nup(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let grid = body.get_str("grid").unwrap_or("2x2");
    let size = body.get_str("size").unwrap_or("letter");
    let margin = body.get_f64("margin").unwrap_or(16.0);
    let out = pages::nup(&bytes, grid, size, margin)?;
    commit_revision(state, out, &format!("N-up {grid}"), vec![])
}

fn pages_booklet(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let size = body.get_str("size").unwrap_or("letter");
    let out = pages::booklet(&bytes, size)?;
    commit_revision(state, out, &format!("Booklet imposition ({size})"), vec![])
}

fn pages_extract(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, name, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let spec = body
        .get_str("pages")
        .ok_or_else(|| AppError::invalid("missing 'pages' spec"))?;
    let (extracted, count) = pages::extract(&bytes, spec)?;
    let stem = name.strip_suffix(".pdf").unwrap_or(&name);
    let filename = safe_filename(&format!("{stem}-extract.pdf"), "extracted.pdf");
    if req.query_param("mode") == Some("json") {
        return Ok(HttpResponse::json_ok(json_obj! {
            "ok" => Json::b(true),
            "base64" => Json::s(base64_encode(&extracted)),
            "filename" => Json::s(filename),
            "size" => Json::usize(extracted.len()),
            "pageCount" => Json::usize(count),
        }));
    }
    Ok(HttpResponse::download("application/pdf", &filename, extracted))
}

fn pages_merge(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (base, _, _, _) = require_doc(state)?;
    let (other, other_name, body_opt) = extract_binary_payload(req, "merge.pdf")?;
    let position = body_opt
        .as_ref()
        .and_then(|b| b.get_str("position"))
        .or_else(|| req.query_param("position"))
        .unwrap_or("end");
    let out = pages::merge(&base, &other, position)?;
    commit_revision(
        state,
        out,
        &format!("Merge {other_name} ({position})"),
        vec![],
    )
}

fn pages_split_blanks(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let threshold = body.get_f64("threshold").unwrap_or(0.992);
    let remove = body.get_bool("remove").unwrap_or(false);
    let info = pages::detect_blanks(&bytes, threshold)?;
    let blanks = info.get("blanks").cloned().unwrap_or_else(|| Json::arr(vec![]));
    let segments = info
        .get("segments")
        .cloned()
        .unwrap_or_else(|| Json::arr(vec![]));
    if remove {
        let (new_bytes, removed) = pages::remove_blanks(&bytes, threshold)?;
        let removed_json = Json::arr(removed.iter().map(|&p| Json::usize(p)).collect());
        if !removed.is_empty() {
            return commit_revision(
                state,
                new_bytes,
                &format!("Strip {} blank page(s)", removed.len()),
                vec![
                    ("blanks", blanks),
                    ("segments", segments),
                    ("removed", removed_json),
                ],
            );
        }
        return Ok(HttpResponse::json_ok(state_response(
            state,
            vec![
                ("blanks", blanks),
                ("segments", segments),
                ("removed", removed_json),
            ],
        )?));
    }
    Ok(HttpResponse::json_ok(json_obj! {
        "ok" => Json::b(true),
        "blanks" => blanks,
        "segments" => segments,
    }))
}

// ---------------------------------------------------------------------------
// Annotations, Watermark, Bates, Header/Footer, Replace, Theme Export
// ---------------------------------------------------------------------------

fn parse_overlay_items(arr: &[Json]) -> AppResult<Vec<OverlayItem>> {
    let mut items = Vec::with_capacity(arr.len());
    for entry in arr {
        let kind = entry.get_str("kind").unwrap_or("text").to_string();
        let default_color = match kind.as_str() {
            "highlight" => (1.0, 0.92, 0.25),
            "redact_bar" => (0.0, 0.0, 0.0),
            "check" => (0.12, 0.56, 0.28),
            "cross" => (0.82, 0.19, 0.14),
            _ => (0.08, 0.08, 0.08),
        };
        let default_opacity = if kind == "highlight" { 0.35 } else { 1.0 };
        let color = entry
            .get_str("color")
            .map(|c| parse_hex_color(c, default_color))
            .unwrap_or(default_color);
        let bg = entry
            .get_str("bg")
            .filter(|s| !s.trim().is_empty())
            .map(|c| parse_hex_color(c, (1.0, 1.0, 0.85)));
        let points = entry
            .get_arr("points")
            .map(|pts| {
                pts.iter()
                    .filter_map(|p| {
                        let pair = p.as_arr()?;
                        Some((pair.first()?.as_f64()?, pair.get(1)?.as_f64()?))
                    })
                    .collect()
            })
            .unwrap_or_default();
        items.push(OverlayItem {
            kind,
            page: entry.get_usize("page").unwrap_or(1).max(1),
            x: entry.get_f64("x").unwrap_or(0.0),
            y: entry.get_f64("y").unwrap_or(0.0),
            w: entry.get_f64("w").unwrap_or(0.0),
            h: entry.get_f64("h").unwrap_or(0.0),
            text: entry.get_str("text").unwrap_or("").to_string(),
            font_size: entry.get_f64("fontSize").unwrap_or(12.0),
            color,
            bg,
            opacity: entry.get_f64("opacity").unwrap_or(default_opacity),
            border: entry.get_bool("border").unwrap_or(false),
            points,
            angle: entry.get_f64("angle").unwrap_or(0.0),
            tiled: entry.get_bool("tiled").unwrap_or(false),
        });
    }
    Ok(items)
}

fn edit_overlay(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let raw_items = body
        .get_arr("items")
        .ok_or_else(|| AppError::invalid("missing 'items' array"))?;
    let items = parse_overlay_items(raw_items)?;
    let flatten = body.get_bool("flatten").unwrap_or(true);
    let count = items.len();
    let out = annotations::apply_overlay(&bytes, &items, flatten)?;
    commit_revision(state, out, &format!("Apply {count} overlay item(s)"), vec![])
}

fn edit_watermark(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let text = body
        .get_str("text")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::invalid("missing watermark 'text'"))?;
    let pages = body.get_str("pages").unwrap_or("all");
    let tiled = body.get_bool("tiled").unwrap_or(true);
    let angle = body.get_f64("angle").unwrap_or(-35.0);
    let font_size = body.get_f64("fontSize").unwrap_or(44.0);
    let opacity = body.get_f64("opacity").unwrap_or(0.14);
    let color = body
        .get_str("color")
        .map(|c| parse_hex_color(c, (0.85, 0.31, 0.16)))
        .unwrap_or((0.85, 0.31, 0.16));
    let out = annotations::apply_watermark(&bytes, text, pages, tiled, angle, font_size, opacity, color)?;
    commit_revision(state, out, &format!("Watermark \"{text}\""), vec![])
}

fn edit_bates(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let prefix = body.get_str("prefix").unwrap_or("EX-");
    let suffix = body.get_str("suffix").unwrap_or("");
    let start = body.get("start").and_then(|v| v.as_u64()).unwrap_or(1);
    let digits = body.get_usize("digits").unwrap_or(5).clamp(1, 12);
    let position = body.get_str("position").unwrap_or("bottom-right");
    let font_size = body.get_f64("fontSize").unwrap_or(9.0);
    let color = body
        .get_str("color")
        .map(|c| parse_hex_color(c, (0.27, 0.27, 0.25)))
        .unwrap_or((0.27, 0.27, 0.25));
    let pages = body.get_str("pages").unwrap_or("all");
    let out = annotations::apply_bates(
        &bytes, prefix, suffix, start, digits, position, font_size, color, pages,
    )?;
    commit_revision(
        state,
        out,
        &format!("Bates stamp {prefix}{start:0digits$}{suffix}"),
        vec![],
    )
}

fn edit_header_footer(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, file_name, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let hl = body.get_str("headerLeft").unwrap_or("");
    let hc = body.get_str("headerCenter").unwrap_or("");
    let hr = body.get_str("headerRight").unwrap_or("");
    let fl = body.get_str("footerLeft").unwrap_or("");
    let fc = body.get_str("footerCenter").unwrap_or("");
    let fr = body.get_str("footerRight").unwrap_or("");
    let font_size = body.get_f64("fontSize").unwrap_or(9.0);
    let color = body
        .get_str("color")
        .map(|c| parse_hex_color(c, (0.33, 0.33, 0.31)))
        .unwrap_or((0.33, 0.33, 0.31));
    let margin = body.get_f64("margin").unwrap_or(24.0);
    let pages = body.get_str("pages").unwrap_or("all");
    let out = annotations::apply_header_footer(
        &bytes, hl, hc, hr, fl, fc, fr, font_size, color, margin, &file_name, pages,
    )?;
    commit_revision(state, out, "Header / Footer", vec![])
}

fn edit_replace_text(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let find = body
        .get_str("find")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::invalid("missing 'find' text"))?;
    let replace = body.get_str("replace").unwrap_or("");
    let case_sensitive = body.get_bool("caseSensitive").unwrap_or(false);
    let pages = body.get_str("pages").unwrap_or("all");
    let (out, replaced_count, mode, message) =
        annotations::replace_text(&bytes, find, replace, case_sensitive, pages)?;
    commit_revision(
        state,
        out,
        &format!("Replace \"{find}\" ({replaced_count})"),
        vec![
            ("replacedCount", Json::usize(replaced_count)),
            ("mode", Json::s(mode)),
            ("message", Json::s(message)),
        ],
    )
}

fn edit_theme_export(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let mode = body.get_str("mode").unwrap_or("ink-saver");
    let out = annotations::apply_theme_export(&bytes, mode)?;
    commit_revision(state, out, &format!("Theme export: {mode}"), vec![])
}

// ---------------------------------------------------------------------------
// Security, PII Redaction & Forensic Scrub
// ---------------------------------------------------------------------------

fn security_audit(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut audit = security::forensic_audit(&bytes)?;
    audit.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(audit))
}

fn security_pii_scan(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let kinds: Vec<String> = match body.get_arr("kinds") {
        Some(arr) if !arr.is_empty() => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        _ => DEFAULT_PII_KINDS.iter().map(|s| (*s).to_string()).collect(),
    };
    let custom = body
        .get_str("customRegex")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut res = security::pii_scan(&bytes, &kinds, custom)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn security_redact(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let raw_boxes = body
        .get_arr("boxes")
        .ok_or_else(|| AppError::invalid("missing 'boxes' array"))?;
    let mut boxes = Vec::with_capacity(raw_boxes.len());
    for b in raw_boxes {
        boxes.push(RedactBox {
            page: b.get_usize("page").unwrap_or(1).max(1),
            x: b.get_f64("x").unwrap_or(0.0),
            y: b.get_f64("y").unwrap_or(0.0),
            w: b.get_f64("w").unwrap_or(0.0),
            h: b.get_f64("h").unwrap_or(0.0),
            label: b.get_str("label").unwrap_or("").to_string(),
        });
    }
    let burn_in = body.get_bool("burnIn").unwrap_or(true);
    let dpi = body.get("dpi").and_then(|v| v.as_u64()).unwrap_or(180).clamp(72, 300) as u32;
    let color = body
        .get_str("color")
        .map(|c| parse_hex_color(c, (0.0, 0.0, 0.0)))
        .unwrap_or((0.0, 0.0, 0.0));
    let label_color = body
        .get_str("labelColor")
        .map(|c| parse_hex_color(c, (1.0, 1.0, 1.0)))
        .unwrap_or((1.0, 1.0, 1.0));
    let (out, count, burned) = security::redact(&bytes, &boxes, burn_in, dpi, color, label_color)?;
    commit_revision(
        state,
        out,
        &format!(
            "Redact {count} region(s){}",
            if burned { " [burn-in]" } else { "" }
        ),
        vec![
            ("redactedCount", Json::usize(count)),
            ("burnedIn", Json::b(burned)),
        ],
    )
}

fn security_scrub(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let metadata = body.get_bool("metadata").unwrap_or(true);
    let xmp = body.get_bool("xmp").unwrap_or(true);
    let actions = body.get_bool("actions").unwrap_or(true);
    let embedded = body.get_bool("embedded").unwrap_or(true);
    let annotations = body.get_bool("annotations").unwrap_or(false);
    let history = body.get_bool("history").unwrap_or(true);
    let (out, removed, before_score, after_score) =
        security::scrub(&bytes, metadata, xmp, actions, embedded, annotations, history)?;
    let removed_json = Json::arr(removed.into_iter().map(Json::s).collect());
    commit_revision(
        state,
        out,
        &format!("Forensic scrub ({before_score}→{after_score})"),
        vec![
            ("removed", removed_json),
            ("beforeScore", Json::i(before_score)),
            ("afterScore", Json::i(after_score)),
        ],
    )
}

fn security_metadata(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let clear_others = body.get_bool("clearOthers").unwrap_or(false);
    let mut fields = BTreeMap::new();
    for (json_key, pdf_key) in [
        ("title", "Title"),
        ("author", "Author"),
        ("subject", "Subject"),
        ("keywords", "Keywords"),
        ("creator", "Creator"),
        ("producer", "Producer"),
    ] {
        if let Some(val) = body.get_str(json_key) {
            fields.insert(pdf_key.to_string(), val.to_string());
        }
    }
    let out = security::update_metadata(&bytes, &fields, clear_others)?;
    commit_revision(state, out, "Update metadata", vec![])
}

fn security_encrypt(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let user_pw = body
        .get_str("userPassword")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::invalid("missing 'userPassword'"))?;
    let owner_pw = body.get_str("ownerPassword").unwrap_or(user_pw);
    let allow_print = body.get_bool("allowPrint").unwrap_or(true);
    let allow_copy = body.get_bool("allowCopy").unwrap_or(false);
    let allow_modify = body.get_bool("allowModify").unwrap_or(false);
    let out = security::encrypt(&bytes, user_pw, owner_pw, allow_print, allow_copy, allow_modify)?;
    commit_revision(state, out, "Encrypt PDF (AES-256)", vec![])
}

fn security_decrypt(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let password = body
        .get_str("password")
        .ok_or_else(|| AppError::invalid("missing 'password'"))?;
    let out = security::decrypt(&bytes, password)?;
    commit_revision(state, out, "Decrypt PDF", vec![])
}

// ---------------------------------------------------------------------------
// Outline / Bookmarks
// ---------------------------------------------------------------------------

fn outline_get(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::get_outline(&bytes)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn outline_auto(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::auto_outline(&bytes)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn outline_save(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let raw_items = body
        .get_arr("items")
        .ok_or_else(|| AppError::invalid("missing 'items' array"))?;
    let items: Vec<OutlineItem> = raw_items
        .iter()
        .enumerate()
        .map(|(i, v)| OutlineItem {
            id: v
                .get_str("id")
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("bm-{i}")),
            title: v.get_str("title").unwrap_or("Untitled").to_string(),
            page: v.get_usize("page").unwrap_or(1).max(1),
            level: v.get_usize("level").unwrap_or(1).clamp(1, 6),
        })
        .collect();
    let count = items.len();
    let out = inspect::save_outline(&bytes, &items)?;
    commit_revision(state, out, &format!("Save outline ({count} items)"), vec![])
}

// ---------------------------------------------------------------------------
// Data Extraction, Forms, Compression & Prepress
// ---------------------------------------------------------------------------

fn data_tables(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let page = req
        .query_param("page")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let mut res = inspect::extract_tables(&bytes, page)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn data_images(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::extract_images_info(&bytes)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn data_links(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::extract_links(&bytes)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn data_fonts(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::extract_fonts(&bytes)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn data_attachments_list(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::list_attachments(&bytes)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn data_attachments_add(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let q_name = req.query_param("name");
    let (payload, name) = if req
        .header("content-type")
        .map(|ct| ct.to_ascii_lowercase().contains("application/json"))
        .unwrap_or(false)
    {
        if let Ok(body) = req.json_body() {
            if let Some(b64) = body.get_str("base64") {
                let raw = decode_base64_field(b64)?;
                let n = safe_filename(
                    body.get_str("name")
                        .or(q_name)
                        .unwrap_or("attachment.bin"),
                    "attachment.bin",
                );
                (raw, n)
            } else {
                if req.body.is_empty() {
                    return Err(AppError::invalid("attachment body is empty"));
                }
                let n = safe_filename(q_name.unwrap_or("attachment.json"), "attachment.json");
                (req.body.clone(), n)
            }
        } else {
            if req.body.is_empty() {
                return Err(AppError::invalid("attachment body is empty"));
            }
            let n = safe_filename(q_name.unwrap_or("attachment.bin"), "attachment.bin");
            (req.body.clone(), n)
        }
    } else {
        if req.body.is_empty() {
            return Err(AppError::invalid("attachment body is empty"));
        }
        let n = safe_filename(q_name.unwrap_or("attachment.bin"), "attachment.bin");
        (req.body.clone(), n)
    };
    let out = inspect::add_attachment(&bytes, &name, &payload)?;
    commit_revision(state, out, &format!("Attach {name}"), vec![])
}

fn data_attachments_remove(
    req: &HttpRequest,
    state: &Arc<Mutex<AppState>>,
) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let name = body
        .get_str("name")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::invalid("missing attachment 'name'"))?;
    let out = inspect::remove_attachment(&bytes, name)?;
    commit_revision(state, out, &format!("Remove attachment {name}"), vec![])
}

fn data_attachments_get(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let name = req
        .query_param("name")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::invalid("missing 'name' query parameter"))?;
    let data = inspect::get_attachment(&bytes, name)?;
    Ok(HttpResponse::download(
        "application/octet-stream",
        name,
        data,
    ))
}

fn data_xray_size(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::size_xray(&bytes)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn data_prepress(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::prepress_check(&bytes)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn forms_list(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::list_forms(&bytes)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn forms_fill(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let values_obj = body
        .get("values")
        .and_then(|v| v.as_obj())
        .ok_or_else(|| AppError::invalid("missing 'values' object"))?;
    let mut values = BTreeMap::new();
    for (k, v) in values_obj {
        if let Some(s) = json_scalar_to_string(v) {
            values.insert(k.clone(), s);
        }
    }
    let flatten = body.get_bool("flatten").unwrap_or(false);
    let out = inspect::fill_forms(&bytes, &values, flatten)?;
    commit_revision(
        state,
        out,
        if flatten {
            "Fill & flatten form"
        } else {
            "Fill form fields"
        },
        vec![],
    )
}

fn forms_flatten(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let out = inspect::flatten_pdf(&bytes)?;
    commit_revision(state, out, "Flatten annotations & forms", vec![])
}

fn optimize_compress(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let preset = body.get_str("preset").unwrap_or("turbo");
    let dedupe = body.get_bool("dedupe").unwrap_or(true);
    let strip_meta = body.get_bool("stripMeta").unwrap_or(false);
    let report = crate::ops::compress::compress_with_report(&bytes, preset, dedupe, strip_meta)?;
    let label = format!("Compress ({})", report.preset);
    let extra = report.to_extra_fields();
    commit_revision(state, report.bytes, &label, extra)
}

fn optimize_linearize(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let out = inspect::linearize_pdf(&bytes)?;
    commit_revision(state, out, "Linearize (Fast Web View)", vec![])
}

fn ocr_status() -> AppResult<HttpResponse> {
    let st = crate::ops::ocr::detect_ocr_status();
    let mut obj = json_obj! { "ok" => Json::b(true) };
    if let Some(m) = st.as_obj() {
        for (k, v) in m {
            obj.insert(k.clone(), v.clone());
        }
    }
    Ok(HttpResponse::json_ok(obj))
}

fn ocr_run(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let opts = crate::ops::ocr::OcrOptions {
        page_spec: body.get_str("pages").unwrap_or("all").to_string(),
        lang: body.get_str("lang").unwrap_or("eng").to_string(),
        dpi: body.get_usize("dpi").unwrap_or(200) as u32,
        psm: body.get_usize("psm").unwrap_or(3) as u32,
        mode: body.get_str("mode").unwrap_or("searchable").to_string(),
        engine: body.get_str("engine").unwrap_or("auto").to_string(),
    };
    let result = crate::ops::ocr::ocr_pdf(&bytes, &opts)?;
    let extra = result.to_extra_fields();
    if let Some(new_pdf) = result.bytes {
        commit_revision(
            state,
            new_pdf,
            &format!("OCR ({} words)", result.words_found),
            extra,
        )
    } else {
        let mut resp = json_obj! { "ok" => Json::b(true) };
        for (k, v) in extra {
            resp.insert(k, v);
        }
        Ok(HttpResponse::json_ok(resp))
    }
}

fn optimize_repair(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let out = inspect::repair_pdf(&bytes)?;
    commit_revision(state, out, "Repair PDF structure", vec![])
}

fn optimize_pdfa(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let out = inspect::convert_pdfa(&bytes)?;
    commit_revision(state, out, "Convert PDF/A", vec![])
}

// ---------------------------------------------------------------------------
// Developer X-Ray Mode
// ---------------------------------------------------------------------------

fn xray_objects(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let limit = req
        .query_param("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(250)
        .clamp(1, 5000);
    let filter = req.query_param("filter").unwrap_or("");
    let mut res = inspect::xray_objects(&bytes, limit, filter)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn xray_object_detail(state: &Arc<Mutex<AppState>>, id: u32) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let mut res = inspect::xray_object_detail(&bytes, id)?;
    res.insert("ok", Json::b(true));
    Ok(HttpResponse::json_ok(res))
}

fn xray_patch(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let id = body
        .get("id")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| AppError::invalid("missing object 'id'"))? as u32;
    let key = body
        .get_str("key")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::invalid("missing dictionary 'key'"))?;
    let val = body
        .get("value")
        .and_then(json_scalar_to_string)
        .ok_or_else(|| AppError::invalid("missing or unsupported 'value'"))?;
    let out = inspect::xray_patch(&bytes, id, key, &val)?;
    commit_revision(state, out, &format!("X-Ray patch {id} {key}"), vec![])
}

fn xray_qpdf_json(state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, _, _, _) = require_doc(state)?;
    let json = inspect::qpdf_json(&bytes, 120 * 1024)?;
    Ok(HttpResponse::json_ok(json_obj! {
        "ok" => Json::b(true),
        "json" => Json::s(json),
    }))
}

// ---------------------------------------------------------------------------
// Diff Engine
// ---------------------------------------------------------------------------

fn diff_snapshot(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let body = req.json_body()?;
    let from_idx = body
        .get_usize("fromIndex")
        .ok_or_else(|| AppError::invalid("missing 'fromIndex'"))?;
    let (left, left_name, right, right_name) = {
        let st = lock_state(state)?;
        let to_idx = body
            .get_usize("toIndex")
            .or_else(|| st.history.current_index())
            .ok_or_else(|| AppError::not_found("no target snapshot available"))?;
        let l = st
            .history
            .bytes_at(from_idx)
            .ok_or_else(|| AppError::not_found(format!("snapshot {from_idx} not found")))?;
        let r = st
            .history
            .bytes_at(to_idx)
            .ok_or_else(|| AppError::not_found(format!("snapshot {to_idx} not found")))?;
        let l_entry = st.history.entry_at(from_idx);
        let r_entry = st.history.entry_at(to_idx);
        let lname = l_entry
            .map(|e| format!("#{from_idx} {} ({})", e.label, e.short_hash))
            .unwrap_or_else(|| format!("Snapshot #{from_idx}"));
        let rname = r_entry
            .map(|e| format!("#{to_idx} {} ({})", e.label, e.short_hash))
            .unwrap_or_else(|| format!("Snapshot #{to_idx}"));
        (l, lname, r, rname)
    };
    let mut result = diff::diff_pdfs(&left, &left_name, &right, &right_name)?;
    result.insert("ok", Json::b(true));
    if let Ok(mut st) = state.lock() {
        st.last_diff = Some((left, right));
    }
    Ok(HttpResponse::json_ok(result))
}

fn diff_upload(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (left, left_name, _, _) = require_doc(state)?;
    let (right, right_name, _) = extract_binary_payload(req, "compare.pdf")?;
    let mut result = diff::diff_pdfs(&left, &left_name, &right, &right_name)?;
    result.insert("ok", Json::b(true));
    if let Ok(mut st) = state.lock() {
        st.last_diff = Some((left, right));
    }
    Ok(HttpResponse::json_ok(result))
}

fn diff_image(
    req: &HttpRequest,
    state: &Arc<Mutex<AppState>>,
    page: usize,
) -> AppResult<HttpResponse> {
    let dpi = req
        .query_param("dpi")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(100)
        .clamp(36, 200);
    let (left, right) = {
        let st = lock_state(state)?;
        st.last_diff
            .clone()
            .ok_or_else(|| AppError::not_found("run a diff comparison before requesting diff images"))?
    };
    let png = diff::render_visual_diff_png(&left, &right, page, dpi)?;
    Ok(HttpResponse::bytes(200, "image/png", png))
}

// ---------------------------------------------------------------------------
// Flow / Macro Pipeline
// ---------------------------------------------------------------------------

fn pipeline_run(req: &HttpRequest, state: &Arc<Mutex<AppState>>) -> AppResult<HttpResponse> {
    let (bytes, file_name, _, _) = require_doc(state)?;
    let body = req.json_body()?;
    let steps = body
        .get_arr("steps")
        .ok_or_else(|| AppError::invalid("missing 'steps' array"))?;
    if steps.is_empty() {
        return Err(AppError::invalid("pipeline must contain at least one step"));
    }
    let label = body.get_str("label").unwrap_or("Custom Flow");
    let (out, log, cli_cmd) = pipeline::run_pipeline(&bytes, &file_name, steps)?;
    commit_revision(
        state,
        out,
        label,
        vec![("log", log), ("cliCommand", Json::s(cli_cmd))],
    )
}
