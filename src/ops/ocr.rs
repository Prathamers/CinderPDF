// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Open-core stub for OCR Studio (available in CinderPDF Pro).

use crate::json_obj;
use crate::util::{AppError, AppResult, Json};

#[derive(Debug, Clone)]
pub struct OcrWord {
    pub page: usize,
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub confidence: f64,
}

#[derive(Debug, Clone)]
pub struct OcrOptions {
    pub page_spec: String,
    pub lang: String,
    pub dpi: u32,
    pub psm: u32,
    pub mode: String,
    pub engine: String,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self {
            page_spec: "all".to_string(),
            lang: "eng".to_string(),
            dpi: 200,
            psm: 3,
            mode: "searchable".to_string(),
            engine: "auto".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OcrResult {
    pub bytes: Option<Vec<u8>>,
    pub engine: String,
    pub pages_processed: usize,
    pub words_found: usize,
    pub avg_confidence: f64,
    pub elapsed_ms: f64,
    pub text_by_page: Vec<(usize, String)>,
    pub words: Vec<OcrWord>,
}

impl OcrResult {
    pub fn to_extra_fields(&self) -> Vec<(&'static str, Json)> {
        vec![
            ("engine", Json::s(self.engine.clone())),
            ("pagesProcessed", Json::usize(self.pages_processed)),
            ("wordsFound", Json::usize(self.words_found)),
            ("avgConfidence", Json::n(self.avg_confidence)),
            ("elapsedMs", Json::n(self.elapsed_ms)),
            ("textByPage", Json::arr(vec![])),
            ("words", Json::arr(vec![])),
        ]
    }
}

pub fn detect_ocr_status() -> Json {
    json_obj! {
        "activeEngine" => Json::s("CinderPDF Pro required"),
        "tesseractInstalled" => Json::b(false),
        "tesseractVersion" => Json::s(""),
        "ocrmypdfInstalled" => Json::b(false),
        "languages" => Json::arr(vec![Json::s("eng")]),
        "builtinReady" => Json::b(false),
        "installHint" => Json::s("OCR Studio is part of CinderPDF Pro (proprietary edition)."),
    }
}

pub fn ocr_pdf(_pdf: &[u8], _opts: &OcrOptions) -> AppResult<OcrResult> {
    Err(AppError::invalid(
        "OCR Studio is available in CinderPDF Pro. Basic editing, metadata cleanup, and single-file structural redaction + verification are free in Open Core.",
    ))
}
