// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Tolerant pure-Rust PDF parser, serializer, stream decoder, X-Ray inspector, and patcher.

use std::collections::{BTreeMap, BTreeSet};

use crate::json_obj;
use crate::pdf::content::{parse_content_ops, recolor_stream, replace_text_in_stream, strip_invisible_text_in_stream};
use crate::pdf::flate::{ascii85_decode, ascii_hex_decode, zlib_compress, zlib_decompress};
use crate::pdf::types::{escape_pdf_name, PdfObj};
use crate::util::{AppError, AppResult, Json};

const MAX_PARSE_DEPTH: usize = 64;

/// Parsed PDF document holding indirect objects, trailer dictionary, and xref metadata.
#[derive(Debug, Clone)]
pub struct PdfDocument {
    pub header: String,
    pub xref_kind: String,
    pub trailer: BTreeMap<String, PdfObj>,
    pub objects: BTreeMap<u32, (u16, PdfObj)>,
    pub incremental_revisions: usize,
}

impl PdfDocument {
    /// Parse a PDF from raw bytes using classic xref tables + tolerant full-file fallback
    /// (supporting PDF 1.5+ xref streams, object streams, and mildly damaged files).
    pub fn parse(bytes: &[u8]) -> AppResult<Self> {
        if bytes.is_empty() {
            return Err(AppError::parse("empty PDF input"));
        }
        let header = extract_header(bytes);
        let incremental_revisions = Self::count_incremental_revisions(bytes);
        let mut trailer = BTreeMap::new();
        let mut objects: BTreeMap<u32, (u16, PdfObj)> = BTreeMap::new();
        let mut xref_kind = "scanned".to_string();

        // 1. Attempt classic xref / xref-stream walk via startxref.
        if let Some(start_off) = find_last_startxref(bytes) {
            let mut visited = BTreeSet::new();
            let mut cur_off = Some(start_off);
            let mut first = true;
            while let Some(off) = cur_off {
                if !visited.insert(off) || off >= bytes.len() {
                    break;
                }
                let mut pos = off;
                skip_ws_comments(bytes, &mut pos);
                if bytes[pos..].starts_with(b"xref") {
                    if first {
                        xref_kind = "classic".to_string();
                    }
                    let (entries, tr) = parse_classic_xref(bytes, pos);
                    if let Some(tr_dict) = tr {
                        cur_off = tr_dict
                            .get("Prev")
                            .and_then(|v| v.as_i64())
                            .and_then(|n| if n >= 0 { Some(n as usize) } else { None });
                        if tr_dict.contains_key("XRefStm") && first {
                            xref_kind = "hybrid".to_string();
                        }
                        for (k, v) in tr_dict {
                            trailer.entry(k).or_insert(v);
                        }
                    } else {
                        cur_off = None;
                    }
                    for (id, (gen, obj_off)) in entries {
                        if objects.contains_key(&id) || obj_off >= bytes.len() {
                            continue;
                        }
                        if let Some((oid, ogen, obj)) = parse_indirect_obj_at(bytes, obj_off) {
                            if oid == id {
                                objects.insert(oid, (ogen.max(gen), obj));
                            }
                        }
                    }
                } else if let Some((_oid, _ogen, PdfObj::Stream { dict, .. })) =
                    parse_indirect_obj_at(bytes, pos)
                {
                    if dict.get("Type").and_then(|v| v.as_name()) == Some("XRef") {
                        if first {
                            xref_kind = "xref-stream".to_string();
                        }
                        cur_off = dict
                            .get("Prev")
                            .and_then(|v| v.as_i64())
                            .and_then(|n| if n >= 0 { Some(n as usize) } else { None });
                        for k in ["Root", "Info", "Encrypt", "ID", "Size"] {
                            if let Some(v) = dict.get(k) {
                                trailer.entry(k.to_string()).or_insert_with(|| v.clone());
                            }
                        }
                    } else {
                        cur_off = None;
                    }
                } else {
                    cur_off = None;
                }
                first = false;
            }
        }

        // 2. Tolerant full-file scan for xref-stream PDFs, missing/corrupt xref, or unindexed objs.
        if objects.is_empty() || xref_kind != "classic" || !trailer.contains_key("Root") {
            let scanned = scan_all_objects(bytes);
            if !scanned.is_empty() {
                if objects.is_empty() && xref_kind == "classic" {
                    xref_kind = "scanned".to_string();
                }
                for (id, val) in scanned {
                    objects.entry(id).or_insert(val);
                }
            }
        }

        // 3. Extract compressed objects inside PDF 1.5+ /ObjStm streams (if unencrypted).
        if !trailer.contains_key("Encrypt") {
            let objstm_ids: Vec<u32> = objects
                .iter()
                .filter_map(|(&id, (_, obj))| match obj {
                    PdfObj::Stream { dict, .. }
                        if dict.get("Type").and_then(|v| v.as_name()) == Some("ObjStm") =>
                    {
                        Some(id)
                    }
                    _ => None,
                })
                .collect();
            let temp_doc = PdfDocument {
                header: header.clone(),
                xref_kind: xref_kind.clone(),
                trailer: trailer.clone(),
                objects: objects.clone(),
                incremental_revisions,
            };
            for sid in objstm_ids {
                if let Some((_, obj)) = objects.get(&sid) {
                    if let Some(dict) = obj.as_dict() {
                        let n = dict.get("N").and_then(|v| v.as_i64()).unwrap_or(0);
                        let first = dict.get("First").and_then(|v| v.as_i64()).unwrap_or(0);
                        if n > 0 && n < 10_000 && first >= 0 {
                            if let Some(decoded) = temp_doc.decode_stream(obj) {
                                let extracted = extract_objstm(&decoded, n as usize, first as usize);
                                for (eid, eobj) in extracted {
                                    objects.entry(eid).or_insert((0, eobj));
                                }
                            }
                        }
                    }
                }
            }
        }

        // 4. Fallback trailer discovery if /Root is still absent.
        if !trailer.contains_key("Root") {
            if let Some((&cat_id, _)) = objects
                .iter()
                .find(|(_, (_, obj))| obj.dict_get("Type").and_then(|v| v.as_name()) == Some("Catalog"))
            {
                trailer.insert("Root".to_string(), PdfObj::Ref(cat_id, 0));
            }
        }
        if !trailer.contains_key("Info") && xref_kind == "scanned" {
            if let Some((&info_id, _)) = objects.iter().find(|(_, (_, obj))| {
                let Some(d) = obj.as_dict() else { return false };
                if d.contains_key("Type")
                    || d.contains_key("Parent")
                    || d.contains_key("Dest")
                    || d.contains_key("First")
                    || d.contains_key("Next")
                    || d.contains_key("A")
                {
                    return false;
                }
                d.contains_key("Producer") || d.contains_key("Creator") || d.contains_key("ModDate")
            }) {
                trailer.insert("Info".to_string(), PdfObj::Ref(info_id, 0));
            }
        }

        if objects.is_empty() {
            return Err(AppError::parse("no valid PDF objects found"));
        }

        Ok(Self {
            header,
            xref_kind,
            trailer,
            objects,
            incremental_revisions,
        })
    }

    /// Count incremental revisions by counting `%%EOF` markers cleanly.
    pub fn count_incremental_revisions(bytes: &[u8]) -> usize {
        let mut count = 0usize;
        let mut i = 0usize;
        while i + 5 <= bytes.len() {
            if &bytes[i..i + 5] == b"%%EOF" {
                let at_line_start = i == 0 || matches!(bytes[i - 1], b'\n' | b'\r' | b' ' | b'\t');
                let after = i + 5;
                let at_line_end =
                    after == bytes.len() || matches!(bytes[after], b'\n' | b'\r' | b' ' | b'\t');
                if at_line_start && at_line_end {
                    count += 1;
                    i = after;
                    continue;
                }
            }
            i += 1;
        }
        count
    }

    /// Serialize this document as a valid PDF 1.7 file with exact 10-digit byte offsets in `xref`.
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4096);
        out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");

        let max_id = self.objects.keys().copied().max().unwrap_or(0);
        let mut offsets: BTreeMap<u32, (u16, usize)> = BTreeMap::new();

        for (&id, (gen, obj)) in &self.objects {
            if id == 0 {
                continue;
            }
            let off = out.len();
            offsets.insert(id, (*gen, off));
            out.extend_from_slice(format!("{id} {gen} obj\n").as_bytes());
            out.extend_from_slice(&obj.to_pdf_bytes());
            out.extend_from_slice(b"\nendobj\n");
        }

        let xref_off = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", max_id + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for id in 1..=max_id {
            if let Some(&(gen, off)) = offsets.get(&id) {
                out.extend_from_slice(format!("{off:010} {gen:05} n \n").as_bytes());
            } else {
                out.extend_from_slice(b"0000000000 65535 f \n");
            }
        }

        let mut tr = BTreeMap::new();
        for (k, v) in &self.trailer {
            if matches!(
                k.as_str(),
                "Prev" | "XRefStm" | "W" | "Index" | "Filter" | "DecodeParms" | "Length" | "Type"
            ) {
                continue;
            }
            tr.insert(k.clone(), v.clone());
        }
        tr.insert("Size".to_string(), PdfObj::Int((max_id + 1) as i64));

        out.extend_from_slice(b"trailer\n");
        out.extend_from_slice(&PdfObj::Dict(tr).to_pdf_bytes());
        out.extend_from_slice(format!("\nstartxref\n{xref_off}\n%%EOF\n").as_bytes());
        out
    }

    /// Decode a PDF stream object through its `/Filter` pipeline (supports FlateDecode,
    /// ASCIIHexDecode, ASCII85Decode, filter arrays, and PNG Predictors 10..=15 / TIFF 2).
    pub fn decode_stream(&self, obj: &PdfObj) -> Option<Vec<u8>> {
        let (dict, raw) = match obj {
            PdfObj::Stream { dict, data } => (dict, data),
            _ => return None,
        };
        let Some(filter_obj) = dict.get("Filter") else {
            return Some(raw.clone());
        };
        let filters: Vec<String> = match filter_obj {
            PdfObj::Name(n) => vec![n.clone()],
            PdfObj::Arr(arr) => {
                let mut v = Vec::new();
                for item in arr {
                    v.push(item.as_name()?.to_string());
                }
                v
            }
            PdfObj::Null => return Some(raw.clone()),
            _ => return None,
        };
        let parms_list: Vec<Option<&BTreeMap<String, PdfObj>>> = match dict.get("DecodeParms") {
            Some(PdfObj::Dict(d)) => vec![Some(d)],
            Some(PdfObj::Arr(arr)) => arr
                .iter()
                .map(|p| match p {
                    PdfObj::Dict(d) => Some(d),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };

        let mut buf = raw.clone();
        for (i, f) in filters.iter().enumerate() {
            let parms = parms_list.get(i).copied().flatten();
            buf = match f.as_str() {
                "FlateDecode" | "Fl" => {
                    let dec = zlib_decompress(&buf).ok()?;
                    apply_predictor(dec, parms)?
                }
                "ASCIIHexDecode" | "AHx" => ascii_hex_decode(&buf).ok()?,
                "ASCII85Decode" | "A85" => ascii85_decode(&buf).ok()?,
                _ => return None,
            };
        }
        Some(buf)
    }

    /// Return a filtered JSON summary list of indirect objects for Developer X-Ray.
    pub fn objects_summary_json(&self, limit: usize, filter: &str) -> Json {
        let needle = filter.trim().to_ascii_lowercase();
        let cap = if limit == 0 { 250 } else { limit };
        let mut items = Vec::new();
        let mut matched_total = 0usize;

        for (&id, (gen, obj)) in &self.objects {
            let kind = obj.type_label();
            let obj_type = obj
                .dict_get("Type")
                .and_then(|v| v.as_name())
                .unwrap_or("");
            let subtype = obj
                .dict_get("Subtype")
                .and_then(|v| v.as_name())
                .unwrap_or("");
            let est_size = estimate_obj_size(obj);
            let (has_stream, raw_len) = match obj {
                PdfObj::Stream { data, .. } => (true, data.len()),
                _ => (false, 0),
            };
            let preview = short_preview(obj);

            if !needle.is_empty() {
                let hay = format!("{id} {kind} {obj_type} {subtype} {preview}").to_ascii_lowercase();
                if !hay.contains(&needle) {
                    continue;
                }
            }
            matched_total += 1;
            if items.len() < cap {
                let mut refs = Vec::new();
                obj.collect_refs(&mut refs);
                refs.sort_unstable();
                refs.dedup();
                let display_type = if obj_type.is_empty() { kind } else { obj_type };
                items.push(json_obj! {
                    "id" => Json::u(id as u64),
                    "gen" => Json::u(*gen as u64),
                    "kind" => Json::s(kind),
                    "type" => Json::s(obj_type),
                    "objType" => Json::s(display_type),
                    "subtype" => Json::s(subtype),
                    "size" => Json::usize(est_size),
                    "length" => Json::usize(raw_len),
                    "hasStream" => Json::b(has_stream),
                    "streamLen" => Json::usize(raw_len),
                    "preview" => Json::s(preview),
                    "refs" => Json::arr(refs.into_iter().map(|r| Json::u(r as u64)).collect()),
                });
            }
        }

        json_obj! {
            "header" => Json::s(self.header.clone()),
            "xrefKind" => Json::s(self.xref_kind.clone()),
            "revisions" => Json::usize(self.incremental_revisions),
            "total" => Json::usize(self.objects.len()),
            "totalObjects" => Json::usize(self.objects.len()),
            "matched" => Json::usize(matched_total),
            "shown" => Json::usize(items.len()),
            "objects" => Json::arr(items),
        }
    }

    /// Return detailed X-Ray JSON for a single indirect object, including decoded stream
    /// preview and parsed content-stream operator AST when applicable.
    pub fn object_detail_json(&self, id: u32) -> AppResult<Json> {
        let (gen, obj) = self
            .objects
            .get(&id)
            .ok_or_else(|| AppError::not_found(format!("object {id} not found")))?;

        let mut refs = Vec::new();
        obj.collect_refs(&mut refs);
        refs.sort_unstable();
        refs.dedup();

        let content_ids = self.content_stream_ids(None);
        let is_content_like = content_ids.contains(&id)
            || obj.dict_get("Subtype").and_then(|v| v.as_name()) == Some("Form");

        let (has_stream, stream_len, decoded_len, stream_preview, filter_name, content_ops) =
            match obj {
                PdfObj::Stream { dict, data } => {
                    let fname = dict
                        .get("Filter")
                        .map(|v| match v {
                            PdfObj::Name(n) => n.clone(),
                            PdfObj::Arr(arr) => arr
                                .iter()
                                .filter_map(|x| x.as_name())
                                .collect::<Vec<_>>()
                                .join(" -> "),
                            _ => String::new(),
                        })
                        .unwrap_or_default();
                    let decoded = self.decode_stream(obj);
                    let dlen = decoded.as_ref().map(|d| d.len()).unwrap_or(0);
                    let preview = match &decoded {
                        Some(d) => safe_text_preview(d, 16_384),
                        None => format!("[binary or unsupported filter stream: {} bytes]", data.len()),
                    };
                    let ops = match &decoded {
                        Some(d) if is_content_like || looks_like_content_stream(d) => {
                            parse_content_ops(d)
                                .into_iter()
                                .take(500)
                                .map(|op| {
                                    json_obj! {
                                        "op" => Json::s(op.op),
                                        "args" => Json::arr(op.args.into_iter().map(Json::s).collect()),
                                        "desc" => Json::s(op.desc),
                                    }
                                })
                                .collect()
                        }
                        _ => Vec::new(),
                    };
                    (true, data.len(), dlen, preview, fname, ops)
                }
                _ => (false, 0, 0, String::new(), String::new(), Vec::new()),
            };

        let mut dict_json = Json::obj();
        if let Some(d) = obj.as_dict() {
            for (k, v) in d {
                dict_json.insert(k.clone(), Json::s(v.to_pretty_text()));
            }
        }
        let raw_text = obj.to_pretty_text();
        let raw_dict = match obj {
            PdfObj::Stream { dict, .. } => PdfObj::Dict(dict.clone()).to_pretty_text(),
            _ => raw_text.clone(),
        };
        let hex_preview = match obj {
            PdfObj::Stream { data, .. } => {
                let decoded = self.decode_stream(obj);
                let src = decoded.as_deref().unwrap_or(data.as_slice());
                format_hex_dump(src, 512)
            }
            _ => format_hex_dump(raw_text.as_bytes(), 256),
        };

        Ok(json_obj! {
            "id" => Json::u(id as u64),
            "gen" => Json::u(*gen as u64),
            "kind" => Json::s(obj.type_label()),
            "type" => Json::s(obj.dict_get("Type").and_then(|v| v.as_name()).unwrap_or("")),
            "subtype" => Json::s(obj.dict_get("Subtype").and_then(|v| v.as_name()).unwrap_or("")),
            "raw" => Json::s(raw_text.clone()),
            "rawText" => Json::s(raw_text),
            "rawDict" => Json::s(raw_dict),
            "dict" => dict_json,
            "refs" => Json::arr(refs.into_iter().map(|r| Json::u(r as u64)).collect()),
            "hasStream" => Json::b(has_stream),
            "filter" => Json::s(filter_name),
            "streamLength" => Json::usize(stream_len),
            "decodedLength" => Json::usize(decoded_len),
            "streamPreview" => Json::s(stream_preview.clone()),
            "decompressedStream" => Json::s(stream_preview),
            "contentOps" => Json::arr(content_ops.clone()),
            "streamOps" => Json::arr(content_ops),
            "hexPreview" => Json::s(hex_preview),
        })
    }

    /// Patch (or delete if blank/`__DELETE__`) a single dictionary entry on an indirect object.
    pub fn patch_dict_key(&mut self, id: u32, key: &str, raw_value: &str) -> AppResult<()> {
        let clean_key = key.trim().trim_start_matches('/');
        if clean_key.is_empty() {
            return Err(AppError::invalid("dictionary key cannot be empty"));
        }
        let (_, obj) = self
            .objects
            .get_mut(&id)
            .ok_or_else(|| AppError::not_found(format!("object {id} not found")))?;
        let dict = obj
            .as_dict_mut()
            .ok_or_else(|| AppError::invalid(format!("object {id} is not a dictionary or stream")))?;
        let val_trimmed = raw_value.trim();
        if val_trimmed.is_empty() || val_trimmed == "__DELETE__" {
            dict.remove(clean_key);
            return Ok(());
        }
        let mut pos = 0usize;
        let val_bytes = val_trimmed.as_bytes();
        let parsed = parse_pdf_obj(val_bytes, &mut pos, 0)
            .ok_or_else(|| AppError::parse(format!("invalid PDF value syntax: {val_trimmed}")))?;
        dict.insert(clean_key.to_string(), parsed);
        Ok(())
    }

    /// Estimate byte distribution across Images, Fonts, Content, Metadata, Embedded, and Other.
    pub fn byte_breakdown(&self, total_bytes: usize) -> Json {
        let content_ids = self.content_stream_ids(None);
        let info_id = self.trailer.get("Info").and_then(|v| v.as_ref()).map(|(id, _)| id);
        let embedded_ids = self.embedded_file_ids();

        let mut images = 0usize;
        let mut fonts = 0usize;
        let mut content = 0usize;
        let mut metadata = 0usize;
        let mut embedded = 0usize;
        let mut other = 0usize;
        let (mut img_c, mut font_c, mut content_c, mut meta_c, mut emb_c, mut other_c) =
            (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);

        for (&id, (_, obj)) in &self.objects {
            let sz = estimate_obj_size(obj);
            let otype = obj.dict_get("Type").and_then(|v| v.as_name()).unwrap_or("");
            let sub = obj.dict_get("Subtype").and_then(|v| v.as_name()).unwrap_or("");
            let has_font_file = obj.dict_get("FontFile").is_some()
                || obj.dict_get("FontFile2").is_some()
                || obj.dict_get("FontFile3").is_some();

            if sub == "Image" {
                images += sz;
                img_c += 1;
            } else if otype == "Font"
                || otype == "FontDescriptor"
                || has_font_file
                || matches!(
                    sub,
                    "Type0" | "Type1" | "TrueType" | "CIDFontType0" | "CIDFontType2"
                )
            {
                fonts += sz;
                font_c += 1;
            } else if otype == "Metadata" || info_id == Some(id) {
                metadata += sz;
                meta_c += 1;
            } else if otype == "Filespec" || otype == "EmbeddedFile" || embedded_ids.contains(&id) {
                embedded += sz;
                emb_c += 1;
            } else if content_ids.contains(&id) || sub == "Form" {
                content += sz;
                content_c += 1;
            } else {
                other += sz;
                other_c += 1;
            }
        }

        let accounted = images + fonts + content + metadata + embedded + other;
        let overhead = total_bytes.saturating_sub(accounted);
        let denom = total_bytes.max(accounted).max(1) as f64;
        let other_total = other + overhead;

        let bucket = |label: &str, bytes: usize, count: usize| {
            json_obj! {
                "label" => Json::s(label),
                "bytes" => Json::usize(bytes),
                "count" => Json::usize(count),
                "pct" => Json::n((bytes as f64 * 1000.0 / denom).round() / 10.0),
            }
        };

        let seg = |key: &str, label: &str, bytes: usize, count: usize, color: &str| {
            json_obj! {
                "key" => Json::s(key),
                "label" => Json::s(label),
                "bytes" => Json::usize(bytes),
                "count" => Json::usize(count),
                "pct" => Json::n((bytes as f64 * 1000.0 / denom).round() / 10.0),
                "color" => Json::s(color),
            }
        };

        json_obj! {
            "totalBytes" => Json::usize(total_bytes),
            "accountedBytes" => Json::usize(accounted),
            "overheadBytes" => Json::usize(overhead),
            "images" => Json::usize(images),
            "fonts" => Json::usize(fonts),
            "content" => Json::usize(content),
            "metadata" => Json::usize(metadata),
            "embedded" => Json::usize(embedded),
            "other" => Json::usize(other_total),
            "categories" => Json::arr(vec![
                bucket("Images", images, img_c),
                bucket("Fonts", fonts, font_c),
                bucket("Content", content, content_c),
                bucket("Metadata", metadata, meta_c),
                bucket("Embedded", embedded, emb_c),
                bucket("Other", other_total, other_c),
            ]),
            "segments" => Json::arr(vec![
                seg("images", "Images", images, img_c, "#D94E28"),
                seg("fonts", "Fonts", fonts, font_c, "#2E2E2B"),
                seg("content", "Content", content, content_c, "#62605A"),
                seg("metadata", "Metadata", metadata, meta_c, "#C98A2E"),
                seg("embedded", "Embedded", embedded, emb_c, "#4C7C99"),
                seg("other", "Other", other_total, other_c, "#A9A69C"),
            ]),
        }
    }

    /// Check whether the document contains a structural risk flag name/key (e.g., `"JS"`,
    /// `"OpenAction"`, `"Launch"`, `"AA"`, `"URI"`, `"EmbeddedFile"`, `"XFA"`, `"Encrypt"`).
    pub fn has_risk_flag(&self, needle: &str) -> bool {
        let target = needle.trim().trim_start_matches('/').to_ascii_lowercase();
        if target.is_empty() {
            return false;
        }
        for (k, v) in &self.trailer {
            if k.to_ascii_lowercase() == target || obj_has_flag(v, &target) {
                return true;
            }
        }
        for (_, obj) in self.objects.values() {
            if obj_has_flag(obj, &target) {
                return true;
            }
        }
        false
    }

    /// Replace literal text across content streams (optionally limited to 1-indexed pages).
    /// Returns total replacements made.
    pub fn replace_literal_text(
        &mut self,
        find: &str,
        replace: &str,
        case_sensitive: bool,
        target_pages: Option<&[usize]>,
    ) -> usize {
        if find.is_empty() {
            return 0;
        }
        let mut ids = self.content_stream_ids(target_pages);
        if target_pages.is_none() {
            for (&id, (_, obj)) in &self.objects {
                if obj.dict_get("Subtype").and_then(|v| v.as_name()) == Some("Form") {
                    ids.insert(id);
                }
            }
        }
        let mut total = 0usize;
        for id in ids {
            let decoded = match self.objects.get(&id).and_then(|(_, o)| self.decode_stream(o)) {
                Some(d) => d,
                None => continue,
            };
            let (updated, cnt) = replace_text_in_stream(&decoded, find, replace, case_sensitive);
            if cnt > 0 {
                if let Some((_, PdfObj::Stream { dict, data })) = self.objects.get_mut(&id) {
                    let comp = zlib_compress(&updated);
                    dict.insert("Filter".to_string(), PdfObj::Name("FlateDecode".to_string()));
                    dict.remove("DecodeParms");
                    dict.insert("Length".to_string(), PdfObj::Int(comp.len() as i64));
                    *data = comp;
                    total += cnt;
                }
            }
        }
        total
    }

    /// Recolor page content streams and Form XObjects for `"ink-saver"`, `"grayscale"`,
    /// `"dark-invert"`, or `"sepia"`. Returns number of rewritten color operators.
    pub fn apply_stream_color_mode(&mut self, mode: &str) -> usize {
        let mut ids = self.content_stream_ids(None);
        for (&id, (_, obj)) in &self.objects {
            if obj.dict_get("Subtype").and_then(|v| v.as_name()) == Some("Form") {
                ids.insert(id);
            }
        }
        let mut total = 0usize;
        for id in ids {
            let decoded = match self.objects.get(&id).and_then(|(_, o)| self.decode_stream(o)) {
                Some(d) => d,
                None => continue,
            };
            let (updated, cnt) = recolor_stream(&decoded, mode);
            if cnt > 0 {
                if let Some((_, PdfObj::Stream { dict, data })) = self.objects.get_mut(&id) {
                    let comp = zlib_compress(&updated);
                    dict.insert("Filter".to_string(), PdfObj::Name("FlateDecode".to_string()));
                    dict.remove("DecodeParms");
                    dict.insert("Length".to_string(), PdfObj::Int(comp.len() as i64));
                    *data = comp;
                    total += cnt;
                }
            }
        }
        total
    }

    /// Remove invisible text (`3 Tr`) operators from page content streams and Form XObjects.
    pub fn strip_invisible_text(&mut self) -> usize {
        let mut ids = self.content_stream_ids(None);
        for (&id, (_, obj)) in &self.objects {
            if obj.dict_get("Subtype").and_then(|v| v.as_name()) == Some("Form") {
                ids.insert(id);
            }
        }
        let mut total = 0usize;
        for id in ids {
            let decoded = match self.objects.get(&id).and_then(|(_, o)| self.decode_stream(o)) {
                Some(d) => d,
                None => continue,
            };
            let (updated, cnt) = strip_invisible_text_in_stream(&decoded);
            if cnt > 0 {
                if let Some((_, PdfObj::Stream { dict, data })) = self.objects.get_mut(&id) {
                    let comp = zlib_compress(&updated);
                    dict.insert("Filter".to_string(), PdfObj::Name("FlateDecode".to_string()));
                    dict.remove("DecodeParms");
                    dict.insert("Length".to_string(), PdfObj::Int(comp.len() as i64));
                    *data = comp;
                    total += cnt;
                }
            }
        }
        total
    }

    /// Ordered list of indirect object IDs for `/Type /Page` nodes via the catalog `/Pages` tree.
    pub fn ordered_page_ids(&self) -> Vec<u32> {
        let mut out = Vec::new();
        let mut visited = BTreeSet::new();
        if let Some((root_id, _)) = self.trailer.get("Root").and_then(|v| v.as_ref()) {
            if let Some((_, cat)) = self.objects.get(&root_id) {
                if let Some((pages_id, _)) = cat.dict_get("Pages").and_then(|v| v.as_ref()) {
                    self.collect_pages(pages_id, &mut visited, &mut out);
                }
            }
        }
        if out.is_empty() {
            for (&id, (_, obj)) in &self.objects {
                if obj.dict_get("Type").and_then(|v| v.as_name()) == Some("Page") {
                    out.push(id);
                }
            }
        }
        out
    }

    fn collect_pages(&self, node_id: u32, visited: &mut BTreeSet<u32>, out: &mut Vec<u32>) {
        if !visited.insert(node_id) {
            return;
        }
        let Some((_, node)) = self.objects.get(&node_id) else {
            return;
        };
        match node.dict_get("Type").and_then(|v| v.as_name()) {
            Some("Page") => out.push(node_id),
            Some("Pages") => {
                if let Some(kids) = node.dict_get("Kids").and_then(|v| v.as_arr()) {
                    for kid in kids {
                        if let Some((kid_id, _)) = kid.as_ref() {
                            self.collect_pages(kid_id, visited, out);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn content_stream_ids(&self, target_pages: Option<&[usize]>) -> BTreeSet<u32> {
        let mut ids = BTreeSet::new();
        let pages = self.ordered_page_ids();
        for (idx, page_id) in pages.into_iter().enumerate() {
            let pnum = idx + 1;
            if let Some(filter) = target_pages {
                if !filter.contains(&pnum) {
                    continue;
                }
            }
            let Some((_, page)) = self.objects.get(&page_id) else {
                continue;
            };
            match page.dict_get("Contents") {
                Some(PdfObj::Ref(cid, _)) => {
                    ids.insert(*cid);
                }
                Some(PdfObj::Arr(arr)) => {
                    for item in arr {
                        if let Some((cid, _)) = item.as_ref() {
                            ids.insert(cid);
                        }
                    }
                }
                _ => {}
            }
        }
        ids
    }

    fn embedded_file_ids(&self) -> BTreeSet<u32> {
        let mut ids = BTreeSet::new();
        for (&id, (_, obj)) in &self.objects {
            if let Some(ef) = obj.dict_get("EF").and_then(|v| v.as_dict()) {
                for v in ef.values() {
                    if let Some((fid, _)) = v.as_ref() {
                        ids.insert(fid);
                    }
                }
            }
            if obj.dict_get("Type").and_then(|v| v.as_name()) == Some("EmbeddedFile") {
                ids.insert(id);
            }
        }
        ids
    }
}

fn obj_has_flag(obj: &PdfObj, target: &str) -> bool {
    match obj {
        PdfObj::Name(n) => n.to_ascii_lowercase() == target,
        PdfObj::Arr(arr) => arr.iter().any(|x| obj_has_flag(x, target)),
        PdfObj::Dict(d) | PdfObj::Stream { dict: d, .. } => d
            .iter()
            .any(|(k, v)| k.to_ascii_lowercase() == target || obj_has_flag(v, target)),
        _ => false,
    }
}

fn estimate_obj_size(obj: &PdfObj) -> usize {
    match obj {
        PdfObj::Stream { dict, data } => dict.len() * 20 + data.len() + 32,
        PdfObj::Dict(d) => d.len() * 24 + 16,
        PdfObj::Arr(a) => a.len() * 12 + 8,
        PdfObj::Str(b) => b.len() + 4,
        _ => 16,
    }
}

fn short_preview(obj: &PdfObj) -> String {
    match obj {
        PdfObj::Stream { dict, data } => {
            let filter = dict
                .get("Filter")
                .and_then(|v| v.as_name())
                .unwrap_or("raw");
            format!("stream({} B, {})", data.len(), filter)
        }
        PdfObj::Dict(d) => {
            let keys: Vec<String> = d.keys().take(5).map(|k| format!("/{k}")).collect();
            let suffix = if d.len() > 5 { " ..." } else { "" };
            format!("<< {}{} >>", keys.join(" "), suffix)
        }
        PdfObj::Arr(a) => format!("[{} items]", a.len()),
        _ => {
            let s = obj.to_pretty_text();
            if s.len() > 90 {
                format!("{}...", &s[..90])
            } else {
                s
            }
        }
    }
}

fn format_hex_dump(bytes: &[u8], max_len: usize) -> String {
    let slice = &bytes[..bytes.len().min(max_len)];
    let mut out = String::new();
    for (row, chunk) in slice.chunks(16).enumerate() {
        out.push_str(&format!("{:04x}  ", row * 16));
        for i in 0..16 {
            if i < chunk.len() {
                out.push_str(&format!("{:02x} ", chunk[i]));
            } else {
                out.push_str("   ");
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        for &b in chunk {
            let ch = if (0x20..=0x7E).contains(&b) { b as char } else { '.' };
            out.push(ch);
        }
        out.push_str("|\n");
    }
    if bytes.len() > max_len {
        out.push_str(&format!("... ({} more bytes)\n", bytes.len() - max_len));
    }
    out
}

fn safe_text_preview(bytes: &[u8], max_len: usize) -> String {
    let slice = &bytes[..bytes.len().min(max_len)];
    let mut out = String::with_capacity(slice.len());
    let lossy = String::from_utf8_lossy(slice);
    for ch in lossy.chars() {
        if ch == '\n' || ch == '\r' || ch == '\t' || !ch.is_control() {
            out.push(ch);
        } else {
            out.push('.');
        }
    }
    if bytes.len() > max_len {
        out.push_str(&format!("\n... [truncated, {} total bytes]", bytes.len()));
    }
    out
}

fn looks_like_content_stream(bytes: &[u8]) -> bool {
    let s = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let has_text = s.contains("BT") && s.contains("ET");
    let has_ops = s.contains(" Tf") || s.contains(" Tj") || s.contains(" re") || s.contains(" cm");
    has_text || has_ops
}

// ---------------------------------------------------------------------------
// PNG / TIFF predictor unfiltering
// ---------------------------------------------------------------------------

fn apply_predictor(data: Vec<u8>, parms: Option<&BTreeMap<String, PdfObj>>) -> Option<Vec<u8>> {
    let Some(p) = parms else {
        return Some(data);
    };
    let predictor = p.get("Predictor").and_then(|v| v.as_i64()).unwrap_or(1);
    if predictor <= 1 {
        return Some(data);
    }
    let cols = p.get("Columns").and_then(|v| v.as_i64()).unwrap_or(1).max(1) as usize;
    let colors = p.get("Colors").and_then(|v| v.as_i64()).unwrap_or(1).max(1) as usize;
    let bpc = p
        .get("BitsPerComponent")
        .and_then(|v| v.as_i64())
        .unwrap_or(8)
        .max(1) as usize;

    let bits_per_pixel = colors.checked_mul(bpc)?;
    let bpp = ((bits_per_pixel + 7) / 8).max(1);
    let row_bytes = (cols.checked_mul(bits_per_pixel)? + 7) / 8;

    if predictor == 2 {
        // TIFF Predictor 2 (horizontal differencing, 8-bit typical).
        if row_bytes == 0 {
            return Some(data);
        }
        let mut out = data;
        for row in out.chunks_mut(row_bytes) {
            for i in bpp..row.len() {
                row[i] = row[i].wrapping_add(row[i - bpp]);
            }
        }
        return Some(out);
    }

    if (10..=15).contains(&predictor) {
        let stride = row_bytes + 1;
        if stride <= 1 {
            return Some(data);
        }
        let rows = (data.len() + stride - 1) / stride;
        let mut out = Vec::with_capacity(rows * row_bytes);
        let mut prev_row = vec![0u8; row_bytes];
        let mut cur_row = vec![0u8; row_bytes];

        for r in 0..rows {
            let start = r * stride;
            if start >= data.len() {
                break;
            }
            let filter_byte = data[start];
            let avail = (data.len() - start - 1).min(row_bytes);
            if avail == 0 {
                break;
            }
            for i in 0..avail {
                let raw = data[start + 1 + i];
                let left = if i >= bpp { cur_row[i - bpp] } else { 0 };
                let up = prev_row[i];
                let up_left = if i >= bpp { prev_row[i - bpp] } else { 0 };
                cur_row[i] = match filter_byte {
                    0 => raw,
                    1 => raw.wrapping_add(left),
                    2 => raw.wrapping_add(up),
                    3 => raw.wrapping_add(((left as u16 + up as u16) / 2) as u8),
                    4 => raw.wrapping_add(paeth(left, up, up_left)),
                    _ => raw,
                };
            }
            out.extend_from_slice(&cur_row[..avail]);
            prev_row[..avail].copy_from_slice(&cur_row[..avail]);
            if avail < row_bytes {
                break;
            }
        }
        return Some(out);
    }

    Some(data)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let a = a as i32;
    let b = b as i32;
    let c = c as i32;
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

// ---------------------------------------------------------------------------
// Low-level PDF lexer & object parser
// ---------------------------------------------------------------------------

fn extract_header(bytes: &[u8]) -> String {
    let head = &bytes[..bytes.len().min(1024)];
    if let Some(pos) = find_subslice(head, b"%PDF-") {
        let mut end = pos + 5;
        while end < head.len() && !matches!(head[end], b'\r' | b'\n' | b' ' | b'\t') {
            end += 1;
        }
        return String::from_utf8_lossy(&head[pos..end]).into_owned();
    }
    "%PDF-1.7".to_string()
}

fn find_last_startxref(bytes: &[u8]) -> Option<usize> {
    let search_from = bytes.len().saturating_sub(8192);
    let tail = &bytes[search_from..];
    let mut best: Option<usize> = None;
    let mut i = 0usize;
    while let Some(rel) = find_subslice(&tail[i..], b"startxref") {
        best = Some(search_from + i + rel);
        i += rel + 9;
    }
    let pos = best?;
    let mut p = pos + 9;
    skip_ws_comments(bytes, &mut p);
    let num = read_uint(bytes, &mut p)?;
    Some(num as usize)
}

fn parse_classic_xref(
    bytes: &[u8],
    start: usize,
) -> (Vec<(u32, (u16, usize))>, Option<BTreeMap<String, PdfObj>>) {
    let mut pos = start + 4; // skip "xref"
    let mut entries = Vec::new();
    let mut trailer = None;

    loop {
        skip_ws_comments(bytes, &mut pos);
        if pos >= bytes.len() {
            break;
        }
        if bytes[pos..].starts_with(b"trailer") {
            pos += 7;
            skip_ws_comments(bytes, &mut pos);
            if let Some(PdfObj::Dict(d)) = parse_pdf_obj(bytes, &mut pos, 0) {
                trailer = Some(d);
            }
            break;
        }
        let Some(first_id) = read_uint(bytes, &mut pos) else {
            break;
        };
        skip_ws_comments(bytes, &mut pos);
        let Some(count) = read_uint(bytes, &mut pos) else {
            break;
        };
        if count > 1_000_000 {
            break;
        }
        for i in 0..count {
            skip_ws_comments(bytes, &mut pos);
            let Some(off) = read_uint(bytes, &mut pos) else {
                break;
            };
            skip_ws_comments(bytes, &mut pos);
            let Some(gen) = read_uint(bytes, &mut pos) else {
                break;
            };
            skip_ws_comments(bytes, &mut pos);
            if pos >= bytes.len() {
                break;
            }
            let flag = bytes[pos];
            pos += 1;
            if flag == b'n' && first_id + i > 0 {
                entries.push(((first_id + i) as u32, (gen as u16, off as usize)));
            }
        }
    }

    (entries, trailer)
}

fn scan_all_objects(bytes: &[u8]) -> BTreeMap<u32, (u16, PdfObj)> {
    let mut map = BTreeMap::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        // Match `<digits> <digits> obj` at a token boundary.
        let at_boundary = pos == 0 || is_ws(bytes[pos - 1]) || is_delim(bytes[pos - 1]);
        if at_boundary && bytes[pos].is_ascii_digit() {
            let mut p = pos;
            if let Some((id, gen, obj)) = parse_indirect_obj_at(bytes, p) {
                map.insert(id, (gen, obj));
                // Advance cleanly past `obj` + body to avoid re-scanning stream contents.
                if let Some(after) = skip_past_obj_end(bytes, p) {
                    p = after;
                    pos = p;
                    continue;
                }
            }
        }
        pos += 1;
    }
    map
}

fn skip_past_obj_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start;
    skip_ws_comments(bytes, &mut pos);
    let _id = read_uint(bytes, &mut pos)?;
    skip_ws_comments(bytes, &mut pos);
    let _gen = read_uint(bytes, &mut pos)?;
    skip_ws_comments(bytes, &mut pos);
    if !bytes[pos..].starts_with(b"obj") {
        return None;
    }
    pos += 3;
    let obj = parse_pdf_obj(bytes, &mut pos, 0)?;
    skip_ws_comments(bytes, &mut pos);
    if matches!(obj, PdfObj::Stream { .. }) {
        // `parse_pdf_obj` stops right after `endstream` if it parsed a stream.
    }
    if bytes[pos..].starts_with(b"endobj") {
        pos += 6;
    }
    Some(pos.max(start + 1))
}

fn parse_indirect_obj_at(bytes: &[u8], start: usize) -> Option<(u32, u16, PdfObj)> {
    let mut pos = start;
    skip_ws_comments(bytes, &mut pos);
    let id = read_uint(bytes, &mut pos)?;
    skip_ws_comments(bytes, &mut pos);
    let gen = read_uint(bytes, &mut pos)?;
    skip_ws_comments(bytes, &mut pos);
    if !bytes[pos..].starts_with(b"obj") {
        return None;
    }
    let after_kw = pos + 3;
    if after_kw < bytes.len() && !is_ws(bytes[after_kw]) && !is_delim(bytes[after_kw]) {
        return None;
    }
    pos = after_kw;
    let obj = parse_pdf_obj(bytes, &mut pos, 0)?;
    Some((id as u32, gen as u16, obj))
}

fn extract_objstm(decoded: &[u8], n: usize, first: usize) -> Vec<(u32, PdfObj)> {
    if first > decoded.len() {
        return Vec::new();
    }
    let mut hdr_pos = 0usize;
    let mut pairs = Vec::with_capacity(n);
    for _ in 0..n {
        skip_ws_comments(decoded, &mut hdr_pos);
        let Some(id) = read_uint(decoded, &mut hdr_pos) else {
            break;
        };
        skip_ws_comments(decoded, &mut hdr_pos);
        let Some(off) = read_uint(decoded, &mut hdr_pos) else {
            break;
        };
        pairs.push((id as u32, off as usize));
    }
    let mut out = Vec::with_capacity(pairs.len());
    for (id, rel_off) in pairs {
        let abs = first.saturating_add(rel_off);
        if abs >= decoded.len() {
            continue;
        }
        let mut p = abs;
        if let Some(obj) = parse_pdf_obj(decoded, &mut p, 0) {
            out.push((id, obj));
        }
    }
    out
}

fn parse_pdf_obj(bytes: &[u8], pos: &mut usize, depth: usize) -> Option<PdfObj> {
    if depth > MAX_PARSE_DEPTH {
        return None;
    }
    skip_ws_comments(bytes, pos);
    if *pos >= bytes.len() {
        return None;
    }
    match bytes[*pos] {
        b'/' => Some(PdfObj::Name(read_name(bytes, pos))),
        b'(' => Some(PdfObj::Str(read_literal_str(bytes, pos))),
        b'[' => {
            *pos += 1;
            let mut arr = Vec::new();
            loop {
                skip_ws_comments(bytes, pos);
                if *pos >= bytes.len() {
                    break;
                }
                if bytes[*pos] == b']' {
                    *pos += 1;
                    break;
                }
                let before = *pos;
                if let Some(item) = parse_pdf_obj(bytes, pos, depth + 1) {
                    arr.push(item);
                } else {
                    if *pos == before {
                        *pos += 1;
                    }
                    break;
                }
            }
            Some(PdfObj::Arr(arr))
        }
        b'<' => {
            if bytes[*pos..].starts_with(b"<<") {
                *pos += 2;
                let mut dict = BTreeMap::new();
                loop {
                    skip_ws_comments(bytes, pos);
                    if *pos >= bytes.len() {
                        break;
                    }
                    if bytes[*pos..].starts_with(b">>") {
                        *pos += 2;
                        break;
                    }
                    if bytes[*pos] != b'/' {
                        // Tolerant recovery: skip unexpected token inside dict.
                        *pos += 1;
                        continue;
                    }
                    let key = read_name(bytes, pos);
                    let val = parse_pdf_obj(bytes, pos, depth + 1).unwrap_or(PdfObj::Null);
                    dict.insert(key, val);
                }
                // Check for stream following dict (only at top-level object depth 0).
                if depth == 0 {
                    let saved = *pos;
                    skip_ws_comments(bytes, pos);
                    if bytes[*pos..].starts_with(b"stream") {
                        let after_kw = *pos + 6;
                        if after_kw < bytes.len()
                            && matches!(bytes[after_kw], b'\n' | b'\r')
                        {
                            *pos = after_kw;
                            if bytes[*pos] == b'\r' {
                                *pos += 1;
                                if *pos < bytes.len() && bytes[*pos] == b'\n' {
                                    *pos += 1;
                                }
                            } else {
                                *pos += 1;
                            }
                            let data_start = *pos;
                            let mut data_end: Option<usize> = None;
                            if let Some(PdfObj::Int(len)) = dict.get("Length") {
                                if *len >= 0 {
                                    let cand = data_start.saturating_add(*len as usize);
                                    if cand <= bytes.len() {
                                        let mut chk = cand;
                                        if chk < bytes.len() && bytes[chk] == b'\r' {
                                            chk += 1;
                                        }
                                        if chk < bytes.len() && bytes[chk] == b'\n' {
                                            chk += 1;
                                        }
                                        skip_ws_comments(bytes, &mut chk);
                                        if bytes[chk..].starts_with(b"endstream") {
                                            data_end = Some(cand);
                                            *pos = chk + 9;
                                        }
                                    }
                                }
                            }
                            let end = match data_end {
                                Some(e) => e,
                                None => {
                                    if let Some(rel) = find_subslice(&bytes[data_start..], b"endstream") {
                                        let mut e = data_start + rel;
                                        *pos = e + 9;
                                        if e > data_start && bytes[e - 1] == b'\n' {
                                            e -= 1;
                                        }
                                        if e > data_start && bytes[e - 1] == b'\r' {
                                            e -= 1;
                                        }
                                        e
                                    } else {
                                        *pos = bytes.len();
                                        bytes.len()
                                    }
                                }
                            };
                            return Some(PdfObj::Stream {
                                dict,
                                data: bytes[data_start..end].to_vec(),
                            });
                        }
                    }
                    *pos = saved;
                }
                Some(PdfObj::Dict(dict))
            } else {
                Some(PdfObj::Str(read_hex_str(bytes, pos)))
            }
        }
        b't' if bytes[*pos..].starts_with(b"true") => {
            *pos += 4;
            Some(PdfObj::Bool(true))
        }
        b'f' if bytes[*pos..].starts_with(b"false") => {
            *pos += 5;
            Some(PdfObj::Bool(false))
        }
        b'n' if bytes[*pos..].starts_with(b"null") => {
            *pos += 4;
            Some(PdfObj::Null)
        }
        b'+' | b'-' | b'.' | b'0'..=b'9' => {
            let start = *pos;
            // Check for indirect reference `N G R`.
            if bytes[*pos].is_ascii_digit() {
                if let Some(id) = read_uint(bytes, pos) {
                    let after_id = *pos;
                    let mut p = after_id;
                    skip_ws_comments(bytes, &mut p);
                    if let Some(gen) = read_uint(bytes, &mut p) {
                        skip_ws_comments(bytes, &mut p);
                        if p < bytes.len()
                            && bytes[p] == b'R'
                            && (p + 1 == bytes.len() || is_ws(bytes[p + 1]) || is_delim(bytes[p + 1]))
                        {
                            *pos = p + 1;
                            return Some(PdfObj::Ref(id as u32, gen as u16));
                        }
                    }
                    *pos = start;
                }
            }
            while *pos < bytes.len() && !is_ws(bytes[*pos]) && !is_delim(bytes[*pos]) {
                *pos += 1;
            }
            let s = std::str::from_utf8(&bytes[start..*pos]).ok()?;
            if !s.contains('.') {
                if let Ok(i) = s.parse::<i64>() {
                    return Some(PdfObj::Int(i));
                }
            }
            let f = s.parse::<f64>().ok()?;
            Some(PdfObj::Real(f))
        }
        _ => None,
    }
}

fn is_ws(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn skip_ws_comments(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() {
        if is_ws(bytes[*pos]) {
            *pos += 1;
        } else if bytes[*pos] == b'%' {
            while *pos < bytes.len() && bytes[*pos] != b'\n' && bytes[*pos] != b'\r' {
                *pos += 1;
            }
        } else {
            break;
        }
    }
}

fn read_uint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let start = *pos;
    while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
        *pos += 1;
    }
    if *pos == start {
        return None;
    }
    std::str::from_utf8(&bytes[start..*pos]).ok()?.parse::<u64>().ok()
}

fn read_name(bytes: &[u8], pos: &mut usize) -> String {
    *pos += 1; // skip '/'
    let mut name = String::new();
    while *pos < bytes.len() && !is_ws(bytes[*pos]) && !is_delim(bytes[*pos]) {
        if bytes[*pos] == b'#' && *pos + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_v(bytes[*pos + 1]), hex_v(bytes[*pos + 2])) {
                name.push(((h << 4) | l) as char);
                *pos += 3;
                continue;
            }
        }
        name.push(bytes[*pos] as char);
        *pos += 1;
    }
    // Keep unused warning away if escape_pdf_name is referenced here indirectly.
    let _ = escape_pdf_name;
    name
}

fn read_literal_str(bytes: &[u8], pos: &mut usize) -> Vec<u8> {
    let mut out = Vec::new();
    *pos += 1; // skip '('
    let mut depth = 1usize;
    while *pos < bytes.len() && depth > 0 {
        let b = bytes[*pos];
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
                if *pos >= bytes.len() {
                    break;
                }
                let esc = bytes[*pos];
                *pos += 1;
                match esc {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0c),
                    b'(' | b')' | b'\\' => out.push(esc),
                    b'\r' => {
                        if *pos < bytes.len() && bytes[*pos] == b'\n' {
                            *pos += 1;
                        }
                    }
                    b'\n' => {}
                    b'0'..=b'7' => {
                        let mut val = (esc - b'0') as u32;
                        for _ in 0..2 {
                            if *pos < bytes.len() && (b'0'..=b'7').contains(&bytes[*pos]) {
                                val = val * 8 + (bytes[*pos] - b'0') as u32;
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
                if *pos < bytes.len() && bytes[*pos] == b'\n' {
                    *pos += 1;
                }
                out.push(b'\n');
            }
            other => out.push(other),
        }
    }
    out
}

fn read_hex_str(bytes: &[u8], pos: &mut usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut hi: Option<u8> = None;
    *pos += 1; // skip '<'
    while *pos < bytes.len() {
        let b = bytes[*pos];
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

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::builder::build_demo_pdf;

    #[test]
    fn test_parse_serialize_roundtrip_and_patch() {
        let pdf = build_demo_pdf();
        let mut doc = PdfDocument::parse(&pdf).unwrap();
        assert_eq!(doc.xref_kind, "classic");
        assert_eq!(doc.incremental_revisions, 1);
        assert_eq!(doc.ordered_page_ids().len(), 6);
        assert!(doc.has_risk_flag("AcroForm"));
        assert!(doc.has_risk_flag("URI"));
        assert!(!doc.has_risk_flag("JavaScript"));
        assert!(!doc.has_risk_flag("Launch"));

        let info_id = doc.trailer.get("Info").and_then(|v| v.as_ref()).unwrap().0;
        doc.patch_dict_key(info_id, "Title", "(Patched Specimen)").unwrap();
        let re_bytes = doc.serialize();
        let doc2 = PdfDocument::parse(&re_bytes).unwrap();
        assert_eq!(doc2.ordered_page_ids().len(), 6);
        let (_, info2) = doc2.objects.get(&info_id).unwrap();
        assert_eq!(
            info2.dict_get("Title").and_then(|v| v.as_str_lossy()),
            Some("Patched Specimen".to_string())
        );

        let replaced = doc.replace_literal_text("rusty pdf", "RUSTY STUDIO", false, None);
        assert!(replaced >= 1);

        let bd = doc.byte_breakdown(pdf.len());
        assert!(bd.get_usize("totalBytes").unwrap() == pdf.len());
        let sum = doc.objects_summary_json(10, "");
        assert!(sum.get_usize("total").unwrap() > 10);
    }

    #[test]
    fn test_png_predictor_unfilter() {
        // 3x2 grayscale (cols=3, colors=1, bpc=8), PNG Up (2) and Sub (1).
        let encoded = vec![
            1, 10, 5, 3, // Sub: 10, 15, 18
            2, 1, 2, 3, // Up:  11, 17, 21
        ];
        let mut parms = BTreeMap::new();
        parms.insert("Predictor".to_string(), PdfObj::Int(12));
        parms.insert("Columns".to_string(), PdfObj::Int(3));
        let out = apply_predictor(encoded, Some(&parms)).unwrap();
        assert_eq!(out, vec![10, 15, 18, 11, 17, 21]);
    }
}
