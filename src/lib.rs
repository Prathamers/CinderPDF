// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! codename:rusty pdf — zero-dependency pure-Rust PDF power studio.
//!
//! Modules:
//! - `util`: Error types, JSON AST/codec, SHA-256, escaping, temp workspace, byte/time helpers.
//! - `pdf`: Pure-Rust PDF parser, Flate/ASCII codecs, object AST, serializer, builder, content stream engine.
//! - `ops`: High-level PDF operations (pages, security/redaction, forensic audit, inspect, diff, overlays, pipelines).
//! - `history`: Content-addressed snapshot store for time-travel undo/redo and named checkpoints.
//! - `server`: Multi-threaded HTTP/1.1 studio server serving embedded minimalist UI and REST API.
//! - `cli`: Scriptable power-user CLI subcommands.

pub mod cli;
pub mod history;
pub mod ops;
pub mod pdf;
pub mod server;
pub mod util;
pub mod wasm;
