// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! PDF content-stream tokenizer, operator inspector, text replacer, recolorer, and invisible-text stripper.

use crate::pdf::types::{decode_pdf_text_bytes, escape_pdf_string, format_pdf_real};

/// Parsed PDF content-stream operator with operands and human-readable explanation.
#[derive(Debug, Clone, PartialEq)]
pub struct ContentOp {
    pub op: String,
    pub args: Vec<String>,
    pub desc: String,
}

#[derive(Debug, Clone)]
pub(crate) struct SpanTok {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) kind: TokKind,
}

#[derive(Debug, Clone)]
pub(crate) enum TokKind {
    LiteralStr(Vec<u8>),
    HexStr(Vec<u8>),
    Array(Vec<SpanTok>),
    Number(f64),
    Name(String),
    Dict,
    Word(String),
    InlineImage,
}

#[derive(Debug, Clone)]
pub(crate) struct Instr {
    pub(crate) op_start: usize,
    pub(crate) op_end: usize,
    pub(crate) op: String,
    pub(crate) args: Vec<SpanTok>,
}

/// Parse a decoded content stream into structured `ContentOp` entries for Developer X-Ray.
pub fn parse_content_ops(stream: &[u8]) -> Vec<ContentOp> {
    let instrs = tokenize_instructions(stream);
    let mut out = Vec::with_capacity(instrs.len());
    for ins in instrs {
        let args = ins
            .args
            .iter()
            .map(|t| format_tok(stream, t))
            .collect();
        let desc = op_description(&ins.op).to_string();
        out.push(ContentOp {
            op: ins.op,
            args,
            desc,
        });
    }
    out
}

/// Human-readable description for common PDF content-stream operators (50+ covered).
pub fn op_description(op: &str) -> &'static str {
    match op {
        "q" => "Save graphics state",
        "Q" => "Restore graphics state",
        "cm" => "Concatenate transform matrix",
        "w" => "Set line width",
        "J" => "Set line cap style",
        "j" => "Set line join style",
        "M" => "Set miter limit",
        "d" => "Set line dash pattern",
        "ri" => "Set color rendering intent",
        "i" => "Set flatness tolerance",
        "gs" => "Set graphics state dict (ExtGState)",
        "m" => "Begin new subpath (move to)",
        "l" => "Append straight line segment",
        "c" => "Append cubic Bezier curve",
        "v" => "Append cubic Bezier (initial point replicated)",
        "y" => "Append cubic Bezier (final point replicated)",
        "h" => "Close current subpath",
        "re" => "Append rectangle",
        "S" => "Stroke path",
        "s" => "Close and stroke path",
        "f" => "Fill path (nonzero winding)",
        "F" => "Fill path (legacy nonzero winding)",
        "f*" => "Fill path (even-odd rule)",
        "B" => "Fill and stroke path (nonzero)",
        "B*" => "Fill and stroke path (even-odd)",
        "b" => "Close, fill, and stroke (nonzero)",
        "b*" => "Close, fill, and stroke (even-odd)",
        "n" => "End path without filling or stroking",
        "W" => "Intersect clipping path (nonzero)",
        "W*" => "Intersect clipping path (even-odd)",
        "BT" => "Begin text object",
        "ET" => "End text object",
        "Tc" => "Set character spacing",
        "Tw" => "Set word spacing",
        "Tz" => "Set horizontal text scaling",
        "TL" => "Set text leading",
        "Tf" => "Set font and font size",
        "Tr" => "Set text rendering mode (3 = invisible)",
        "Ts" => "Set text rise",
        "Td" => "Move text position",
        "TD" => "Move text position and set leading",
        "Tm" => "Set text matrix",
        "T*" => "Move to start of next text line",
        "Tj" => "Show text string",
        "TJ" => "Show text with individual glyph positioning",
        "'" => "Next line and show text",
        "\"" => "Set spacing, next line, and show text",
        "CS" => "Set stroking color space",
        "cs" => "Set non-stroking (fill) color space",
        "SC" => "Set stroking color",
        "SCN" => "Set stroking color (pattern/ICCBased)",
        "sc" => "Set fill color",
        "scn" => "Set fill color (pattern/ICCBased)",
        "G" => "Set DeviceGray stroking color",
        "g" => "Set DeviceGray fill color",
        "RG" => "Set DeviceRGB stroking color",
        "rg" => "Set DeviceRGB fill color",
        "K" => "Set DeviceCMYK stroking color",
        "k" => "Set DeviceCMYK fill color",
        "sh" => "Paint shading pattern",
        "Do" => "Invoke named XObject (image/form)",
        "BI" => "Begin inline image",
        "ID" => "Begin inline image data",
        "EI" => "End inline image",
        "MP" => "Designate marked-content point",
        "DP" => "Designate marked-content point with properties",
        "BMC" => "Begin marked-content sequence",
        "BDC" => "Begin marked-content sequence with properties",
        "EMC" => "End marked-content sequence",
        "BX" => "Begin compatibility section",
        "EX" => "End compatibility section",
        "d0" => "Set Type3 glyph width",
        "d1" => "Set Type3 glyph width and bounding box",
        _ => "PDF operator",
    }
}

/// Safely replace literal text inside `Tj`, `TJ`, `'`, and `"` instructions,
/// preserving escapes, kerning, and all surrounding operators.
pub fn replace_text_in_stream(
    stream: &[u8],
    find: &str,
    replace: &str,
    case_sensitive: bool,
) -> (Vec<u8>, usize) {
    if find.is_empty() {
        return (stream.to_vec(), 0);
    }
    let instrs = tokenize_instructions(stream);
    let mut edits: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    let mut total_count = 0usize;

    for ins in &instrs {
        match ins.op.as_str() {
            "Tj" | "'" | "\"" => {
                if let Some(tok) = ins.args.last() {
                    if let TokKind::LiteralStr(raw_bytes) = &tok.kind {
                        let text = decode_pdf_text_bytes(raw_bytes);
                        let (updated, count) = replace_occurrences(&text, find, replace, case_sensitive);
                        if count > 0 {
                            total_count += count;
                            let escaped = format!("({})", escape_pdf_string(&updated));
                            edits.push((tok.start, tok.end, escaped.into_bytes()));
                        }
                    }
                }
            }
            "TJ" => {
                if let Some(arr_tok) = ins.args.last() {
                    if let TokKind::Array(items) = &arr_tok.kind {
                        // First try per-string replacement so kerning numbers stay intact.
                        let mut local_hits = 0usize;
                        for item in items {
                            if let TokKind::LiteralStr(raw_bytes) = &item.kind {
                                let text = decode_pdf_text_bytes(raw_bytes);
                                let (updated, count) =
                                    replace_occurrences(&text, find, replace, case_sensitive);
                                if count > 0 {
                                    local_hits += count;
                                    let escaped = format!("({})", escape_pdf_string(&updated));
                                    edits.push((item.start, item.end, escaped.into_bytes()));
                                }
                            }
                        }
                        // If not found within any single element, try matching across kerning splits.
                        if local_hits == 0 {
                            let str_items: Vec<&Vec<u8>> = items
                                .iter()
                                .filter_map(|it| match &it.kind {
                                    TokKind::LiteralStr(b) => Some(b),
                                    _ => None,
                                })
                                .collect();
                            if str_items.len() >= 2 {
                                let mut combined = String::new();
                                for b in &str_items {
                                    combined.push_str(&decode_pdf_text_bytes(b));
                                }
                                let (updated, count) =
                                    replace_occurrences(&combined, find, replace, case_sensitive);
                                if count > 0 {
                                    local_hits += count;
                                    let escaped = format!("[({})]", escape_pdf_string(&updated));
                                    edits.push((arr_tok.start, arr_tok.end, escaped.into_bytes()));
                                }
                            }
                        }
                        total_count += local_hits;
                    }
                }
            }
            _ => {}
        }
    }

    if edits.is_empty() {
        return (stream.to_vec(), 0);
    }
    (apply_edits(stream, edits), total_count)
}

/// Rewrite color operators (`rg`, `RG`, `g`, `G`, `k`, `K`) in a content stream
/// for `"ink-saver"`, `"grayscale"`, `"dark-invert"`, or `"sepia"`.
pub fn recolor_stream(stream: &[u8], mode: &str) -> (Vec<u8>, usize) {
    let mode_norm = mode.trim().to_ascii_lowercase();
    if !matches!(
        mode_norm.as_str(),
        "ink-saver" | "grayscale" | "dark-invert" | "sepia"
    ) {
        return (stream.to_vec(), 0);
    }

    let instrs = tokenize_instructions(stream);
    let mut edits: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    let mut count = 0usize;

    for ins in &instrs {
        let is_stroke = matches!(ins.op.as_str(), "RG" | "G" | "K");
        let parsed_rgb: Option<(f64, f64, f64)> = match ins.op.as_str() {
            "g" | "G" if ins.args.len() == 1 => {
                tok_num(&ins.args[0]).map(|v| {
                    let c = v.clamp(0.0, 1.0);
                    (c, c, c)
                })
            }
            "rg" | "RG" if ins.args.len() == 3 => {
                match (
                    tok_num(&ins.args[0]),
                    tok_num(&ins.args[1]),
                    tok_num(&ins.args[2]),
                ) {
                    (Some(r), Some(g), Some(b)) => {
                        Some((r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)))
                    }
                    _ => None,
                }
            }
            "k" | "K" if ins.args.len() == 4 => {
                match (
                    tok_num(&ins.args[0]),
                    tok_num(&ins.args[1]),
                    tok_num(&ins.args[2]),
                    tok_num(&ins.args[3]),
                ) {
                    (Some(c), Some(m), Some(y), Some(k)) => {
                        let c = c.clamp(0.0, 1.0);
                        let m = m.clamp(0.0, 1.0);
                        let y = y.clamp(0.0, 1.0);
                        let k = k.clamp(0.0, 1.0);
                        Some(((1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)))
                    }
                    _ => None,
                }
            }
            _ => None,
        };

        if let Some((r, g, b)) = parsed_rgb {
            let start = ins.args[0].start;
            let end = ins.op_end;
            let replacement = match mode_norm.as_str() {
                "grayscale" => {
                    let luma = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 1.0);
                    format!("{} {}", format_pdf_real(luma), if is_stroke { "G" } else { "g" })
                }
                "ink-saver" => {
                    let (nr, ng, nb) = if r > 0.94 && g > 0.94 && b > 0.94 {
                        (r, g, b)
                    } else {
                        (0.38 + 0.62 * r, 0.38 + 0.62 * g, 0.38 + 0.62 * b)
                    };
                    format!(
                        "{} {} {} {}",
                        format_pdf_real(nr.clamp(0.0, 1.0)),
                        format_pdf_real(ng.clamp(0.0, 1.0)),
                        format_pdf_real(nb.clamp(0.0, 1.0)),
                        if is_stroke { "RG" } else { "rg" }
                    )
                }
                "dark-invert" => {
                    let nr = (0.078 + (1.0 - r) * 0.84).clamp(0.0, 1.0);
                    let ng = (0.078 + (1.0 - g) * 0.824).clamp(0.0, 1.0);
                    let nb = (0.086 + (1.0 - b) * 0.789).clamp(0.0, 1.0);
                    format!(
                        "{} {} {} {}",
                        format_pdf_real(nr),
                        format_pdf_real(ng),
                        format_pdf_real(nb),
                        if is_stroke { "RG" } else { "rg" }
                    )
                }
                "sepia" => {
                    let sr = (0.393 * r + 0.769 * g + 0.189 * b).min(1.0) * 0.965;
                    let sg = (0.349 * r + 0.686 * g + 0.168 * b).min(1.0) * 0.945;
                    let sb = (0.272 * r + 0.534 * g + 0.131 * b).min(1.0) * 0.890;
                    format!(
                        "{} {} {} {}",
                        format_pdf_real(sr.clamp(0.0, 1.0)),
                        format_pdf_real(sg.clamp(0.0, 1.0)),
                        format_pdf_real(sb.clamp(0.0, 1.0)),
                        if is_stroke { "RG" } else { "rg" }
                    )
                }
                _ => continue,
            };
            edits.push((start, end, replacement.into_bytes()));
            count += 1;
        }
    }

    if edits.is_empty() {
        return (stream.to_vec(), 0);
    }
    (apply_edits(stream, edits), count)
}

/// Remove text-showing operators executed while text rendering mode is `3` (`3 Tr`, invisible text).
pub fn strip_invisible_text_in_stream(stream: &[u8]) -> (Vec<u8>, usize) {
    let instrs = tokenize_instructions(stream);
    let mut stack: Vec<i64> = Vec::new();
    let mut render_mode: i64 = 0;
    let mut edits: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    let mut removed = 0usize;

    for ins in &instrs {
        match ins.op.as_str() {
            "q" => stack.push(render_mode),
            "Q" => {
                if let Some(prev) = stack.pop() {
                    render_mode = prev;
                }
            }
            "Tr" => {
                if let Some(v) = ins.args.last().and_then(tok_num) {
                    render_mode = v as i64;
                }
            }
            "Tj" | "TJ" if render_mode == 3 => {
                let start = ins.args.first().map(|t| t.start).unwrap_or(ins.op_start);
                edits.push((start, ins.op_end, Vec::new()));
                removed += 1;
            }
            "'" | "\"" if render_mode == 3 => {
                let start = ins.args.first().map(|t| t.start).unwrap_or(ins.op_start);
                edits.push((start, ins.op_end, b"T*".to_vec()));
                removed += 1;
            }
            _ => {}
        }
    }

    if edits.is_empty() {
        return (stream.to_vec(), 0);
    }
    (apply_edits(stream, edits), removed)
}

pub(crate) fn tok_num(tok: &SpanTok) -> Option<f64> {
    match tok.kind {
        TokKind::Number(n) => Some(n),
        _ => None,
    }
}

pub(crate) fn apply_edits(src: &[u8], mut edits: Vec<(usize, usize, Vec<u8>)>) -> Vec<u8> {
    edits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut out = src.to_vec();
    let mut last_start = usize::MAX;
    for (start, end, repl) in edits {
        if end > out.len() || start > end || end > last_start {
            continue;
        }
        out.splice(start..end, repl);
        last_start = start;
    }
    out
}

fn replace_occurrences(
    text: &str,
    find: &str,
    replace: &str,
    case_sensitive: bool,
) -> (String, usize) {
    if case_sensitive {
        let count = text.matches(find).count();
        if count == 0 {
            return (text.to_string(), 0);
        }
        return (text.replace(find, replace), count);
    }
    // Case-insensitive search using ASCII-aware windowing fallback to Unicode lowercase char offsets.
    if find.is_ascii() && text.is_ascii() {
        let hay = text.as_bytes();
        let needle: Vec<u8> = find.bytes().map(|b| b.to_ascii_lowercase()).collect();
        let mut out = String::with_capacity(text.len());
        let mut i = 0usize;
        let mut count = 0usize;
        while i + needle.len() <= hay.len() {
            let mut matched = true;
            for j in 0..needle.len() {
                if hay[i + j].to_ascii_lowercase() != needle[j] {
                    matched = false;
                    break;
                }
            }
            if matched {
                out.push_str(replace);
                i += needle.len();
                count += 1;
            } else {
                out.push(hay[i] as char);
                i += 1;
            }
        }
        while i < hay.len() {
            out.push(hay[i] as char);
            i += 1;
        }
        return (out, count);
    }
    let find_low = find.to_lowercase();
    let find_chars: Vec<char> = find_low.chars().collect();
    let orig_chars: Vec<char> = text.chars().collect();
    let low_chars: Vec<char> = orig_chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    if find_chars.is_empty() || find_chars.len() > low_chars.len() {
        return (text.to_string(), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut count = 0usize;
    while i < orig_chars.len() {
        if i + find_chars.len() <= low_chars.len()
            && low_chars[i..i + find_chars.len()] == find_chars[..]
        {
            out.push_str(replace);
            i += find_chars.len();
            count += 1;
        } else {
            out.push(orig_chars[i]);
            i += 1;
        }
    }
    (out, count)
}

fn format_tok(stream: &[u8], tok: &SpanTok) -> String {
    match &tok.kind {
        TokKind::LiteralStr(bytes) => {
            let s = decode_pdf_text_bytes(bytes);
            if s.len() > 80 {
                format!("({}...)", &s[..80])
            } else {
                format!("({s})")
            }
        }
        TokKind::HexStr(bytes) => {
            let mut s = String::from("<");
            for &b in bytes.iter().take(16) {
                s.push_str(&format!("{b:02X}"));
            }
            if bytes.len() > 16 {
                s.push_str("...");
            }
            s.push('>');
            s
        }
        TokKind::Array(items) => {
            let parts: Vec<String> = items.iter().take(12).map(|t| format_tok(stream, t)).collect();
            if items.len() > 12 {
                format!("[{} ... ({})]", parts.join(" "), items.len())
            } else {
                format!("[{}]", parts.join(" "))
            }
        }
        TokKind::Number(n) => format_pdf_real(*n),
        TokKind::Name(n) => format!("/{n}"),
        TokKind::Dict => "<<...>>".to_string(),
        TokKind::Word(w) => w.clone(),
        TokKind::InlineImage => "<inline-image>".to_string(),
    }
}

// ---------------------------------------------------------------------------
// Content stream tokenizer
// ---------------------------------------------------------------------------

fn is_ws(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

pub(crate) fn tokenize_instructions(src: &[u8]) -> Vec<Instr> {
    let mut instrs = Vec::new();
    let mut operands: Vec<SpanTok> = Vec::new();
    let mut pos = 0usize;

    while pos < src.len() {
        skip_ws_comments(src, &mut pos);
        if pos >= src.len() {
            break;
        }
        let Some(tok) = next_tok(src, &mut pos, 0) else {
            break;
        };
        match &tok.kind {
            TokKind::Word(w) => {
                if w == "BI" {
                    // Skip inline image header + binary payload up to EI safely.
                    let bi_start = tok.start;
                    skip_inline_image(src, &mut pos);
                    instrs.push(Instr {
                        op_start: bi_start,
                        op_end: pos,
                        op: "BI".to_string(),
                        args: vec![SpanTok {
                            start: bi_start,
                            end: pos,
                            kind: TokKind::InlineImage,
                        }],
                    });
                    operands.clear();
                } else {
                    instrs.push(Instr {
                        op_start: tok.start,
                        op_end: tok.end,
                        op: w.clone(),
                        args: std::mem::take(&mut operands),
                    });
                }
            }
            _ => operands.push(tok),
        }
    }
    instrs
}

fn skip_ws_comments(src: &[u8], pos: &mut usize) {
    while *pos < src.len() {
        if is_ws(src[*pos]) {
            *pos += 1;
        } else if src[*pos] == b'%' {
            while *pos < src.len() && src[*pos] != b'\n' && src[*pos] != b'\r' {
                *pos += 1;
            }
        } else {
            break;
        }
    }
}

fn skip_inline_image(src: &[u8], pos: &mut usize) {
    // Advance until ID followed by single whitespace byte, then scan for whitespace + EI + ws/EOF.
    while *pos + 2 < src.len() {
        if src[*pos] == b'I'
            && src[*pos + 1] == b'D'
            && is_ws(src[*pos + 2])
            && (*pos == 0 || is_ws(src[*pos - 1]) || is_delim(src[*pos - 1]))
        {
            *pos += 3;
            while *pos + 2 <= src.len() {
                if src[*pos] == b'E'
                    && src[*pos + 1] == b'I'
                    && (*pos == 0 || is_ws(src[*pos - 1]))
                    && (*pos + 2 == src.len() || is_ws(src[*pos + 2]) || is_delim(src[*pos + 2]))
                {
                    *pos += 2;
                    return;
                }
                *pos += 1;
            }
            *pos = src.len();
            return;
        }
        *pos += 1;
    }
    *pos = src.len();
}

fn next_tok(src: &[u8], pos: &mut usize, depth: usize) -> Option<SpanTok> {
    if depth > 32 {
        return None;
    }
    skip_ws_comments(src, pos);
    if *pos >= src.len() {
        return None;
    }
    let start = *pos;
    match src[*pos] {
        b'(' => {
            let bytes = read_literal_str(src, pos);
            Some(SpanTok {
                start,
                end: *pos,
                kind: TokKind::LiteralStr(bytes),
            })
        }
        b'<' => {
            if src[*pos..].starts_with(b"<<") {
                *pos += 2;
                let mut nest = 1usize;
                while *pos < src.len() && nest > 0 {
                    if src[*pos] == b'(' {
                        let _ = read_literal_str(src, pos);
                    } else if src[*pos..].starts_with(b"<<") {
                        nest += 1;
                        *pos += 2;
                    } else if src[*pos..].starts_with(b">>") {
                        nest -= 1;
                        *pos += 2;
                    } else {
                        *pos += 1;
                    }
                }
                Some(SpanTok {
                    start,
                    end: *pos,
                    kind: TokKind::Dict,
                })
            } else {
                let bytes = read_hex_str(src, pos);
                Some(SpanTok {
                    start,
                    end: *pos,
                    kind: TokKind::HexStr(bytes),
                })
            }
        }
        b'[' => {
            *pos += 1;
            let mut items = Vec::new();
            loop {
                skip_ws_comments(src, pos);
                if *pos >= src.len() {
                    break;
                }
                if src[*pos] == b']' {
                    *pos += 1;
                    break;
                }
                if let Some(t) = next_tok(src, pos, depth + 1) {
                    items.push(t);
                } else {
                    break;
                }
            }
            Some(SpanTok {
                start,
                end: *pos,
                kind: TokKind::Array(items),
            })
        }
        b'/' => {
            *pos += 1;
            let mut name = String::new();
            while *pos < src.len() && !is_ws(src[*pos]) && !is_delim(src[*pos]) {
                if src[*pos] == b'#' && *pos + 2 < src.len() {
                    if let (Some(h), Some(l)) = (hex_v(src[*pos + 1]), hex_v(src[*pos + 2])) {
                        name.push(((h << 4) | l) as char);
                        *pos += 3;
                        continue;
                    }
                }
                name.push(src[*pos] as char);
                *pos += 1;
            }
            Some(SpanTok {
                start,
                end: *pos,
                kind: TokKind::Name(name),
            })
        }
        b']' | b'>' | b')' | b'{' | b'}' => {
            *pos += 1;
            Some(SpanTok {
                start,
                end: *pos,
                kind: TokKind::Word(String::from_utf8_lossy(&src[start..*pos]).into_owned()),
            })
        }
        _ => {
            while *pos < src.len() && !is_ws(src[*pos]) && !is_delim(src[*pos]) {
                *pos += 1;
            }
            let raw = std::str::from_utf8(&src[start..*pos]).unwrap_or("");
            if let Ok(n) = raw.parse::<f64>() {
                if n.is_finite() {
                    return Some(SpanTok {
                        start,
                        end: *pos,
                        kind: TokKind::Number(n),
                    });
                }
            }
            Some(SpanTok {
                start,
                end: *pos,
                kind: TokKind::Word(raw.to_string()),
            })
        }
    }
}

fn read_literal_str(src: &[u8], pos: &mut usize) -> Vec<u8> {
    let mut out = Vec::new();
    *pos += 1; // skip '('
    let mut depth = 1usize;
    while *pos < src.len() && depth > 0 {
        let b = src[*pos];
        *pos += 1;
        match b {
            b'(' => {
                depth += 1;
                out.push(b);
            }
            b')' => {
                depth -= 1;
                if depth > 0 {
                    out.push(b);
                }
            }
            b'\\' => {
                if *pos >= src.len() {
                    break;
                }
                let esc = src[*pos];
                *pos += 1;
                match esc {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0c),
                    b'(' | b')' | b'\\' => out.push(esc),
                    b'\r' => {
                        if *pos < src.len() && src[*pos] == b'\n' {
                            *pos += 1;
                        }
                    }
                    b'\n' => {}
                    b'0'..=b'7' => {
                        let mut val = (esc - b'0') as u32;
                        for _ in 0..2 {
                            if *pos < src.len() && (b'0'..=b'7').contains(&src[*pos]) {
                                val = val * 8 + (src[*pos] - b'0') as u32;
                                *pos += 1;
                            } else {
                                break;
                            }
                        }
                        out.push((val & 0xff) as u8);
                    }
                    other => out.push(other),
                }
            }
            b'\r' => {
                if *pos < src.len() && src[*pos] == b'\n' {
                    *pos += 1;
                }
                out.push(b'\n');
            }
            other => out.push(other),
        }
    }
    out
}

fn read_hex_str(src: &[u8], pos: &mut usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut hi: Option<u8> = None;
    *pos += 1; // skip '<'
    while *pos < src.len() {
        let b = src[*pos];
        *pos += 1;
        if b == b'>' {
            break;
        }
        if is_ws(b) {
            continue;
        }
        if let Some(v) = hex_v(b) {
            match hi {
                None => hi = Some(v),
                Some(h) => {
                    out.push((h << 4) | v);
                    hi = None;
                }
            }
        }
    }
    if let Some(h) = hi {
        out.push(h << 4);
    }
    out
}

fn hex_v(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_and_replace_text() {
        let stream = b"BT /F1 12 Tf 48 700 Td (Confidential Draft \\(v1\\)) Tj [(Hel) -20 (lo)] TJ ET";
        let ops = parse_content_ops(stream);
        assert!(ops.iter().any(|o| o.op == "BT"));
        assert!(ops.iter().any(|o| o.op == "Tj"));
        assert!(ops.iter().any(|o| o.op == "TJ"));

        let (out1, n1) = replace_text_in_stream(stream, "confidential", "Public", false);
        assert_eq!(n1, 1);
        assert!(String::from_utf8_lossy(&out1).contains("(Public Draft \\(v1\\))"));

        let (out2, n2) = replace_text_in_stream(stream, "Hello", "Rusty", true);
        assert_eq!(n2, 1);
        assert!(String::from_utf8_lossy(&out2).contains("[(Rusty)]"));
    }

    #[test]
    fn test_recolor_and_strip_invisible() {
        let s = b"0 0 0 rg 1 1 1 RG 0.5 g 0 0 0 1 k";
        let (gray, ng) = recolor_stream(s, "grayscale");
        assert_eq!(ng, 4);
        assert!(String::from_utf8_lossy(&gray).contains("0 g"));

        let (inv, ni) = recolor_stream(s, "dark-invert");
        assert_eq!(ni, 4);
        assert!(String::from_utf8_lossy(&inv).contains("0.918"));

        let (sep, ns) = recolor_stream(s, "sepia");
        assert_eq!(ns, 4);
        assert!(String::from_utf8_lossy(&sep).contains("rg"));

        let hidden = b"BT 3 Tr (SECRET OCR) Tj 0 Tr (Visible) Tj q 3 Tr (Also Hidden) ' Q (Still Visible) Tj ET";
        let (cleaned, cnt) = strip_invisible_text_in_stream(hidden);
        assert_eq!(cnt, 2);
        let text = String::from_utf8_lossy(&cleaned);
        assert!(!text.contains("SECRET OCR"));
        assert!(!text.contains("Also Hidden"));
        assert!(text.contains("Visible"));
        assert!(text.contains("Still Visible"));
        assert!(text.contains("T*"));
    }
}
