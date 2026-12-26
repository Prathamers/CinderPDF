/* SPDX-License-Identifier: AGPL-3.0-only
 * Copyright (c) 2026 Prathamers / CinderPDF Contributors
 * This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF
 */

/* codename:rusty pdf — Command Palette & Shortcuts (ui/palette.js)
 * Owns: <dialog id="modal-palette">, <dialog id="modal-shortcuts">
 * 65+ fuzzy-searchable commands across Document, View, Edit, Pages, Security, Data, Optimize, Developer, Flow.
 * Strictly XSS-safe DOM construction (never uses innerHTML).
 */
(() => {
  'use strict';

  const local = {
    initialized: false,
    query: '',
    activeIdx: 0,
    filtered: [],
    extraCommands: [],
    listEl: null,
    inputEl: null,
    countEl: null,
  };

  function R() { return window.Rusty || null; }
  function S() { return (R() && R().state) || { doc: null, page: 1 }; }
  function P() { return window.RustyPanels || null; }

  function el(tag, attrs, ...children) {
    const node = document.createElement(tag);
    if (attrs) {
      for (const [k, v] of Object.entries(attrs)) {
        if (v === null || v === undefined || v === false) continue;
        if (k === 'class' || k === 'className') node.className = v;
        else if (k === 'style') {
          if (typeof v === 'string') node.style.cssText = v;
          else Object.assign(node.style, v);
        } else if (k.startsWith('on') && typeof v === 'function') {
          node.addEventListener(k.slice(2).toLowerCase(), v);
        } else if (k === 'value') {
          node.setAttribute('value', String(v));
          node._pv = String(v);
        } else {
          node.setAttribute(k, v === true ? '' : String(v));
        }
      }
    }
    for (const c of children.flat()) {
      if (c === null || c === undefined || c === false) continue;
      node.appendChild(c instanceof Node ? c : document.createTextNode(String(c)));
    }
    if (Object.prototype.hasOwnProperty.call(node, '_pv')) { node.value = node._pv; delete node._pv; }
    return node;
  }

  function clear(node) {
    if (!node) return;
    while (node.firstChild) node.removeChild(node.firstChild);
  }

  function toast(msg, kind = 'info') {
    if (R() && typeof R().toast === 'function') R().toast(msg, kind);
  }

  async function api(path, opts = {}) {
    if (!R() || typeof R().api !== 'function') throw new Error('API unavailable');
    const options = { ...opts };
    if (typeof options.body === 'string') {
      const headers = new Headers(options.headers || {});
      if (!headers.has('Content-Type')) headers.set('Content-Type', 'application/json');
      options.headers = headers;
    }
    return R().api(path, options);
  }

  function requireDoc(fn) {
    return () => {
      if (!S().doc) { toast('Open a PDF first', 'warn'); return; }
      return fn();
    };
  }

  function applyDoc(res, msg) {
    if (R() && typeof R().applyDocUpdate === 'function') R().applyDocUpdate(res, msg);
  }

  async function postDoc(path, body, msg) {
    try {
      const res = await api(path, { method: 'POST', body: JSON.stringify(body || {}) });
      applyDoc(res, msg);
    } catch (e) {
      toast(`${msg || 'Action'} failed: ${e.message}`, 'err');
    }
  }

  function baseCommands() {
    const curPage = () => String(S().page || 1);
    return [
      // Document
      { id: 'doc.demo', cat: 'Document', title: 'Load Demo 6-Page PDF', keys: 'sample showcase test', kbd: '', run: () => postDoc('/api/doc/demo', {}, 'Loaded demo PDF') },
      { id: 'doc.blank', cat: 'Document', title: 'New Blank PDF', keys: 'create empty page', kbd: '', run: () => postDoc('/api/doc/blank', { pages: 1, template: 'blank' }, 'Created blank PDF') },
      { id: 'doc.lined', cat: 'Document', title: 'New Lined Paper PDF', keys: 'ruled notebook', kbd: '', run: () => postDoc('/api/doc/blank', { pages: 1, template: 'lined' }, 'Created lined PDF') },
      { id: 'doc.grid', cat: 'Document', title: 'New Grid Paper PDF', keys: 'graph quad', kbd: '', run: () => postDoc('/api/doc/blank', { pages: 1, template: 'grid' }, 'Created grid PDF') },
      { id: 'doc.dot', cat: 'Document', title: 'New Dot Grid PDF', keys: 'bullet journal', kbd: '', run: () => postDoc('/api/doc/blank', { pages: 1, template: 'dot' }, 'Created dot-grid PDF') },
      { id: 'doc.cornell', cat: 'Document', title: 'New Cornell Notes PDF', keys: 'study notes template', kbd: '', run: () => postDoc('/api/doc/blank', { pages: 1, template: 'cornell' }, 'Created Cornell notes PDF') },
      { id: 'doc.save', cat: 'Document', title: 'Save PDF to Disk', keys: 'write export', kbd: 'Ctrl+S', run: requireDoc(() => postDoc('/api/doc/save', {}, 'Saved PDF')) },
      {
        id: 'doc.download', cat: 'Document', title: 'Download Current PDF', keys: 'export save copy', kbd: '',
        run: requireDoc(async () => {
          const name = (S().doc && S().doc.name) || 'document.pdf';
          const res = await R().apiRaw(`/api/doc/download?name=${encodeURIComponent(name)}`);
          const blob = await res.blob();
          const url = URL.createObjectURL(blob);
          const a = el('a', { href: url, download: name, style: 'display:none' });
          document.body.appendChild(a);
          a.click();
          setTimeout(() => { URL.revokeObjectURL(url); a.remove(); }, 1500);
          toast(`Downloaded ${name}`, 'ok');
        }),
      },
      { id: 'doc.undo', cat: 'Document', title: 'Undo Last Snapshot', keys: 'history back time travel', kbd: 'Ctrl+Z', run: () => postDoc('/api/history/undo', {}, 'Undid last change') },
      { id: 'doc.redo', cat: 'Document', title: 'Redo Next Snapshot', keys: 'history forward', kbd: 'Ctrl+Shift+Z', run: () => postDoc('/api/history/redo', {}, 'Redid change') },
      {
        id: 'doc.checkpoint', cat: 'Document', title: 'Pin Named Checkpoint Snapshot', keys: 'history tag version bookmark', kbd: '',
        run: requireDoc(async () => {
          const label = window.prompt('Checkpoint label:', 'Milestone');
          if (!label) return;
          const res = await api('/api/history/checkpoint', { method: 'POST', body: JSON.stringify({ label }) });
          if (res.history) S().history = res.history;
          toast(`Pinned checkpoint "${label}"`, 'ok');
        }),
      },
      { id: 'doc.diffSnap', cat: 'Document', title: 'Diff vs Earlier Snapshot', keys: 'compare version history', kbd: '', run: requireDoc(() => window.RustyDiff && window.RustyDiff.open('snapshot')) },
      { id: 'doc.diffFile', cat: 'Document', title: 'Diff vs Uploaded PDF File', keys: 'compare external', kbd: '', run: requireDoc(() => window.RustyDiff && window.RustyDiff.open('file')) },

      // View
      { id: 'view.theme', cat: 'View', title: 'Toggle Dark / Light Theme', keys: 'appearance mode', kbd: '', run: () => R() && R().setTheme(S().theme === 'dark' ? 'light' : 'dark') },
      { id: 'view.zoomFit', cat: 'View', title: 'Zoom: Fit Page', keys: 'scale reset', kbd: '0', run: () => R() && R().setZoom('fit') },
      { id: 'view.zoomWidth', cat: 'View', title: 'Zoom: Fit Width', keys: 'scale', kbd: 'W', run: () => R() && R().setZoom('width') },
      { id: 'view.zoom100', cat: 'View', title: 'Zoom: 100%', keys: 'actual size', kbd: '1', run: () => R() && R().setZoom(1) },
      { id: 'view.rfNone', cat: 'View', title: 'Reading Filter: Standard (None)', keys: 'color filter reset', kbd: '', run: () => R() && R().setReadingFilter('none') },
      { id: 'view.rfNight', cat: 'View', title: 'Reading Filter: Night', keys: 'dark invert eye strain', kbd: '', run: () => R() && R().setReadingFilter('night') },
      { id: 'view.rfSepia', cat: 'View', title: 'Reading Filter: Sepia Paper', keys: 'warm eye', kbd: '', run: () => R() && R().setReadingFilter('sepia') },
      { id: 'view.rfEink', cat: 'View', title: 'Reading Filter: E-Ink High Contrast', keys: 'kindle mono', kbd: '', run: () => R() && R().setReadingFilter('eink') },
      { id: 'view.rfBlue', cat: 'View', title: 'Reading Filter: Blueprint', keys: 'cyan engineering', kbd: '', run: () => R() && R().setReadingFilter('blueprint') },
      { id: 'view.shortcuts', cat: 'View', title: 'Keyboard Shortcuts Reference', keys: 'help hotkeys keys', kbd: '?', run: () => openShortcuts() },
      { id: 'view.settings', cat: 'View', title: 'Open Settings Tab', keys: 'preferences preset simple advanced configure', kbd: '', run: () => R() && R().toggleRightTab('settings') },
      { id: 'view.presetSimple', cat: 'View', title: 'Preset: Simple Mode', keys: 'clean minimal basic workspace', kbd: '', run: () => R() && R().setPreset('simple') },
      { id: 'view.presetAdvanced', cat: 'View', title: 'Preset: Advanced Mode', keys: 'full studio power workspace', kbd: '', run: () => R() && R().setPreset('advanced') },
      { id: 'view.onboarding', cat: 'View', title: 'Open Getting Started Setup', keys: 'welcome presets wizard onboarding', kbd: '', run: () => R() && R().openOnboarding() },

      // Edit
      { id: 'edit.find', cat: 'Edit', title: 'Find & Replace Text', keys: 'search substitute stream', kbd: 'Ctrl+F', run: () => R() && R().toggleRightTab('edit') },
      { id: 'edit.watermark', cat: 'Edit', title: 'Stamp CONFIDENTIAL Watermark', keys: 'diagonal overlay tiled', kbd: '', run: requireDoc(() => postDoc('/api/edit/watermark', { text: 'CONFIDENTIAL', pages: 'all', tiled: true, angle: -35, fontSize: 44, opacity: 0.14, color: '#D94E28' }, 'Stamped watermark')) },
      { id: 'edit.dndLabel', cat: 'Edit', title: 'Stamp DO NOT DISTRIBUTE Label', keys: 'watermark dnd restricted label stamp', kbd: '', run: requireDoc(() => postDoc('/api/edit/watermark', { text: 'DO NOT DISTRIBUTE', pages: 'all', tiled: true, angle: -35, fontSize: 38, opacity: 0.16, color: '#D94E28' }, 'Stamped DO NOT DISTRIBUTE')) },
      { id: 'edit.bates', cat: 'Edit', title: 'Stamp Bates Numbers (EX-00001)', keys: 'legal exhibit courtroom numbering', kbd: '', run: requireDoc(() => postDoc('/api/edit/bates', { prefix: 'EX-', suffix: '', start: 1, digits: 5, position: 'bottom-right', fontSize: 9, color: '#444440', pages: 'all' }, 'Stamped Bates numbers')) },
      { id: 'edit.hf', cat: 'Edit', title: 'Headers & Footers Panel', keys: 'page number date token', kbd: '', run: () => R() && R().toggleRightTab('edit') },
      { id: 'edit.inkSaver', cat: 'Edit', title: 'Ink-Saver Export Transform', keys: 'print toner eco', kbd: '', run: requireDoc(() => postDoc('/api/edit/theme_export', { mode: 'ink-saver' }, 'Applied Ink-Saver')) },
      { id: 'edit.gray', cat: 'Edit', title: 'Grayscale Export Transform', keys: 'black white monochrome', kbd: '', run: requireDoc(() => postDoc('/api/edit/theme_export', { mode: 'grayscale' }, 'Applied Grayscale')) },
      { id: 'edit.darkPdf', cat: 'Edit', title: 'Dark-Invert PDF Export', keys: 'night invert permanent', kbd: '', run: requireDoc(() => postDoc('/api/edit/theme_export', { mode: 'dark-invert' }, 'Applied Dark-Invert')) },
      { id: 'edit.sepiaPdf', cat: 'Edit', title: 'Sepia PDF Export', keys: 'warm archival permanent', kbd: '', run: requireDoc(() => postDoc('/api/edit/theme_export', { mode: 'sepia' }, 'Applied Sepia')) },
      { id: 'tool.select', cat: 'Edit', title: 'Tool: Select / Text', keys: 'pointer cursor', kbd: 'V', run: () => R() && R().setTool('select') },
      { id: 'tool.redact', cat: 'Edit', title: 'Tool: Draw Redaction Box', keys: 'blackout burn censor', kbd: 'R', run: () => R() && R().setTool('redact') },
      { id: 'tool.text', cat: 'Edit', title: 'Tool: Add Text Overlay', keys: 'type stamp', kbd: 'T', run: () => R() && R().setTool('text') },
      { id: 'tool.note', cat: 'Edit', title: 'Tool: Sticky Note Annotation', keys: 'comment', kbd: 'N', run: () => R() && R().setTool('note') },
      { id: 'tool.highlight', cat: 'Edit', title: 'Tool: Highlight Region', keys: 'marker', kbd: 'H', run: () => R() && R().setTool('highlight') },
      { id: 'tool.ink', cat: 'Edit', title: 'Tool: Freehand Ink / Signature', keys: 'draw sign pen', kbd: 'I', run: () => R() && R().setTool('ink') },

      // Pages
      { id: 'page.rotL', cat: 'Pages', title: 'Rotate Current Page Left (-90°)', keys: 'ccw turn', kbd: '[', run: requireDoc(() => postDoc('/api/pages/rotate', { pages: curPage(), degrees: -90 }, 'Rotated -90°')) },
      { id: 'page.rotR', cat: 'Pages', title: 'Rotate Current Page Right (+90°)', keys: 'cw turn', kbd: ']', run: requireDoc(() => postDoc('/api/pages/rotate', { pages: curPage(), degrees: 90 }, 'Rotated +90°')) },
      { id: 'page.rotAll180', cat: 'Pages', title: 'Rotate All Pages 180°', keys: 'upside down flip', kbd: '', run: requireDoc(() => postDoc('/api/pages/rotate', { pages: 'all', degrees: 180 }, 'Rotated all 180°')) },
      { id: 'page.reverse', cat: 'Pages', title: 'Reverse Page Order', keys: 'flip order back front', kbd: '', run: requireDoc(() => postDoc('/api/pages/reverse', {}, 'Reversed page order')) },
      { id: 'page.dup', cat: 'Pages', title: 'Duplicate Current Page', keys: 'clone copy', kbd: '', run: requireDoc(() => postDoc('/api/pages/duplicate', { pages: curPage() }, 'Duplicated page')) },
      { id: 'page.del', cat: 'Pages', title: 'Delete Current Page', keys: 'remove drop', kbd: '', run: requireDoc(() => postDoc('/api/pages/delete', { pages: curPage() }, 'Deleted page')) },
      { id: 'page.insertBlank', cat: 'Pages', title: 'Insert Blank Page After Current', keys: 'add sheet', kbd: '', run: requireDoc(() => postDoc('/api/pages/insert', { after: S().page || 1, count: 1, template: 'blank', size: 'letter' }, 'Inserted blank page')) },
      { id: 'page.insertCornell', cat: 'Pages', title: 'Insert Cornell Notes Page After Current', keys: 'add notes template', kbd: '', run: requireDoc(() => postDoc('/api/pages/insert', { after: S().page || 1, count: 1, template: 'cornell', size: 'letter' }, 'Inserted Cornell page')) },
      { id: 'page.crop', cat: 'Pages', title: 'Auto-Crop Margins (All Pages)', keys: 'trim whitespace bbox', kbd: '', run: requireDoc(() => postDoc('/api/pages/crop', { pages: 'all', mode: 'auto', marginPt: 18 }, 'Auto-cropped margins')) },
      { id: 'page.a4', cat: 'Pages', title: 'Resize All Pages to A4', keys: 'normalize dimensions', kbd: '', run: requireDoc(() => postDoc('/api/pages/resize', { pages: 'all', size: 'a4' }, 'Resized all to A4')) },
      { id: 'page.letter', cat: 'Pages', title: 'Resize All Pages to Letter', keys: 'normalize dimensions us', kbd: '', run: requireDoc(() => postDoc('/api/pages/resize', { pages: 'all', size: 'letter' }, 'Resized all to Letter')) },
      { id: 'page.nup2x2', cat: 'Pages', title: 'Imposition: 2×2 N-up Grid', keys: 'handout sheets combine', kbd: '', run: requireDoc(() => postDoc('/api/pages/nup', { grid: '2x2', size: 'letter', margin: 16 }, 'Built 2×2 N-up')) },
      { id: 'page.booklet', cat: 'Pages', title: 'Build Saddle-Stitch Booklet', keys: 'zine fold signature print', kbd: '', run: requireDoc(() => postDoc('/api/pages/booklet', { size: 'letter' }, 'Built saddle-stitch booklet')) },
      { id: 'page.blanks', cat: 'Pages', title: 'Detect Blank Pages & Split Segments', keys: 'empty scan white', kbd: '', run: requireDoc(() => { R() && R().toggleRightTab('page'); P() && P().detectBlanks(); }) },
      { id: 'page.interleave', cat: 'Pages', title: 'Interleave Duplex Scans', keys: 'merge odd even adf', kbd: '', run: () => P() && P().focusSection('page', 'merge') },

      // Security
      { id: 'sec.audit', cat: 'Security', title: 'Open Forensic Risk Audit', keys: 'xmp js score findings', kbd: '', run: () => { R() && R().toggleLeftTab('audit'); P() && P().refreshAudit(); } },
      { id: 'sec.pii', cat: 'Security', title: 'Scan Document for PII', keys: 'ssn email card api key jwt iban', kbd: '', run: requireDoc(() => P() && P().runPiiScan()) },
      { id: 'sec.redact', cat: 'Security', title: 'Burn-In PII Redactions Panel', keys: 'permanent sanitize blackout', kbd: '', run: () => P() && P().focusSection('protect', 'pii') },
      { id: 'sec.scrub', cat: 'Security', title: 'Paranoid Forensic Scrub', keys: 'strip metadata xmp js history embedded', kbd: '', run: requireDoc(() => P() && P().runParanoidScrub()) },
      { id: 'sec.encrypt', cat: 'Security', title: 'AES-256 Encrypt / Decrypt', keys: 'password lock permissions', kbd: '', run: () => P() && P().focusSection('protect', 'encrypt') },
      { id: 'sec.metadata', cat: 'Security', title: 'Edit PDF Metadata', keys: 'title author subject keywords', kbd: '', run: () => P() && P().focusSection('protect', 'metadata') },

      // Data & Outline
      { id: 'data.toc', cat: 'Data', title: 'Auto-Synthesize Table of Contents', keys: 'outline bookmarks headings', kbd: '', run: requireDoc(() => P() && P().runAutoToc()) },
      { id: 'data.tablesCsv', cat: 'Data', title: 'Extract Tables & Download CSV', keys: 'spreadsheet tsv markdown', kbd: '', run: requireDoc(() => P() && P().extractTablesCsv()) },
      { id: 'data.images', cat: 'Data', title: 'View Images Inventory', keys: 'raster dpi compression', kbd: '', run: () => P() && P().focusSection('data', 'images') },
      { id: 'data.fonts', cat: 'Data', title: 'View Fonts Inventory', keys: 'embedded subset encoding', kbd: '', run: () => P() && P().focusSection('data', 'fonts') },
      { id: 'data.attachments', cat: 'Data', title: 'Manage Embedded Attachments', keys: 'files portfolio add download', kbd: '', run: () => P() && P().focusSection('data', 'attachments') },
      { id: 'data.forms', cat: 'Data', title: 'Inspect & Fill AcroForms', keys: 'fields flatten submit', kbd: '', run: () => P() && P().focusSection('data', 'forms') },

      // Optimize
      { id: 'opt.modal', cat: 'Optimize', title: 'Open Turbo Compress PDF Studio', keys: 'shrink reduce size fast multi-core', kbd: '', run: requireDoc(() => P() && P().openCompressModal && P().openCompressModal()) },
      { id: 'opt.ocr', cat: 'Optimize', title: 'Open OCR Studio (Scan to Searchable PDF)', keys: 'ocr scan tesseract text layer recognize', kbd: '', run: requireDoc(() => P() && P().openOcrModal && P().openOcrModal()) },
      { id: 'opt.turbo', cat: 'Optimize', title: 'Turbo Compress PDF (Multi-Core Pure Rust)', keys: 'fastest lossless dedupe shrink size', kbd: '', run: requireDoc(() => P() && P().runCompress('turbo', { dedupe: true })) },
      { id: 'opt.lossless', cat: 'Optimize', title: 'Compress PDF (Lossless)', keys: 'shrink streams flate', kbd: '', run: requireDoc(() => P() && P().runCompress('lossless')) },
      { id: 'opt.ebook', cat: 'Optimize', title: 'Compress PDF (Ebook 150 DPI)', keys: 'shrink size reduce', kbd: '', run: requireDoc(() => P() && P().runCompress('ebook')) },
      { id: 'opt.linearize', cat: 'Optimize', title: 'Linearize (Fast Web View)', keys: 'stream optimize web', kbd: '', run: requireDoc(() => P() && P().runLinearize()) },
      { id: 'opt.repair', cat: 'Optimize', title: 'Repair XRef Table', keys: 'fix corrupt recover', kbd: '', run: requireDoc(() => P() && P().runRepair()) },
      { id: 'opt.pdfa', cat: 'Optimize', title: 'Convert to PDF/A-2b', keys: 'archive iso long-term', kbd: '', run: requireDoc(() => P() && P().runPdfa()) },

      // Developer
      { id: 'dev.xray', cat: 'Developer', title: 'Open X-Ray Object Explorer', keys: 'xref dictionary streams inspector', kbd: '', run: () => { R() && R().toggleRightTab('xray'); window.RustyXray && window.RustyXray.refresh(); } },
      { id: 'dev.qpdfJson', cat: 'Developer', title: 'Inspect qpdf JSON Structure', keys: 'raw tree debug', kbd: '', run: requireDoc(() => window.RustyXray && window.RustyXray.openQpdfJson && window.RustyXray.openQpdfJson()) },
      { id: 'dev.sizeXray', cat: 'Developer', title: 'Open Size Bloat X-Ray', keys: 'bytes chart audit', kbd: '', run: () => R() && R().toggleLeftTab('audit') },

      // Flow
      { id: 'flow.courtroom', cat: 'Flow', title: 'Run Flow: Courtroom Prep', keys: 'macro scrub bates linearize', kbd: '', run: requireDoc(() => P() && P().runFlowPreset('courtroom')) },
      { id: 'flow.paranoid', cat: 'Flow', title: 'Run Flow: Paranoid Share', keys: 'macro scrub flatten compress', kbd: '', run: requireDoc(() => P() && P().runFlowPreset('paranoid')) },
      { id: 'flow.print', cat: 'Flow', title: 'Run Flow: Print Booklet Prep', keys: 'macro blanks crop ink saver', kbd: '', run: requireDoc(() => P() && P().runFlowPreset('print')) },
      { id: 'flow.archive', cat: 'Flow', title: 'Run Flow: Archive Clean', keys: 'macro blanks toc lossless linearize', kbd: '', run: requireDoc(() => P() && P().runFlowPreset('archive')) },
    ].concat(local.extraCommands);
  }

  // Fuzzy match returning { score, indices } or null
  function fuzzyMatch(query, target) {
    if (!query) return { score: 1, indices: [] };
    const q = query.toLowerCase();
    const t = target.toLowerCase();
    const exactIdx = t.indexOf(q);
    if (exactIdx !== -1) {
      const indices = [];
      for (let i = 0; i < q.length; i++) indices.push(exactIdx + i);
      const bonus = exactIdx === 0 ? 120 : (t[exactIdx - 1] === ' ' || t[exactIdx - 1] === ':' ? 80 : 40);
      return { score: bonus - exactIdx * 0.2, indices };
    }
    let qi = 0;
    let score = 0;
    let prev = -2;
    const indices = [];
    for (let ti = 0; ti < t.length && qi < q.length; ti++) {
      if (t[ti] === q[qi]) {
        indices.push(ti);
        score += (ti === prev + 1 ? 15 : 6);
        if (ti === 0 || t[ti - 1] === ' ') score += 10;
        prev = ti;
        qi++;
      }
    }
    if (qi !== q.length) return null;
    return { score: score - (t.length - q.length) * 0.05, indices };
  }

  function renderHighlighted(text, indices) {
    const frag = document.createDocumentFragment();
    if (!indices || !indices.length) {
      frag.appendChild(document.createTextNode(text));
      return frag;
    }
    const set = new Set(indices);
    let buf = '';
    let inMark = false;
    const flush = () => {
      if (!buf) return;
      if (inMark) frag.appendChild(el('mark', null, buf));
      else frag.appendChild(document.createTextNode(buf));
      buf = '';
    };
    for (let i = 0; i < text.length; i++) {
      const m = set.has(i);
      if (m !== inMark) { flush(); inMark = m; }
      buf += text[i];
    }
    flush();
    return frag;
  }

  function filterCommands(query) {
    const q = (query || '').trim();
    const all = baseCommands();
    if (!q) return all.map((cmd) => ({ cmd, score: 0, indices: [] }));
    const scored = [];
    for (const cmd of all) {
      const titleHit = fuzzyMatch(q, cmd.title);
      const catHit = fuzzyMatch(q, cmd.cat);
      const keyHit = fuzzyMatch(q, cmd.keys || '');
      let best = null;
      if (titleHit) best = { score: titleHit.score + 50, indices: titleHit.indices };
      if (catHit && (!best || catHit.score + 20 > best.score)) {
        best = { score: catHit.score + 20, indices: titleHit ? titleHit.indices : [] };
      }
      if (keyHit && (!best || keyHit.score > best.score)) {
        best = { score: keyHit.score, indices: titleHit ? titleHit.indices : [] };
      }
      if (best) scored.push({ cmd, ...best });
    }
    scored.sort((a, b) => b.score - a.score);
    return scored;
  }

  function renderList() {
    if (!local.listEl) return;
    clear(local.listEl);
    local.filtered = filterCommands(local.query);
    if (local.activeIdx >= local.filtered.length) local.activeIdx = 0;
    if (local.activeIdx < 0) local.activeIdx = 0;
    if (local.countEl) local.countEl.textContent = `${local.filtered.length} cmd${local.filtered.length === 1 ? '' : 's'}`;

    if (!local.filtered.length) {
      local.listEl.appendChild(el('div', { class: 'rp-empty', style: 'margin:10px' }, 'No matching commands'));
      return;
    }

    local.filtered.forEach((entry, idx) => {
      const { cmd, indices } = entry;
      const row = el('div', {
        class: `rp-pal-item${idx === local.activeIdx ? ' is-active' : ''}`,
        role: 'option',
        'aria-selected': idx === local.activeIdx ? 'true' : 'false',
        onmouseenter: () => {
          local.activeIdx = idx;
          local.listEl.querySelectorAll('.rp-pal-item').forEach((n, i) => {
            n.classList.toggle('is-active', i === idx);
            n.setAttribute('aria-selected', i === idx ? 'true' : 'false');
          });
        },
        onclick: () => runEntry(entry),
      },
        el('div', { style: 'display:flex;align-items:center;gap:8px;min-width:0;flex:1' },
          el('span', { class: 'badge', style: 'font-size:9px;min-width:66px;justify-content:center' }, cmd.cat),
          el('span', { style: 'overflow:hidden;text-overflow:ellipsis;white-space:nowrap' }, renderHighlighted(cmd.title, indices))
        ),
        cmd.kbd ? el('kbd', { class: 'rp-kbd' }, cmd.kbd) : null
      );
      local.listEl.appendChild(row);
    });

    const active = local.listEl.querySelector('.rp-pal-item.is-active');
    if (active && typeof active.scrollIntoView === 'function') {
      active.scrollIntoView({ block: 'nearest' });
    }
  }

  function runEntry(entry) {
    if (!entry || !entry.cmd) return;
    close();
    try {
      entry.cmd.run();
    } catch (err) {
      toast(`Command failed: ${err.message}`, 'err');
    }
  }

  function buildPaletteModal() {
    const dlg = document.getElementById('modal-palette');
    if (!dlg) return;
    clear(dlg);
    dlg.classList.add('dialog-box');

    local.inputEl = el('input', {
      class: 'input',
      type: 'text',
      placeholder: 'Type a command (e.g. bates, scrub, booklet, xray, dark)...',
      autocomplete: 'off',
      spellcheck: 'false',
      style: 'width:100%;font-size:13px;padding:10px 12px;border:0;border-bottom:1px solid var(--border,rgba(128,128,120,.22))',
      oninput: (e) => {
        local.query = e.target.value;
        local.activeIdx = 0;
        renderList();
      },
      onkeydown: (e) => {
        if (e.key === 'ArrowDown') {
          e.preventDefault();
          if (local.filtered.length) {
            local.activeIdx = (local.activeIdx + 1) % local.filtered.length;
            renderList();
          }
        } else if (e.key === 'ArrowUp') {
          e.preventDefault();
          if (local.filtered.length) {
            local.activeIdx = (local.activeIdx - 1 + local.filtered.length) % local.filtered.length;
            renderList();
          }
        } else if (e.key === 'Home') {
          e.preventDefault();
          local.activeIdx = 0;
          renderList();
        } else if (e.key === 'End') {
          e.preventDefault();
          local.activeIdx = Math.max(0, local.filtered.length - 1);
          renderList();
        } else if (e.key === 'Enter') {
          e.preventDefault();
          runEntry(local.filtered[local.activeIdx]);
        } else if (e.key === 'Escape') {
          e.preventDefault();
          close();
        }
      },
    });

    local.countEl = el('span', { class: 'rp-mono', style: 'font-size:10px;color:var(--ink-2,#787872)' }, '');
    local.listEl = el('div', {
      class: 'palette-list',
      role: 'listbox',
      style: 'max-height:380px;overflow-y:auto',
    });

    dlg.appendChild(el('div', { style: 'width:100%;max-width:100%;min-width:0;box-sizing:border-box;display:flex;flex-direction:column' },
      el('div', { class: 'rp-between', style: 'padding:8px 12px;border-bottom:1px solid var(--border,rgba(128,128,120,.2))' },
        el('span', { class: 'rp-label', style: 'color:var(--accent,#D94E28)' }, 'Command Palette'),
        el('div', { class: 'rp-row' },
          local.countEl,
          el('button', { class: 'btn btn-ghost rp-btn-xs', onclick: close }, 'ESC')
        )
      ),
      local.inputEl,
      local.listEl,
      el('div', { class: 'rp-between', style: 'padding:6px 12px;border-top:1px solid var(--border,rgba(128,128,120,.18));font-size:10px;color:var(--ink-2,#787872)' },
        el('span', null, 'Up / Down navigate · Enter execute'),
        el('button', { class: 'btn btn-ghost rp-btn-xs', onclick: () => { close(); openShortcuts(); } }, 'Shortcuts (?)')
      )
    ));

    dlg.addEventListener('click', (e) => {
      if (e.target === dlg) close();
    });
  }

  function buildShortcutsModal() {
    const dlg = document.getElementById('modal-shortcuts');
    if (!dlg) return;
    clear(dlg);
    dlg.classList.add('dialog-box');

    const groups = [
      {
        title: 'Navigation & View',
        items: [
          ['J / K or Arrow', 'Next / Previous page'],
          ['0', 'Zoom Fit Page'],
          ['W', 'Zoom Fit Width'],
          ['1', 'Zoom 100%'],
          ['+ / -', 'Zoom In / Out'],
          ['[ / ]', 'Rotate page -90° / +90°'],
        ],
      },
      {
        title: 'Canvas Tools',
        items: [
          ['V', 'Select / Text'],
          ['H', 'Highlight region'],
          ['R', 'Redaction box'],
          ['T', 'Text overlay'],
          ['N', 'Sticky note'],
          ['I', 'Freehand ink'],
        ],
      },
      {
        title: 'Commands & History',
        items: [
          ['Ctrl+K / Cmd+K', 'Open Command Palette'],
          ['Ctrl+Z', 'Undo snapshot'],
          ['Ctrl+Shift+Z', 'Redo snapshot'],
          ['Ctrl+F', 'Find & Replace'],
          ['Ctrl+S', 'Save PDF'],
          ['?', 'Keyboard Shortcuts'],
        ],
      },
      {
        title: 'Page Thumbnails',
        items: [
          ['Click', 'Jump to page'],
          ['Ctrl/Cmd + Click', 'Toggle multi-select'],
          ['Shift + Click', 'Select range'],
          ['Drag & Drop', 'Reorder pages'],
          ['Double-click TOC', 'Rename bookmark'],
          ['Esc', 'Close active dialog'],
        ],
      },
    ];

    dlg.appendChild(el('div', { style: 'min-width:min(560px,90vw);max-width:640px;padding:16px' },
      el('div', { class: 'rp-between', style: 'padding-bottom:10px;border-bottom:1px solid var(--border,rgba(128,128,120,.2));margin-bottom:12px' },
        el('div', { class: 'section-title', style: 'margin:0' }, 'Keyboard Shortcuts'),
        el('button', { class: 'btn btn-ghost rp-btn-xs', onclick: closeShortcuts }, 'Close')
      ),
      el('div', { class: 'rp-shortcut-grid' },
        groups.map((g) => el('div', null,
          el('div', { class: 'rp-label', style: 'color:var(--accent,#D94E28);margin-bottom:6px' }, g.title),
          g.items.map(([k, desc]) => el('div', { class: 'kv-row', style: 'padding:4px 0;border-bottom:1px solid var(--border,rgba(128,128,120,.12))' },
            el('span', { style: 'font-size:11px' }, desc),
            el('kbd', { class: 'rp-kbd' }, k)
          ))
        ))
      )
    ));

    dlg.addEventListener('click', (e) => {
      if (e.target === dlg) closeShortcuts();
    });
  }

  function open() {
    if (!local.initialized) init();
    const dlg = document.getElementById('modal-palette');
    if (!dlg) return;
    local.query = '';
    local.activeIdx = 0;
    if (local.inputEl) local.inputEl.value = '';
    renderList();
    if (!dlg.open) {
      if (R() && typeof R().openModal === 'function') R().openModal('modal-palette');
      else dlg.showModal();
    }
    setTimeout(() => { if (local.inputEl) local.inputEl.focus(); }, 0);
  }

  function close() {
    const dlg = document.getElementById('modal-palette');
    if (!dlg || !dlg.open) return;
    if (R() && typeof R().closeModal === 'function') R().closeModal('modal-palette');
    else dlg.close();
  }

  function openShortcuts() {
    if (!local.initialized) init();
    const dlg = document.getElementById('modal-shortcuts');
    if (!dlg || dlg.open) return;
    if (R() && typeof R().openModal === 'function') R().openModal('modal-shortcuts');
    else dlg.showModal();
  }

  function closeShortcuts() {
    const dlg = document.getElementById('modal-shortcuts');
    if (!dlg || !dlg.open) return;
    if (R() && typeof R().closeModal === 'function') R().closeModal('modal-shortcuts');
    else dlg.close();
  }

  function register(cmd) {
    if (cmd && cmd.title && typeof cmd.run === 'function') {
      local.extraCommands.push({
        id: cmd.id || `custom.${local.extraCommands.length}`,
        cat: cmd.cat || 'Custom',
        title: cmd.title,
        keys: cmd.keys || '',
        kbd: cmd.kbd || '',
        run: cmd.run,
      });
    }
  }

  function init() {
    if (local.initialized) return;
    local.initialized = true;
    buildPaletteModal();
    buildShortcutsModal();

    document.addEventListener('keydown', (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        if (!e.defaultPrevented) {
          e.preventDefault();
          const dlg = document.getElementById('modal-palette');
          if (dlg && dlg.open) close(); else open();
        }
        return;
      }
      if (e.key === '?' && !e.ctrlKey && !e.metaKey && !e.altKey) {
        const tag = (document.activeElement && document.activeElement.tagName) || '';
        if (['INPUT', 'TEXTAREA', 'SELECT'].includes(tag)) return;
        if (!e.defaultPrevented) {
          e.preventDefault();
          openShortcuts();
        }
      }
    });
  }

  function onReady(fn) {
    if (document.readyState !== 'loading') fn();
    else document.addEventListener('DOMContentLoaded', fn, { once: true });
  }

  window.RustyPalette = { init, open, close, openShortcuts, closeShortcuts, register };
  onReady(init);
})();
