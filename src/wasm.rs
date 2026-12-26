// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! WASM / Web Worker linear-memory ABI facade for `codename:rusty pdf`.
//!
//! Keeps PDF bytes strictly inside WASM linear memory with zero filesystem or subprocess calls.
//! Native callers and future `wasm32-unknown-unknown` builds share the exact same pure-Rust
//! structural redaction and verification logic in `crate::pdf::redact`.

use std::cell::RefCell;

use crate::json_obj;
use crate::pdf::redact::{redact_region_verified, verify_redaction, RedactOptions, RedactRect};
use crate::util::Json;

thread_local! {
    static LAST_OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static LAST_META_JSON: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static LAST_ERROR: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Allocate `len` bytes inside linear memory for host/Worker writes.
#[no_mangle]
pub extern "C" fn rusty_pdf_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Free a buffer previously allocated by `rusty_pdf_alloc`.
///
/// # Safety
/// `ptr` and `len` must match a prior `rusty_pdf_alloc(len)` call.
#[no_mangle]
pub unsafe extern "C" fn rusty_pdf_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        let _ = Vec::from_raw_parts(ptr, 0, len);
    }
}

/// Pointer to the most recent output PDF bytes (inside WASM memory).
#[no_mangle]
pub extern "C" fn rusty_pdf_out_ptr() -> *const u8 {
    LAST_OUTPUT.with(|b| b.borrow().as_ptr())
}

/// Byte length of the most recent output PDF bytes.
#[no_mangle]
pub extern "C" fn rusty_pdf_out_len() -> usize {
    LAST_OUTPUT.with(|b| b.borrow().len())
}

/// Pointer to the most recent JSON stats/verification report UTF-8 bytes.
#[no_mangle]
pub extern "C" fn rusty_pdf_meta_ptr() -> *const u8 {
    LAST_META_JSON.with(|b| b.borrow().as_ptr())
}

/// Byte length of the most recent JSON stats/verification report.
#[no_mangle]
pub extern "C" fn rusty_pdf_meta_len() -> usize {
    LAST_META_JSON.with(|b| b.borrow().len())
}

/// Pointer to the most recent UTF-8 error message (empty on success).
#[no_mangle]
pub extern "C" fn rusty_pdf_err_ptr() -> *const u8 {
    LAST_ERROR.with(|b| b.borrow().as_ptr())
}

/// Byte length of the most recent UTF-8 error message.
#[no_mangle]
pub extern "C" fn rusty_pdf_err_len() -> usize {
    LAST_ERROR.with(|b| b.borrow().len())
}

/// Run verifiable structural redaction directly on PDF bytes inside linear memory.
/// Returns `0` on verified success, `1` if verification failed, or `-1` on parse/input error.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn rusty_pdf_redact_rect(
    ptr: *const u8,
    len: usize,
    page: usize,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    top_left_origin: u8,
) -> i32 {
    if ptr.is_null() {
        set_err("null input PDF pointer");
        return -1;
    }
    let pdf = std::slice::from_raw_parts(ptr, len);
    let opts = RedactOptions {
        top_left_origin: top_left_origin != 0,
        ..Default::default()
    };
    match redact_region_verified(pdf, page, RedactRect::new(x, y, w, h), &opts, &[]) {
        Ok(res) => {
            let passed = res.verification.as_ref().map(|v| v.passed).unwrap_or(false);
            let meta = res.to_json_without_bytes().to_json_string();
            LAST_OUTPUT.with(|b| *b.borrow_mut() = res.bytes);
            LAST_META_JSON.with(|b| *b.borrow_mut() = meta.into_bytes());
            LAST_ERROR.with(|b| b.borrow_mut().clear());
            if passed { 0 } else { 1 }
        }
        Err(e) => {
            set_err(&e.to_string());
            -1
        }
    }
}

/// Verify redaction of a target rectangle against an UTF-8 newline-delimited list of target strings.
/// Returns `0` on pass, `1` on leak detected, `-1` on error.
///
/// # Safety
/// `pdf_ptr`/`targets_ptr` must be valid for `pdf_len`/`targets_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn rusty_pdf_verify_redaction(
    pdf_ptr: *const u8,
    pdf_len: usize,
    page: usize,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    targets_ptr: *const u8,
    targets_len: usize,
) -> i32 {
    if pdf_ptr.is_null() {
        set_err("null input PDF pointer");
        return -1;
    }
    let pdf = std::slice::from_raw_parts(pdf_ptr, pdf_len);
    let targets: Vec<String> = if targets_ptr.is_null() || targets_len == 0 {
        Vec::new()
    } else {
        let raw = std::slice::from_raw_parts(targets_ptr, targets_len);
        String::from_utf8_lossy(raw)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect()
    };

    match verify_redaction(pdf, page, RedactRect::new(x, y, w, h), &targets) {
        Ok(report) => {
            let meta = json_obj! {
                "verification" => report.to_json(),
            }
            .to_json_string();
            LAST_META_JSON.with(|b| *b.borrow_mut() = meta.into_bytes());
            LAST_ERROR.with(|b| b.borrow_mut().clear());
            if report.passed { 0 } else { 1 }
        }
        Err(e) => {
            set_err(&e.to_string());
            -1
        }
    }
}

fn set_err(msg: &str) {
    LAST_ERROR.with(|b| *b.borrow_mut() = msg.as_bytes().to_vec());
}

/// Pure-Rust in-memory helper for tests and non-FFI callers.
pub fn redact_bytes_json(
    pdf: &[u8],
    page: usize,
    rect: RedactRect,
    opts: &RedactOptions,
    extra_targets: &[String],
) -> Result<(Vec<u8>, Json), String> {
    let res = redact_region_verified(pdf, page, rect, opts, extra_targets)
        .map_err(|e| e.to_string())?;
    let meta = res.to_json_without_bytes();
    Ok((res.bytes, meta))
}
