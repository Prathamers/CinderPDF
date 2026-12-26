// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! High-level PDF operations facade.

pub mod annotations;
pub mod backends;
pub mod compress;
pub mod diff;
pub mod inspect;
pub mod metadata;
pub mod ocr;
pub mod pages;
pub mod pipeline;
pub mod security;

/// Extracted word bounding box in top-left PDF points.
#[derive(Debug, Clone)]
pub struct WordBox {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Redaction rectangle in top-left PDF points (1-indexed page).
#[derive(Debug, Clone)]
pub struct RedactBox {
    pub page: usize,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub label: String,
}

/// Document outline / bookmark entry (1-indexed page and level).
#[derive(Debug, Clone)]
pub struct OutlineItem {
    pub id: String,
    pub title: String,
    pub page: usize,
    pub level: usize,
}
