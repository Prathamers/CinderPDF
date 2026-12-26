// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Open-core stub for Semantic & Visual Diff Studio (available in CinderPDF Pro).

use crate::util::{AppError, AppResult, Json};

pub fn diff_pdfs(_left: &[u8], _left_name: &str, _right: &[u8], _right_name: &str) -> AppResult<Json> {
    Err(AppError::invalid("Semantic & Visual Diff Studio is available in CinderPDF Pro."))
}

pub fn render_visual_diff_png(_left: &[u8], _right: &[u8], _page: usize, _dpi: u32) -> AppResult<Vec<u8>> {
    Err(AppError::invalid("Visual Diff heatmap is available in CinderPDF Pro."))
}
