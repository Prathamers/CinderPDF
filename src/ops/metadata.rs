// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Basic pure-Rust PDF metadata & history cleanup (zero-dependency, WASM-ready).
//!
//! Removes `/Info` metadata (author, title, creator, producer, subject, keywords, timestamps),
//! catalog XMP `/Metadata` streams, and stale incremental revisions (`%%EOF` history) via
//! reachability garbage collection and fresh single-revision serialization.

use std::collections::{HashSet, VecDeque};

use crate::pdf::types::PdfObj;
use crate::pdf::PdfDocument;
use crate::util::AppResult;

/// Summary of items removed by `clean_metadata`.
#[derive(Debug, Clone, Default)]
pub struct MetadataCleanReport {
    pub bytes: Vec<u8>,
    pub removed_items: Vec<String>,
    pub revisions_before: usize,
    pub gc_removed_objects: usize,
}

/// Remove basic document metadata, hidden XMP packets, and incremental save history in pure Rust.
pub fn clean_metadata(
    pdf_bytes: &[u8],
    clear_info: bool,
    clear_xmp: bool,
    clear_history: bool,
) -> AppResult<MetadataCleanReport> {
    let mut doc = PdfDocument::parse(pdf_bytes)?;
    let revisions_before = doc.incremental_revisions;
    let mut removed_items = Vec::new();

    if clear_info && doc.trailer.remove("Info").is_some() {
        removed_items.push("Document Info metadata (/Info)".to_string());
    }

    if clear_xmp {
        if let Some(root_id) = doc
            .trailer
            .get("Root")
            .and_then(|v| v.as_ref())
            .map(|(id, _)| id)
        {
            if let Some((_, PdfObj::Dict(rdict))) = doc.objects.get_mut(&root_id) {
                if rdict.remove("Metadata").is_some() {
                    removed_items.push("XMP XML metadata stream (/Metadata)".to_string());
                }
            }
        }
    }

    let mut gc_removed = 0usize;
    if clear_history || clear_info || clear_xmp {
        let mut roots = Vec::new();
        for key in ["Root", "Info", "Encrypt"] {
            if let Some(v) = doc.trailer.get(key) {
                v.collect_refs(&mut roots);
            }
        }
        if !roots.is_empty() {
            let mut reachable = HashSet::new();
            let mut q = VecDeque::new();
            for r in roots {
                if reachable.insert(r) {
                    q.push_back(r);
                }
            }
            while let Some(id) = q.pop_front() {
                if let Some((_, obj)) = doc.objects.get(&id) {
                    let mut refs = Vec::new();
                    obj.collect_refs(&mut refs);
                    for r in refs {
                        if reachable.insert(r) {
                            q.push_back(r);
                        }
                    }
                }
            }
            let before = doc.objects.len();
            doc.objects.retain(|id, _| reachable.contains(id));
            gc_removed = before.saturating_sub(doc.objects.len());
        }
        if clear_history && (revisions_before > 1 || gc_removed > 0) {
            removed_items.push("Incremental save history & orphan objects".to_string());
        }
    }

    let bytes = doc.serialize();
    Ok(MetadataCleanReport {
        bytes,
        removed_items,
        revisions_before,
        gc_removed_objects: gc_removed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::builder::build_demo_pdf;

    #[test]
    fn test_clean_metadata_removes_info_and_xmp() {
        let demo = build_demo_pdf();
        let report = clean_metadata(&demo, true, true, true).unwrap();
        assert!(!report.removed_items.is_empty());
        let parsed = PdfDocument::parse(&report.bytes).unwrap();
        assert!(!parsed.trailer.contains_key("Info"));
        let root_id = parsed.trailer.get("Root").unwrap().as_ref().unwrap().0;
        let root = &parsed.objects.get(&root_id).unwrap().1;
        assert!(root.dict_get("Metadata").is_none());
        assert_eq!(parsed.incremental_revisions, 1);
    }
}
