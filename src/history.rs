// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Content-addressed snapshot store for time-travel undo/redo and named checkpoints.

use std::collections::{HashMap, HashSet};

use crate::json_obj;
use crate::util::{format_iso_utc, now_secs, sha256_hex, Json};

/// Default maximum timeline entries kept in memory (pinned checkpoints and current entry are preserved).
pub const DEFAULT_MAX_ENTRIES: usize = 40;

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub hash: String,
    pub short_hash: String,
    pub label: String,
    pub size: usize,
    pub delta_bytes: i64,
    pub page_count: usize,
    pub timestamp: String,
    pub pinned: bool,
}

#[derive(Debug)]
pub struct HistoryStore {
    blobs: HashMap<String, Vec<u8>>,
    entries: Vec<HistoryEntry>,
    current_index: Option<usize>,
    max_entries: usize,
}

impl Default for HistoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryStore {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_MAX_ENTRIES)
    }

    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            blobs: HashMap::new(),
            entries: Vec::new(),
            current_index: None,
            max_entries: max_entries.max(2),
        }
    }

    /// Replace all history with a new initial document snapshot.
    pub fn reset(&mut self, bytes: Vec<u8>, label: impl Into<String>, page_count: usize) {
        self.blobs.clear();
        self.entries.clear();
        self.current_index = None;
        self.push_internal(bytes, label.into(), page_count, 0);
    }

    /// Push a new snapshot after the current cursor, truncating any redo branch.
    pub fn push(&mut self, bytes: Vec<u8>, label: impl Into<String>, page_count: usize) {
        let label = label.into();
        let prev_size = if let Some(idx) = self.current_index {
            let prev = self.entries[idx].size;
            self.entries.truncate(idx + 1);
            prev
        } else {
            self.entries.clear();
            self.blobs.clear();
            bytes.len()
        };
        let delta = bytes.len() as i64 - prev_size as i64;
        self.push_internal(bytes, label, page_count, delta);
        self.enforce_limit();
        self.gc_blobs();
    }

    fn push_internal(&mut self, bytes: Vec<u8>, label: String, page_count: usize, delta_bytes: i64) {
        let size = bytes.len();
        let hash = sha256_hex(&bytes);
        let short_hash = hash[..8.min(hash.len())].to_string();
        let timestamp = format_iso_utc(now_secs());
        self.blobs.entry(hash.clone()).or_insert(bytes);
        self.entries.push(HistoryEntry {
            hash,
            short_hash,
            label,
            size,
            delta_bytes,
            page_count,
            timestamp,
            pinned: false,
        });
        self.current_index = Some(self.entries.len() - 1);
    }

    fn enforce_limit(&mut self) {
        while self.entries.len() > self.max_entries {
            let cur = self.current_index;
            let victim = self
                .entries
                .iter()
                .enumerate()
                .position(|(i, e)| !e.pinned && Some(i) != cur);
            match victim {
                Some(i) => {
                    self.entries.remove(i);
                    if let Some(c) = self.current_index {
                        if i < c {
                            self.current_index = Some(c - 1);
                        }
                    }
                }
                None => break, // Preserve all pinned checkpoints and current entry.
            }
        }
    }

    fn gc_blobs(&mut self) {
        let live: HashSet<&str> = self.entries.iter().map(|e| e.hash.as_str()).collect();
        self.blobs.retain(|k, _| live.contains(k.as_str()));
    }

    pub fn undo(&mut self) -> Option<Vec<u8>> {
        let idx = self.current_index?;
        if idx == 0 {
            return None;
        }
        self.current_index = Some(idx - 1);
        self.current_bytes()
    }

    pub fn redo(&mut self) -> Option<Vec<u8>> {
        let idx = self.current_index?;
        if idx + 1 >= self.entries.len() {
            return None;
        }
        self.current_index = Some(idx + 1);
        self.current_bytes()
    }

    pub fn jump(&mut self, index: usize) -> Option<Vec<u8>> {
        if index >= self.entries.len() {
            return None;
        }
        self.current_index = Some(index);
        self.current_bytes()
    }

    /// Pin and rename the current snapshot as a named checkpoint.
    pub fn checkpoint(&mut self, label: impl Into<String>) -> bool {
        let Some(idx) = self.current_index else {
            return false;
        };
        let Some(entry) = self.entries.get_mut(idx) else {
            return false;
        };
        let trimmed = label.into().trim().to_string();
        if !trimmed.is_empty() {
            entry.label = trimmed;
        }
        entry.pinned = true;
        true
    }

    pub fn bytes_at(&self, index: usize) -> Option<Vec<u8>> {
        let entry = self.entries.get(index)?;
        self.blobs.get(&entry.hash).cloned()
    }

    pub fn entry_at(&self, index: usize) -> Option<&HistoryEntry> {
        self.entries.get(index)
    }

    pub fn current_bytes(&self) -> Option<Vec<u8>> {
        self.current_index.and_then(|idx| self.bytes_at(idx))
    }

    pub fn current_entry(&self) -> Option<&HistoryEntry> {
        self.current_index.and_then(|idx| self.entries.get(idx))
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current_index
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn can_undo(&self) -> bool {
        matches!(self.current_index, Some(i) if i > 0)
    }

    pub fn can_redo(&self) -> bool {
        matches!(self.current_index, Some(i) if i + 1 < self.entries.len())
    }

    pub fn blob_count(&self) -> usize {
        self.blobs.len()
    }

    pub fn to_json(&self) -> Json {
        let entries = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                json_obj! {
                    "index" => Json::usize(i),
                    "hash" => Json::s(&e.hash),
                    "shortHash" => Json::s(&e.short_hash),
                    "label" => Json::s(&e.label),
                    "size" => Json::usize(e.size),
                    "deltaBytes" => Json::i(e.delta_bytes),
                    "pageCount" => Json::usize(e.page_count),
                    "timestamp" => Json::s(&e.timestamp),
                    "pinned" => Json::b(e.pinned),
                }
            })
            .collect();

        json_obj! {
            "index" => match self.current_index {
                Some(i) => Json::usize(i),
                None => Json::Null,
            },
            "entries" => Json::arr(entries),
            "canUndo" => Json::b(self.can_undo()),
            "canRedo" => Json::b(self.can_redo()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reset_push_dedup_and_deltas() {
        let mut h = HistoryStore::new();
        assert!(h.is_empty());
        assert!(!h.can_undo());
        assert!(!h.can_redo());
        assert!(h.current_bytes().is_none());

        h.reset(b"v1-pdf".to_vec(), "Initial", 2);
        assert_eq!(h.len(), 1);
        assert_eq!(h.blob_count(), 1);
        assert_eq!(h.current_entry().unwrap().delta_bytes, 0);

        h.push(b"v2-longer-pdf".to_vec(), "Rotate", 2);
        assert_eq!(h.len(), 2);
        assert_eq!(h.blob_count(), 2);
        assert_eq!(h.current_entry().unwrap().delta_bytes, 7);

        // Identical content deduplicates blob storage while preserving timeline entry.
        h.push(b"v2-longer-pdf".to_vec(), "No-op save", 2);
        assert_eq!(h.len(), 3);
        assert_eq!(h.blob_count(), 2);
        assert_eq!(h.current_entry().unwrap().delta_bytes, 0);
        assert_eq!(
            h.entry_at(1).unwrap().hash,
            h.entry_at(2).unwrap().hash
        );
    }

    #[test]
    fn test_undo_redo_truncate_and_jump() {
        let mut h = HistoryStore::new();
        h.reset(b"a".to_vec(), "A", 1);
        h.push(b"bb".to_vec(), "B", 2);
        h.push(b"ccc".to_vec(), "C", 3);

        assert!(h.can_undo());
        assert!(!h.can_redo());
        assert_eq!(h.undo().unwrap(), b"bb");
        assert_eq!(h.current_index(), Some(1));
        assert!(h.can_redo());

        assert_eq!(h.redo().unwrap(), b"ccc");
        assert_eq!(h.current_index(), Some(2));
        assert!(h.redo().is_none());

        assert_eq!(h.jump(0).unwrap(), b"a");
        assert_eq!(h.current_index(), Some(0));
        assert!(h.undo().is_none());

        // Pushing from index 0 truncates redo branch ("B", "C") and GCs unused blobs.
        h.push(b"dddd".to_vec(), "D", 4);
        assert_eq!(h.len(), 2);
        assert_eq!(h.blob_count(), 2);
        assert!(!h.can_redo());
        assert_eq!(h.bytes_at(1).unwrap(), b"dddd");
        assert!(h.bytes_at(2).is_none());
    }

    #[test]
    fn test_checkpoint_and_memory_cap_preserve_pinned_and_current() {
        let mut h = HistoryStore::with_capacity(3);
        h.reset(b"s0".to_vec(), "Start", 1);
        assert!(h.checkpoint("Baseline"));
        assert!(h.current_entry().unwrap().pinned);
        assert_eq!(h.current_entry().unwrap().label, "Baseline");

        h.push(b"s1".to_vec(), "E1", 1);
        h.push(b"s2".to_vec(), "E2", 1);
        h.push(b"s3".to_vec(), "E3", 1);

        // E1 (oldest unpinned non-current) should be evicted; Baseline (pinned) stays.
        assert_eq!(h.len(), 3);
        let labels: Vec<&str> = (0..h.len())
            .map(|i| h.entry_at(i).unwrap().label.as_str())
            .collect();
        assert_eq!(labels, vec!["Baseline", "E2", "E3"]);
        assert_eq!(h.blob_count(), 3);
        assert_eq!(h.current_bytes().unwrap(), b"s3");

        // Jump back to Baseline, push enough to fill, current must remain safe.
        assert_eq!(h.jump(0).unwrap(), b"s0");
        assert!(h.checkpoint("  ")); // Blank rename preserves label.
        assert_eq!(h.current_entry().unwrap().label, "Baseline");

        // Verify JSON shape.
        let j = h.to_json();
        assert_eq!(j.get_usize("index"), Some(0));
        assert_eq!(j.get_bool("canUndo"), Some(false));
        assert_eq!(j.get_bool("canRedo"), Some(true));
        let entries = j.get_arr("entries").unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].get_str("label"), Some("Baseline"));
        assert_eq!(entries[0].get_bool("pinned"), Some(true));
        assert_eq!(entries[0].get_str("shortHash").unwrap().len(), 8);
    }

    #[test]
    fn test_push_on_empty_initializes_store() {
        let mut h = HistoryStore::new();
        h.push(b"first".to_vec(), "First", 3);
        assert_eq!(h.len(), 1);
        assert_eq!(h.current_index(), Some(0));
        assert_eq!(h.current_entry().unwrap().delta_bytes, 0);
        assert_eq!(h.current_bytes().unwrap(), b"first");
    }
}
