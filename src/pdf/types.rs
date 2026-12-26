// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! PDF object AST, lossy/lossless accessors, escaping helpers, and serializer.

use std::collections::BTreeMap;

/// Representation of a PDF syntax object.
#[derive(Debug, Clone, PartialEq)]
pub enum PdfObj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Name(String),
    Str(Vec<u8>),
    Arr(Vec<PdfObj>),
    Dict(BTreeMap<String, PdfObj>),
    Stream {
        dict: BTreeMap<String, PdfObj>,
        data: Vec<u8>,
    },
    Ref(u32, u16),
}

impl PdfObj {
    pub fn as_dict(&self) -> Option<&BTreeMap<String, PdfObj>> {
        match self {
            PdfObj::Dict(d) | PdfObj::Stream { dict: d, .. } => Some(d),
            _ => None,
        }
    }

    pub fn as_dict_mut(&mut self) -> Option<&mut BTreeMap<String, PdfObj>> {
        match self {
            PdfObj::Dict(d) | PdfObj::Stream { dict: d, .. } => Some(d),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[PdfObj]> {
        match self {
            PdfObj::Arr(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    pub fn as_str_bytes(&self) -> Option<&[u8]> {
        match self {
            PdfObj::Str(b) => Some(b.as_slice()),
            _ => None,
        }
    }

    /// Convert a PDF string (UTF-16BE with BOM, UTF-8, or PDFDoc/Latin-1) into a Rust String.
    pub fn as_str_lossy(&self) -> Option<String> {
        match self {
            PdfObj::Str(bytes) => Some(decode_pdf_text_bytes(bytes)),
            PdfObj::Name(n) => Some(n.clone()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            PdfObj::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            PdfObj::Int(n) => Some(*n as f64),
            PdfObj::Real(r) => Some(*r),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            PdfObj::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_name(&self) -> Option<&str> {
        match self {
            PdfObj::Name(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_ref(&self) -> Option<(u32, u16)> {
        match self {
            PdfObj::Ref(id, gen) => Some((*id, *gen)),
            _ => None,
        }
    }

    pub fn dict_get(&self, key: &str) -> Option<&PdfObj> {
        self.as_dict()?.get(key)
    }

    pub fn type_label(&self) -> &'static str {
        match self {
            PdfObj::Null => "Null",
            PdfObj::Bool(_) => "Bool",
            PdfObj::Int(_) => "Int",
            PdfObj::Real(_) => "Real",
            PdfObj::Name(_) => "Name",
            PdfObj::Str(_) => "String",
            PdfObj::Arr(_) => "Array",
            PdfObj::Dict(_) => "Dict",
            PdfObj::Stream { .. } => "Stream",
            PdfObj::Ref(_, _) => "Ref",
        }
    }

    /// Recursively collect all indirect object reference IDs contained in this object.
    pub fn collect_refs(&self, out: &mut Vec<u32>) {
        match self {
            PdfObj::Ref(id, _) => out.push(*id),
            PdfObj::Arr(arr) => {
                for item in arr {
                    item.collect_refs(out);
                }
            }
            PdfObj::Dict(d) | PdfObj::Stream { dict: d, .. } => {
                for v in d.values() {
                    v.collect_refs(out);
                }
            }
            _ => {}
        }
    }

    /// Serialize this object into exact PDF syntax bytes.
    pub fn to_pdf_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_pdf(&mut out);
        out
    }

    fn write_pdf(&self, out: &mut Vec<u8>) {
        match self {
            PdfObj::Null => out.extend_from_slice(b"null"),
            PdfObj::Bool(true) => out.extend_from_slice(b"true"),
            PdfObj::Bool(false) => out.extend_from_slice(b"false"),
            PdfObj::Int(n) => out.extend_from_slice(n.to_string().as_bytes()),
            PdfObj::Real(r) => out.extend_from_slice(format_pdf_real(*r).as_bytes()),
            PdfObj::Name(name) => {
                out.push(b'/');
                out.extend_from_slice(escape_pdf_name(name).as_bytes());
            }
            PdfObj::Str(bytes) => {
                write_pdf_string_bytes(bytes, out);
            }
            PdfObj::Ref(id, gen) => {
                out.extend_from_slice(format!("{id} {gen} R").as_bytes());
            }
            PdfObj::Arr(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b' ');
                    }
                    item.write_pdf(out);
                }
                out.push(b']');
            }
            PdfObj::Dict(dict) => {
                write_pdf_dict(dict, None, out);
            }
            PdfObj::Stream { dict, data } => {
                write_pdf_dict(dict, Some(data.len()), out);
                out.extend_from_slice(b"\nstream\n");
                out.extend_from_slice(data);
                out.extend_from_slice(b"\nendstream");
            }
        }
    }

    /// Human-readable pretty-printed text for Developer X-Ray inspection.
    pub fn to_pretty_text(&self) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, 0);
        out
    }

    fn write_pretty(&self, out: &mut String, indent: usize) {
        match self {
            PdfObj::Null => out.push_str("null"),
            PdfObj::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            PdfObj::Int(n) => out.push_str(&n.to_string()),
            PdfObj::Real(r) => out.push_str(&format_pdf_real(*r)),
            PdfObj::Name(n) => {
                out.push('/');
                out.push_str(n);
            }
            PdfObj::Str(bytes) => {
                let s = decode_pdf_text_bytes(bytes);
                out.push('(');
                for ch in s.chars().take(256) {
                    match ch {
                        '\\' => out.push_str("\\\\"),
                        '(' => out.push_str("\\("),
                        ')' => out.push_str("\\)"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        c if c.is_control() => out.push('.'),
                        c => out.push(c),
                    }
                }
                if s.len() > 256 {
                    out.push_str("...");
                }
                out.push(')');
            }
            PdfObj::Ref(id, gen) => out.push_str(&format!("{id} {gen} R")),
            PdfObj::Arr(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                let compact = items.len() <= 8
                    && items.iter().all(|x| {
                        matches!(
                            x,
                            PdfObj::Null
                                | PdfObj::Bool(_)
                                | PdfObj::Int(_)
                                | PdfObj::Real(_)
                                | PdfObj::Name(_)
                                | PdfObj::Ref(_, _)
                        )
                    });
                if compact {
                    out.push('[');
                    for (i, item) in items.iter().enumerate() {
                        if i > 0 {
                            out.push(' ');
                        }
                        item.write_pretty(out, indent);
                    }
                    out.push(']');
                } else {
                    out.push_str("[\n");
                    for item in items.iter().take(200) {
                        for _ in 0..indent + 2 {
                            out.push(' ');
                        }
                        item.write_pretty(out, indent + 2);
                        out.push('\n');
                    }
                    if items.len() > 200 {
                        for _ in 0..indent + 2 {
                            out.push(' ');
                        }
                        out.push_str(&format!("... ({} more items)\n", items.len() - 200));
                    }
                    for _ in 0..indent {
                        out.push(' ');
                    }
                    out.push(']');
                }
            }
            PdfObj::Dict(dict) => write_pretty_dict(dict, out, indent),
            PdfObj::Stream { dict, data } => {
                write_pretty_dict(dict, out, indent);
                out.push_str(&format!("\nstream ({} raw bytes)", data.len()));
            }
        }
    }
}

fn write_pretty_dict(dict: &BTreeMap<String, PdfObj>, out: &mut String, indent: usize) {
    if dict.is_empty() {
        out.push_str("<< >>");
        return;
    }
    out.push_str("<<\n");
    for (k, v) in dict {
        for _ in 0..indent + 2 {
            out.push(' ');
        }
        out.push('/');
        out.push_str(k);
        out.push(' ');
        v.write_pretty(out, indent + 2);
        out.push('\n');
    }
    for _ in 0..indent {
        out.push(' ');
    }
    out.push_str(">>");
}

fn write_pdf_dict(dict: &BTreeMap<String, PdfObj>, override_len: Option<usize>, out: &mut Vec<u8>) {
    out.extend_from_slice(b"<<");
    for (k, v) in dict {
        if override_len.is_some() && k == "Length" {
            continue;
        }
        out.extend_from_slice(b" /");
        out.extend_from_slice(escape_pdf_name(k).as_bytes());
        out.push(b' ');
        v.write_pdf(out);
    }
    if let Some(len) = override_len {
        out.extend_from_slice(b" /Length ");
        out.extend_from_slice(len.to_string().as_bytes());
    }
    out.extend_from_slice(b" >>");
}

fn write_pdf_string_bytes(bytes: &[u8], out: &mut Vec<u8>) {
    // Emit hex string if it contains lots of non-printable bytes (e.g., IDs, UTF-16BE, binary hashes).
    let binary_cnt = bytes
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t'))
        .count();
    if bytes.starts_with(&[0xfe, 0xff]) || (binary_cnt > 0 && binary_cnt * 4 >= bytes.len().max(1)) {
        out.push(b'<');
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        for &b in bytes {
            out.push(HEX[(b >> 4) as usize]);
            out.push(HEX[(b & 0xf) as usize]);
        }
        out.push(b'>');
        return;
    }
    out.push(b'(');
    for &b in bytes {
        match b {
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'(' => out.extend_from_slice(b"\\("),
            b')' => out.extend_from_slice(b"\\)"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b if b < 0x20 || b == 0x7f => {
                out.extend_from_slice(format!("\\{b:03o}").as_bytes());
            }
            b => out.push(b),
        }
    }
    out.push(b')');
}

/// Escape a Rust UTF-8 string for placement inside a PDF literal string `(...)`.
/// Maps common typography characters to WinAnsi equivalents for Base-14 Type1 fonts.
pub fn escape_pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\u{00A0}' => out.push(' '),
            '\u{2013}' => out.push_str("\\226"), // en dash
            '\u{2014}' => out.push_str("\\227"), // em dash
            '\u{2018}' => out.push_str("\\221"), // left single quote
            '\u{2019}' => out.push_str("\\222"), // right single quote
            '\u{201C}' => out.push_str("\\223"), // left double quote
            '\u{201D}' => out.push_str("\\224"), // right double quote
            '\u{2022}' => out.push_str("\\225"), // bullet
            '\u{2026}' => out.push_str("\\205"), // ellipsis
            '\u{00B7}' => out.push_str("\\267"), // middle dot
            '\u{00D7}' => out.push_str("\\327"), // multiply sign
            '\u{2192}' => out.push_str("->"),
            '\u{2190}' => out.push_str("<-"),
            '\u{2265}' => out.push_str(">="),
            '\u{2264}' => out.push_str("<="),
            c if (c as u32) >= 0x20 && (c as u32) <= 0x7e => out.push(c),
            c if (c as u32) >= 0xA0 && (c as u32) <= 0xFF => {
                out.push_str(&format!("\\{:03o}", c as u32));
            }
            c if (c as u32) < 0x20 => out.push_str(&format!("\\{:03o}", c as u32)),
            _ => out.push('?'),
        }
    }
    out
}

/// Escape special bytes in a PDF Name (excluding the leading `/`).
pub fn escape_pdf_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for &b in name.as_bytes() {
        let needs_escape = b < 0x21
            || b > 0x7e
            || matches!(
                b,
                b'#' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
            );
        if needs_escape {
            out.push_str(&format!("#{b:02X}"));
        } else {
            out.push(b as char);
        }
    }
    out
}

/// Format a PDF real number without scientific notation (forbidden by PDF 1.7).
pub fn format_pdf_real(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    let rounded = (v * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 {
        return "0".to_string();
    }
    if rounded.fract() == 0.0 && rounded.abs() < 1e15 {
        return format!("{}", rounded as i64);
    }
    let s = format!("{rounded:.4}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Decode raw PDF string bytes (UTF-16BE BOM, UTF-8, or WinAnsi/Latin-1).
pub fn decode_pdf_text_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xfe, 0xff]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    // Fallback Latin-1 / WinAnsi printable mapping for common punctuation.
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            0x85 => out.push('\u{2026}'),
            0x91 => out.push('\u{2018}'),
            0x92 => out.push('\u{2019}'),
            0x93 => out.push('\u{201C}'),
            0x94 => out.push('\u{201D}'),
            0x95 => out.push('\u{2022}'),
            0x96 => out.push('\u{2013}'),
            0x97 => out.push('\u{2014}'),
            _ => out.push(b as char),
        }
    }
    out
}

/// Convenience helper for converting a `(name, obj)` list into a `BTreeMap`.
pub fn pdf_dict<const N: usize>(pairs: [(&str, PdfObj); N]) -> BTreeMap<String, PdfObj> {
    let mut m = BTreeMap::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    m
}
