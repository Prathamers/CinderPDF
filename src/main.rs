// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Binary entrypoint for `codename:rusty pdf`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match rusty_pdf::cli::dispatch(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            rusty_pdf::cli::print_error(&err);
            ExitCode::FAILURE
        }
    }
}
