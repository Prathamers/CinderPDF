// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Open-core stub for Batch Macro Flow Pipelines (available in CinderPDF Pro).

use crate::util::{AppError, AppResult, Json};

pub fn run_pipeline(_pdf: &[u8], _file_name: &str, _steps: &[Json]) -> AppResult<(Vec<u8>, Json, String)> {
    Err(AppError::invalid("Batch Macro Flow Pipelines are available in CinderPDF Pro."))
}
