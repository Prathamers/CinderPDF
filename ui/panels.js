/* SPDX-License-Identifier: AGPL-3.0-only
 * Copyright (c) 2026 Prathamers / CinderPDF Contributors
 * This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF
 */

/* codename:rusty pdf — Studio Panels (ui/panels.js)
 * Owns: #left-pages, #left-outline, #left-audit,
 *       #right-edit, #right-page, #right-data, #right-protect, #right-flow
 * Strictly XSS-safe DOM construction (never uses innerHTML).
 */
(() => {
  'use strict';

  const SVG_NS = 'http://www.w3.org/2000/svg';

  const ICONS = {
    rotL: 'M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5',
    rotR: 'M21 12a9 9 0 1 1-3-6.7L21 8M21 3v5h-5',
    dup: 'M9 9h10v10H9zM5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1',
    trash: 'M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14',
    download: 'M12 3v12m0 0-4-4m4 4 4-4M4 19h16',
    plus: 'M12 5v14M5 12h14',
    up: 'M12 19V5m0 0-6 6m6-6 6 6',
    down: 'M12 5v14m0 0 6-6m-6 6-6-6',
    left: 'M19 12H5m0 0 6 6m-6-6 6-6',
    right: 'M5 12h14m0 0-6-6m6 6-6 6',
    edit: 'M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z',
    copy: 'M8 8h11v11H8zM5 16H4V4h12v1',
    close: 'M18 6 6 18M6 6l12 12',
    refresh: 'M21 12a9 9 0 1 1-2.64-6.36L21 8M21 3v5h-5',
    search: 'M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16Zm10 2-4.35-4.35',
    play: 'M6 4l14 8-14 8V4z',
    upload: 'M12 16V4m0 0-4 4m4-4 4 4M4 20h16',
    link: 'M10 13a5 5 0 0 0 7.07 0l2.83-2.83a5 5 0 0 0-7.07-7.07L11.5 4.4M14 11a5 5 0 0 0-7.07 0L4.1 13.83a5 5 0 0 0 7.07 7.07l1.33-1.33',
    shield: 'M12 3l8 3v6c0 5-3.5 8.5-8 9-4.5-.5-8-4-8-9V6l8-3z',
    check: 'M20 6 9 17l-5-5',
  };

  const FLOW_PRESETS = {
    courtroom: {
      label: 'Courtroom Prep',
      steps: [
        { op: 'scrub', params: { metadata: true, xmp: true, actions: true, embedded: false, annotations: false, history: true } },
        { op: 'bates', params: { prefix: 'EX-', suffix: '', start: 1, digits: 5, position: 'bottom-right', pages: 'all' } },
        { op: 'linearize', params: {} },
      ],
    },
    paranoid: {
      label: 'Paranoid Share',
      steps: [
        { op: 'scrub', params: { metadata: true, xmp: true, actions: true, embedded: true, annotations: true, history: true } },
        { op: 'flatten', params: {} },
        { op: 'compress', params: { preset: 'ebook' } },
        { op: 'linearize', params: {} },
      ],
    },
    print: {
      label: 'Print Booklet Prep',
      steps: [
        { op: 'remove_blanks', params: { threshold: 0.992 } },
        { op: 'auto_crop', params: { marginPt: 18, pages: 'all' } },
        { op: 'ink_saver', params: {} },
        { op: 'linearize', params: {} },
      ],
    },
    archive: {
      label: 'Archive Clean',
      steps: [
        { op: 'remove_blanks', params: { threshold: 0.992 } },
        { op: 'scrub', params: { metadata: false, xmp: false, actions: true, embedded: false, annotations: false, history: true } },
        { op: 'auto_toc', params: {} },
        { op: 'compress', params: { preset: 'lossless' } },
        { op: 'linearize', params: {} },
      ],
    },
  };

  const PIPELINE_OPS = [
    { op: 'scrub', label: 'Forensic Scrub', defaults: { metadata: true, xmp: true, actions: true, embedded: true, annotations: false, history: true } },
    { op: 'auto_crop', label: 'Auto-Crop Margins', defaults: { marginPt: 18, pages: 'all' } },
    { op: 'bates', label: 'Bates Numbering', defaults: { prefix: 'EX-', suffix: '', start: 1, digits: 5, position: 'bottom-right', pages: 'all' } },
    { op: 'watermark', label: 'Watermark', defaults: { text: 'CONFIDENTIAL', tiled: true, angle: -35, opacity: 0.14, pages: 'all' } },
    { op: 'rotate', label: 'Rotate Pages', defaults: { degrees: 90, pages: 'all' } },
    { op: 'reverse', label: 'Reverse Order', defaults: {} },
    { op: 'compress', label: 'Compress', defaults: { preset: 'ebook' } },
    { op: 'linearize', label: 'Linearize (Fast Web)', defaults: {} },
    { op: 'ink_saver', label: 'Ink-Saver Mode', defaults: {} },
    { op: 'remove_blanks', label: 'Remove Blank Pages', defaults: { threshold: 0.992 } },
    { op: 'auto_toc', label: 'Auto-Synthesize TOC', defaults: {} },
    { op: 'flatten', label: 'Flatten Forms/Annots', defaults: {} },
  ];

  const PII_KINDS = [
    { key: 'email', label: 'Email' },
    { key: 'phone', label: 'Phone' },
    { key: 'ssn', label: 'SSN' },
    { key: 'card', label: 'Card (Luhn)' },
    { key: 'ipv4', label: 'IPv4' },
    { key: 'apikey', label: 'API Key' },
    { key: 'jwt', label: 'JWT' },
    { key: 'iban', label: 'IBAN' },
    { key: 'date', label: 'Date' },
  ];

  // ── Internal State ──────────────────────────────────────────────────────────
  const local = {
    initialized: false,
    docKey: null,
    lastThumbClick: null,
    dragPage: null,
    // caches per docKey
    audit: null,
    sizeXray: null,
    tables: null,
    images: null,
    links: null,
    fonts: null,
    attachments: null,
    forms: null,
    prepress: null,
    blanks: null,
    // edit states
    searchQuery: '',
    searchCase: false,
    searchIndex: 0,
    replaceFeedback: null,
    watermark: { text: 'DO NOT DISTRIBUTE', pages: 'all', tiled: true, angle: -35, fontSize: 38, opacity: 0.16, color: '#D94E28' },
    bates: { prefix: 'EX-', suffix: '', start: 1, digits: 5, position: 'bottom-right', fontSize: 9, color: '#444440', pages: 'all' },
    hf: { headerLeft: '', headerCenter: '', headerRight: '', footerLeft: '{file}', footerCenter: '', footerRight: 'Page {page} of {total}', fontSize: 9, color: '#555550', margin: 24, pages: 'all' },
    hfLastField: 'footerCenter',
    // page state
    pageSpec: 'all',
    insertTemplate: 'lined',
    insertSize: 'letter',
    insertCount: 1,
    insertWhere: 'current',
    mergePos: 'interleave_rev',
    mergeFile: null,
    cropMargin: 18,
    cropManual: { top: 24, right: 24, bottom: 24, left: 24 },
    resizeTarget: 'a4',
    nupGrid: '2x2',
    nupSize: 'letter',
    nupMargin: 16,
    bookletSize: 'letter',
    blankThreshold: 0.992,
    // outline state
    outlineDirty: false,
    outlineEditingIdx: -1,
    // data state
    tableScope: '0',
    formDraft: {},
    // protect state
    piiKinds: new Set(['email', 'phone', 'ssn', 'card', 'ipv4', 'apikey', 'jwt', 'iban']),
    piiCustomRegex: '',
    piiLabel: '',
    piiSelected: new Set(),
    scrubOpts: { metadata: true, xmp: true, actions: true, embedded: true, annotations: false, history: true },
    scrubResult: null,
    compressPreset: 'ebook',
    compressResult: null,
    // flow state
    flowLabel: 'Courtroom Prep',
    flowSteps: JSON.parse(JSON.stringify(FLOW_PRESETS.courtroom.steps)),
    flowLog: null,
    flowCli: '',
    busy: {},
  };

  // ── Safe DOM & Utility Helpers ──────────────────────────────────────────────
  function R() {
    return window.Rusty || null;
  }

  function state() {
    const r = R();
    return (r && r.state) || { doc: null, history: null, page: 1, selectedPages: new Set(), pendingOverlays: [], piiMatches: [], searchMatches: [], outline: [] };
  }

  function getSelectedSet() {
    const s = state();
    if (s.selectedPages instanceof Set) return s.selectedPages;
    const set = new Set(Array.isArray(s.selectedPages) ? s.selectedPages : []);
    s.selectedPages = set;
    return set;
  }

  function el(tag, attrs, ...children) {
    const node = document.createElement(tag);
    if (attrs) {
      for (const [k, v] of Object.entries(attrs)) {
        if (v === null || v === undefined || v === false) continue;
        if (k === 'class' || k === 'className') {
          node.className = v;
        } else if (k === 'style') {
          if (typeof v === 'string') node.style.cssText = v;
          else if (typeof v === 'object') {
            for (const [sk, sv] of Object.entries(v)) {
              if (sv === null || sv === undefined) continue;
              if (sk.startsWith('--')) node.style.setProperty(sk, String(sv));
              else node.style[sk] = String(sv);
            }
          }
        } else if (k === 'dataset' && typeof v === 'object') {
          for (const [dk, dv] of Object.entries(v)) {
            if (dv !== null && dv !== undefined) node.dataset[dk] = String(dv);
          }
        } else if (k.startsWith('on') && typeof v === 'function') {
          node.addEventListener(k.slice(2).toLowerCase(), v);
        } else if (k === 'checked' || k === 'disabled' || k === 'selected' || k === 'multiple' || k === 'readOnly' || k === 'required') {
          node[k] = Boolean(v);
        } else if (k === 'value') {
          node.setAttribute('value', String(v));
          node._pendingValue = String(v);
        } else if (k === 'draggable') {
          node.setAttribute('draggable', v ? 'true' : 'false');
        } else {
          node.setAttribute(k, v === true ? '' : String(v));
        }
      }
    }
    appendChildren(node, children);
    if (Object.prototype.hasOwnProperty.call(node, '_pendingValue')) {
      node.value = node._pendingValue;
      delete node._pendingValue;
    }
    return node;
  }

  function appendChildren(parent, list) {
    for (const child of list) {
      if (child === null || child === undefined || child === false) continue;
      if (Array.isArray(child)) appendChildren(parent, child);
      else if (child instanceof Node) parent.appendChild(child);
      else parent.appendChild(document.createTextNode(String(child)));
    }
  }

  function svgEl(tag, attrs, ...children) {
    const node = document.createElementNS(SVG_NS, tag);
    if (attrs) {
      for (const [k, v] of Object.entries(attrs)) {
        if (v === null || v === undefined || v === false) continue;
        node.setAttribute(k, String(v));
      }
    }
    appendChildren(node, children);
    return node;
  }

  function icon(name, size = 14) {
    const d = ICONS[name] || '';
    return svgEl('svg', {
      width: size,
      height: size,
      viewBox: '0 0 24 24',
      fill: 'none',
      stroke: 'currentColor',
      'stroke-width': 1.65,
      'stroke-linecap': 'round',
      'stroke-linejoin': 'round',
      'aria-hidden': 'true',
      class: 'rp-icon',
    }, svgEl('path', { d }));
  }

  function clear(node) {
    if (!node) return;
    while (node.firstChild) node.removeChild(node.firstChild);
  }

  function fmtBytes(n) {
    const r = R();
    if (r && typeof r.fmtBytes === 'function') return r.fmtBytes(n);
    const num = Number(n) || 0;
    if (num < 1024) return `${num} B`;
    if (num < 1024 * 1024) return `${(num / 1024).toFixed(1)} KB`;
    return `${(num / (1024 * 1024)).toFixed(2)} MB`;
  }

  function toast(msg, kind = 'info') {
    const r = R();
    if (r && typeof r.toast === 'function') r.toast(msg, kind);
  }

  function assetUrl(path) {
    const r = R();
    if (r && typeof r.assetUrl === 'function') {
      const u = r.assetUrl(path);
      if ((u.match(/\?/g) || []).length <= 1) return u;
    }
    const token = state().token || window.__RUSTY_TOKEN__ || '';
    const sep = path.includes('?') ? '&' : '?';
    return token ? `${path}${sep}t=${encodeURIComponent(token)}` : path;
  }

  async function api(path, opts = {}) {
    const r = R();
    if (!r || typeof r.api !== 'function') throw new Error('API client unavailable');
    const options = { ...opts };
    if (typeof options.body === 'string') {
      const headers = new Headers(options.headers || {});
      if (!headers.has('Content-Type')) headers.set('Content-Type', 'application/json');
      options.headers = headers;
    }
    return r.api(path, options);
  }

  async function apiRaw(path, opts = {}) {
    const r = R();
    if (!r || typeof r.apiRaw !== 'function') {
      const token = state().token || window.__RUSTY_TOKEN__ || '';
      const headers = new Headers(opts.headers || {});
      if (token) headers.set('X-Rusty-Token', token);
      return fetch(path, { ...opts, headers });
    }
    return r.apiRaw(path, opts);
  }

  function applyDoc(res, msg) {
    const r = R();
    if (r && typeof r.applyDocUpdate === 'function') {
      r.applyDocUpdate(res, msg);
    } else if (res && res.doc) {
      state().doc = res.doc;
      if (res.history) state().history = res.history;
      onDocChanged();
      if (msg) toast(msg, 'ok');
    }
  }

  function docKeyOf(doc) {
    if (!doc) return null;
    return `${doc.shortHash || doc.sha256 || doc.name}:${doc.pageCount || 0}:${doc.size || 0}`;
  }

  function safeUrl(raw) {
    if (!raw || typeof raw !== 'string') return null;
    const trimmed = raw.trim();
    if (/^(https?:|mailto:)/i.test(trimmed)) return trimmed;
    return null;
  }

  async function copyText(text, label = 'Copied') {
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(text);
      } else {
        const ta = el('textarea', { style: 'position:fixed;left:-9999px;top:0' }, text);
        document.body.appendChild(ta);
        ta.select();
        document.execCommand('copy');
        document.body.removeChild(ta);
      }
      toast(label, 'ok');
    } catch {
      toast('Clipboard unavailable', 'warn');
    }
  }

  function downloadBlob(blob, filename) {
    const url = URL.createObjectURL(blob);
    const a = el('a', { href: url, download: filename, style: 'display:none' });
    document.body.appendChild(a);
    a.click();
    setTimeout(() => {
      URL.revokeObjectURL(url);
      if (a.parentNode) a.parentNode.removeChild(a);
    }, 1500);
  }

  function baseName(name) {
    if (!name) return 'document';
    return name.replace(/\.pdf$/i, '');
  }

  function buildRangeFromSet(set) {
    const nums = Array.from(set).filter((n) => Number.isFinite(n) && n >= 1).sort((a, b) => a - b);
    if (!nums.length) return '';
    const parts = [];
    let s = nums[0];
    let p = nums[0];
    for (let i = 1; i <= nums.length; i++) {
      if (nums[i] === p + 1) { p = nums[i]; continue; }
      parts.push(s === p ? String(s) : `${s}-${p}`);
      s = p = nums[i];
    }
    return parts.join(',');
  }

  function outlineToMarkdown(items) {
    if (!Array.isArray(items) || !items.length) return '';
    return items.map((it) => {
      const lvl = Math.max(0, Math.min(5, Number(it.level) || 0));
      const indent = '  '.repeat(lvl);
      return `${indent}- [${it.title || 'Untitled'}](#page-${it.page || 1}) (p. ${it.page || 1})`;
    }).join('\n');
  }

  function previewBates(b) {
    const digits = Math.max(1, Math.min(10, Number(b.digits) || 5));
    const num = String(Math.max(0, Number(b.start) || 1)).padStart(digits, '0');
    return `${b.prefix || ''}${num}${b.suffix || ''}`;
  }

  function buildCliPreview(steps) {
    const docName = (state().doc && state().doc.name) || 'input.pdf';
    const flags = (steps || []).map((st) => {
      const p = st.params || {};
      switch (st.op) {
        case 'scrub': return '--scrub';
        case 'auto_crop': return `--auto-crop=${p.marginPt ?? 18}`;
        case 'bates': return `--bates="${p.prefix || 'EX-'}" --bates-pos=${p.position || 'bottom-right'}`;
        case 'watermark': return `--watermark="${(p.text || 'CONFIDENTIAL').replace(/"/g, '\\"')}"`;
        case 'rotate': return `--rotate=${p.degrees ?? 90}`;
        case 'reverse': return '--reverse';
        case 'compress': return `--compress=${p.preset || 'ebook'}`;
        case 'linearize': return '--linearize';
        case 'ink_saver': return '--ink-saver';
        case 'remove_blanks': return `--remove-blanks=${p.threshold ?? 0.992}`;
        case 'auto_toc': return '--auto-toc';
        case 'flatten': return '--flatten';
        default: return `--${st.op}`;
      }
    });
    return `rusty-pdf flow "${docName}" ${flags.join(' ')} -o "${baseName(docName)}.out.pdf"`;
  }

  function emptyState(title, detail) {
    return el('div', { class: 'rp-empty' },
      el('div', { class: 'rp-empty-title' }, title),
      detail ? el('div', { class: 'rp-empty-sub' }, detail) : null
    );
  }

  function fieldRow(label, control, extraClass = '') {
    return el('label', { class: `rp-field ${extraClass}`.trim() },
      el('span', { class: 'rp-label' }, label),
      control
    );
  }

  // ── Scoped Minimal Helper CSS (does not fight styles.css) ───────────────────
  function injectStyles() {
    if (document.getElementById('rusty-ext-styles')) return;
    const css = `
.rp-icon{display:inline-block;flex-shrink:0;vertical-align:middle}
.rp-mono{font-family:var(--font-mono,"JetBrains Mono",ui-monospace,monospace);font-variant-numeric:tabular-nums}
.rp-row{display:flex;align-items:center;gap:6px}
.rp-row-wrap{display:flex;align-items:center;gap:5px;flex-wrap:wrap}
.rp-between{display:flex;align-items:center;justify-content:space-between;gap:6px}
.rp-grid-2{display:grid;grid-template-columns:1fr 1fr;gap:6px}
.rp-grid-3{display:grid;grid-template-columns:repeat(3,1fr);gap:5px}
.rp-stack{display:flex;flex-direction:column;gap:6px}
.rp-field{display:flex;flex-direction:column;gap:3px;min-width:0}
.rp-label{font-size:10px;text-transform:uppercase;letter-spacing:.06em;color:var(--ink-2,#787872);font-weight:500}
.rp-note{font-size:11px;line-height:1.4;color:var(--ink-2,#787872)}
.rp-empty{padding:20px 12px;border:1px dashed var(--border,rgba(128,128,120,.25));text-align:center;margin:8px 0}
.rp-empty-title{font-size:12px;font-weight:600;margin-bottom:3px}
.rp-empty-sub{font-size:11px;color:var(--ink-2,#787872);line-height:1.4}
.rp-toolbar{display:flex;align-items:center;justify-content:space-between;gap:4px;padding:6px 0 8px;border-bottom:1px solid var(--border,rgba(128,128,120,.2));margin-bottom:8px;flex-wrap:wrap}
.rp-batch{display:flex;flex-direction:column;gap:5px;padding:7px;border:1px solid var(--accent,#D94E28);background:var(--accent-soft,rgba(217,78,40,.08));margin-bottom:8px}
.rp-thumb-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(104px,1fr));gap:8px;padding-bottom:12px}
.rp-thumb{position:relative;cursor:grab;user-select:none;transition:border-color .12s,transform .12s}
.rp-thumb:active{cursor:grabbing}
.rp-thumb.is-active{border-color:var(--accent,#D94E28)!important;box-shadow:0 0 0 1px var(--accent,#D94E28)}
.rp-thumb.is-selected{border-color:var(--accent,#D94E28)!important;background:var(--accent-soft,rgba(217,78,40,.08))}
.rp-thumb.is-drop-before{box-shadow:-3px 0 0 0 var(--accent,#D94E28)}
.rp-thumb.is-drop-after{box-shadow:3px 0 0 0 var(--accent,#D94E28)}
.rp-thumb img{display:block;width:100%;height:auto;background:#fff;pointer-events:none}
.rp-thumb-meta{display:flex;align-items:center;justify-content:space-between;gap:4px;padding:4px 5px;font-family:var(--font-mono,"JetBrains Mono",ui-monospace,monospace);font-size:10px;font-variant-numeric:tabular-nums;border-top:1px solid var(--border,rgba(128,128,120,.18))}
.rp-thumb-actions{position:absolute;top:4px;right:4px;display:flex;gap:2px;opacity:0;transition:opacity .12s;background:rgba(16,16,15,.84);padding:2px;border:1px solid rgba(255,255,255,.16);color:#f4f4f0}
.rp-thumb:hover .rp-thumb-actions,.rp-thumb:focus-within .rp-thumb-actions{opacity:1}
.rp-thumb-actions button{background:none;border:0;color:inherit;padding:2px;cursor:pointer;display:flex;align-items:center;justify-content:center}
.rp-thumb-actions button:hover{color:var(--accent,#D94E28)}
.rp-thumb-check{position:absolute;top:4px;left:4px;width:14px;height:14px;border:1px solid rgba(16,16,15,.45);background:rgba(255,255,255,.88);display:flex;align-items:center;justify-content:center;font-size:9px;color:#fff}
.rp-thumb.is-selected .rp-thumb-check{background:var(--accent,#D94E28);border-color:var(--accent,#D94E28)}
.rp-tree-item{display:flex;align-items:center;gap:4px;padding:4px 4px 4px calc(4px + var(--lvl,0)*14px);border-bottom:1px solid var(--border,rgba(128,128,120,.12));position:relative}
.rp-tree-item.is-active{background:var(--accent-soft,rgba(217,78,40,.08))}
.rp-tree-title{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:12px;cursor:pointer;background:none;border:0;color:inherit;text-align:left;padding:2px 0;font-family:inherit}
.rp-tree-ops{display:flex;align-items:center;gap:1px;opacity:0;transition:opacity .12s}
.rp-tree-item:hover .rp-tree-ops,.rp-tree-item:focus-within .rp-tree-ops{opacity:1}
.rp-tree-ops button{background:none;border:0;color:var(--ink-2,#787872);padding:2px;cursor:pointer;display:flex}
.rp-tree-ops button:hover{color:var(--accent,#D94E28)}
.rp-gauge-wrap{display:flex;flex-direction:column;align-items:center;padding:8px 0 6px}
.rp-pos-grid{display:grid;grid-template-columns:repeat(3,1fr);gap:3px;border:1px solid var(--border,rgba(128,128,120,.25));padding:4px}
.rp-pos-btn{height:22px;border:1px solid var(--border,rgba(128,128,120,.22));background:transparent;color:var(--ink-2,#787872);font-size:9px;font-family:var(--font-mono,"JetBrains Mono",ui-monospace,monospace);cursor:pointer;text-transform:uppercase;letter-spacing:.03em}
.rp-pos-btn.is-active{border-color:var(--accent,#D94E28);background:var(--accent,#D94E28);color:#fff}
.rp-chip{display:inline-flex;align-items:center;gap:4px;padding:2px 6px;font-size:10px;border:1px solid var(--border,rgba(128,128,120,.28));background:transparent;color:inherit;cursor:pointer;font-family:var(--font-mono,"JetBrains Mono",ui-monospace,monospace)}
.rp-chip:hover,.rp-chip.is-active{border-color:var(--accent,#D94E28);color:var(--accent,#D94E28)}
.rp-chip.is-active{background:var(--accent-soft,rgba(217,78,40,.1))}
.rp-chip-static{cursor:default}
.rp-bar-track{display:flex;width:100%;height:12px;overflow:hidden;border:1px solid var(--border,rgba(128,128,120,.22));background:rgba(128,128,120,.08)}
.rp-bar-seg{height:100%;min-width:2px;transition:width .2s}
.rp-swatch{width:8px;height:8px;display:inline-block;flex-shrink:0}
.rp-sev-critical,.rp-sev-high,.rp-sev-fail{color:var(--accent,#D94E28)!important;border-color:var(--accent-line,rgba(217,78,40,.45))!important;background:var(--accent-soft,rgba(217,78,40,.12))!important}
.rp-sev-medium,.rp-sev-warn{color:var(--warn,#C98A2E)!important;border-color:rgba(201,138,46,.45)!important;background:var(--warn-soft,rgba(201,138,46,.14))!important}
.rp-sev-low,.rp-sev-pass,.rp-sev-ok{color:var(--ok,#4C9F70)!important;border-color:rgba(76,159,112,.45)!important;background:var(--ok-soft,rgba(76,159,112,.14))!important}
.rp-list-scroll{max-height:220px;overflow-y:auto;border:1px solid var(--border,rgba(128,128,120,.2))}
.rp-list-row{display:flex;align-items:center;justify-content:space-between;gap:6px;padding:5px 7px;border-bottom:1px solid var(--border,rgba(128,128,120,.12));font-size:11px}
.rp-list-row:last-child{border-bottom:0}
.rp-table{width:100%;border-collapse:collapse;font-size:11px}
.rp-table th,.rp-table td{padding:4px 6px;border-bottom:1px solid var(--border,rgba(128,128,120,.16));text-align:left;vertical-align:top;white-space:nowrap}
.rp-table th{font-size:9px;text-transform:uppercase;letter-spacing:.06em;color:var(--ink-2,#787872);position:sticky;top:0;background:var(--panel,#161614);z-index:1}
.rp-table tr.is-click{cursor:pointer}
.rp-table tr.is-click:hover td{background:var(--accent-soft,rgba(217,78,40,.08))}
.rp-feedback{padding:6px 8px;border:1px solid var(--border,rgba(128,128,120,.25));font-size:11px;line-height:1.4;background:rgba(128,128,120,.05)}
.rp-step-card{border:1px solid var(--border,rgba(128,128,120,.24));padding:7px;display:flex;flex-direction:column;gap:5px}
.rp-color-in{width:32px;height:28px;padding:1px;border:1px solid var(--border,rgba(128,128,120,.28));background:transparent;cursor:pointer}
.rp-toggle{display:inline-flex;align-items:center;gap:5px;font-size:11px;cursor:pointer;user-select:none}
.rp-toggle input{accent-color:var(--accent,#D94E28);margin:0}
.rp-btn-sm{padding:3px 7px!important;font-size:11px!important;min-height:0!important}
.rp-btn-xs{padding:2px 5px!important;font-size:10px!important;min-height:0!important}
.rp-w-full{width:100%}
.rp-truncate{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.rp-dict-key{color:var(--accent,#D94E28);font-weight:600}
.rp-dict-str{color:var(--ok,#4C9F70)}
.rp-dict-num{color:#5A90C6}
.rp-dict-ref{background:var(--accent-soft,rgba(217,78,40,.12));color:var(--accent,#D94E28);border:1px solid var(--accent-line,rgba(217,78,40,.38));padding:0 3px;font-family:inherit;font-size:inherit;cursor:pointer;line-height:1.35}
.rp-dict-ref:hover{background:var(--accent,#D94E28);color:#fff}
.rp-diff-add{background:var(--ok-soft,rgba(76,159,112,.14));border-left:2px solid var(--ok,#4C9F70)}
.rp-diff-del{background:var(--accent-soft,rgba(217,78,40,.14));border-left:2px solid var(--accent,#D94E28)}
.rp-diff-eq{border-left:2px solid transparent;opacity:.85}
.rp-wipe-wrap{position:relative;overflow:hidden;border:1px solid var(--border,rgba(128,128,120,.25));background:#fff;user-select:none;max-width:100%;display:inline-block;line-height:0}
.rp-wipe-wrap img{display:block;max-width:100%;height:auto;pointer-events:none}
.rp-wipe-over{position:absolute;inset:0;overflow:hidden;pointer-events:none}
.rp-wipe-line{position:absolute;top:0;bottom:0;width:2px;background:var(--accent,#D94E28);pointer-events:none;box-shadow:0 0 0 1px rgba(255,255,255,.6)}
.rp-pal-item{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:7px 10px;border-bottom:1px solid var(--border,rgba(128,128,120,.12));cursor:pointer;font-size:12px}
.rp-pal-item.is-active{background:var(--accent-soft,rgba(217,78,40,.12));border-left:2px solid var(--accent,#D94E28);padding-left:8px}
.rp-pal-item mark{background:var(--accent-soft,rgba(217,78,40,.22));color:inherit;padding:0;font-weight:700}
.rp-kbd{font-family:var(--font-mono,"JetBrains Mono",ui-monospace,monospace);font-size:10px;padding:1px 5px;border:1px solid var(--border-strong,rgba(128,128,120,.35));color:var(--ink-2,#787872);background:var(--elevated,transparent);white-space:nowrap}
.rp-dot-same{color:var(--ink-2,#787872)}
.rp-dot-changed{color:var(--accent,#D94E28)}
.rp-dot-added{color:var(--ok,#4C9F70)}
.rp-dot-removed{color:var(--warn,#C98A2E)}
.rp-crumb{background:none;border:0;color:var(--ink-2,#787872);font-family:var(--font-mono,"JetBrains Mono",ui-monospace,monospace);font-size:11px;cursor:pointer;padding:2px 4px}
.rp-crumb:hover,.rp-crumb.is-last{color:var(--accent,#D94E28)}
.rp-shortcut-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(230px,1fr));gap:14px}
.rp-spin{display:inline-block;width:11px;height:11px;border:1.5px solid currentColor;border-top-color:transparent;border-radius:50%;animation:rp-rot .65s linear infinite}
@keyframes rp-rot{to{transform:rotate(360deg)}}
`;
    const style = document.createElement('style');
    style.id = 'rusty-ext-styles';
    style.textContent = css;
    document.head.appendChild(style);
  }

  // ── Data Loaders (cached per docKey) ────────────────────────────────────────
  async function ensureAudit(force = false) {
    const doc = state().doc;
    if (!doc) return null;
    if (!force && local.audit) return local.audit;
    try {
      const res = await api('/api/security/audit');
      if (docKeyOf(state().doc) === local.docKey) {
        local.audit = res;
        renderLeftAudit();
        renderRightProtect();
      }
      return res;
    } catch (e) {
      toast(`Audit failed: ${e.message}`, 'err');
      return null;
    }
  }

  async function ensureSizeXray(force = false) {
    const doc = state().doc;
    if (!doc) return null;
    if (!force && local.sizeXray) return local.sizeXray;
    try {
      const res = await api('/api/data/xray_size');
      if (docKeyOf(state().doc) === local.docKey) {
        local.sizeXray = res;
        renderLeftAudit();
      }
      return res;
    } catch {
      return null;
    }
  }

  async function ensureOutline(force = false) {
    const doc = state().doc;
    if (!doc) return [];
    if (!force && Array.isArray(state().outline) && state().outline.length && !local.outlineDirty) {
      return state().outline;
    }
    try {
      const res = await api('/api/outline');
      if (docKeyOf(state().doc) === local.docKey) {
        state().outline = Array.isArray(res.items) ? res.items : [];
        local.outlineDirty = false;
        renderLeftOutline();
      }
      return state().outline;
    } catch {
      return [];
    }
  }

  async function ensureDataInventories(force = false) {
    const doc = state().doc;
    if (!doc) return;
    const key = local.docKey;
    const jobs = [];
    if (force || !local.images) jobs.push(api('/api/data/images').then((r) => { if (local.docKey === key) local.images = r.images || []; }).catch(() => { local.images = []; }));
    if (force || !local.links) jobs.push(api('/api/data/links').then((r) => { if (local.docKey === key) local.links = r.links || []; }).catch(() => { local.links = []; }));
    if (force || !local.fonts) jobs.push(api('/api/data/fonts').then((r) => { if (local.docKey === key) local.fonts = r.fonts || []; }).catch(() => { local.fonts = []; }));
    if (force || !local.attachments) jobs.push(api('/api/data/attachments').then((r) => { if (local.docKey === key) local.attachments = r.attachments || []; }).catch(() => { local.attachments = []; }));
    if (force || !local.forms) jobs.push(api('/api/forms').then((r) => {
      if (local.docKey === key) {
        local.forms = r.fields || [];
        local.formDraft = {};
        for (const f of local.forms) local.formDraft[f.name] = f.value ?? '';
      }
    }).catch(() => { local.forms = []; }));
    if (!jobs.length) return;
    await Promise.all(jobs);
    if (local.docKey === key) renderRightData();
  }

  async function ensurePrepress(force = false) {
    const doc = state().doc;
    if (!doc) return;
    if (!force && local.prepress) return;
    try {
      const res = await api('/api/data/prepress');
      if (docKeyOf(state().doc) === local.docKey) {
        local.prepress = res;
        renderRightProtect();
      }
    } catch {
      local.prepress = null;
    }
  }

  // ── 1. #left-pages ──────────────────────────────────────────────────────────
  function renderLeftPages() {
    const host = document.getElementById('left-pages');
    if (!host) return;
    clear(host);

    const doc = state().doc;
    if (!doc) {
      host.appendChild(emptyState('No document open', 'Open a PDF, upload a file, or load the demo document.'));
      return;
    }

    const pages = Array.isArray(doc.pages) && doc.pages.length
      ? doc.pages
      : Array.from({ length: doc.pageCount || 0 }, (_, i) => ({ page: i + 1, width: 612, height: 792, rotation: 0 }));
    const sel = getSelectedSet();
    const curPage = Number(state().page) || 1;

    // Toolbar
    host.appendChild(el('div', { class: 'rp-toolbar' },
      el('span', { class: 'rp-mono', style: 'font-size:11px' }, `${pages.length} ${pages.length === 1 ? 'page' : 'pages'}`),
      el('div', { class: 'rp-row' },
        el('button', {
          class: 'btn btn-ghost rp-btn-xs',
          onclick: () => {
            pages.forEach((p) => sel.add(p.page));
            onSelectionChanged();
          },
        }, 'All'),
        sel.size ? el('button', {
          class: 'btn btn-ghost rp-btn-xs',
          onclick: () => {
            sel.clear();
            onSelectionChanged();
          },
        }, 'None') : null
      )
    ));

    // Multi-select batch bar
    if (sel.size > 0) {
      const spec = buildRangeFromSet(sel);
      host.appendChild(el('div', { class: 'rp-batch' },
        el('div', { class: 'rp-between' },
          el('span', { class: 'rp-mono', style: 'font-size:10px;font-weight:600' }, `${sel.size} SELECTED (${spec})`),
          el('button', {
            class: 'icon-btn',
            title: 'Clear selection',
            onclick: () => { sel.clear(); onSelectionChanged(); },
          }, icon('close', 12))
        ),
        el('div', { class: 'rp-row-wrap' },
          el('button', { class: 'btn rp-btn-xs', title: 'Rotate -90°', onclick: () => pageRotate(spec, -90) }, icon('rotL', 12), ' -90°'),
          el('button', { class: 'btn rp-btn-xs', title: 'Rotate +90°', onclick: () => pageRotate(spec, 90) }, icon('rotR', 12), ' +90°'),
          el('button', { class: 'btn rp-btn-xs', title: 'Duplicate selected', onclick: () => pageDuplicate(spec) }, icon('dup', 12), ' Dup'),
          el('button', { class: 'btn rp-btn-xs', title: 'Extract PDF', onclick: () => pageExtract(spec) }, icon('download', 12), ' PDF'),
          el('button', { class: 'btn btn-danger rp-btn-xs', title: 'Delete selected', onclick: () => pageDelete(spec) }, icon('trash', 12), ' Del')
        )
      ));
    }

    const grid = el('div', { class: 'rp-thumb-grid' });
    const ver = encodeURIComponent(doc.shortHash || '0');

    pages.forEach((info, idx) => {
      const p = info.page || (idx + 1);
      const isActive = p === curPage;
      const isSel = sel.has(p);
      const w = Math.round(info.width || 612);
      const h = Math.round(info.height || 792);
      const rot = info.rotation ? ` ${info.rotation}°` : '';

      const card = el('div', {
        class: `thumb-card rp-thumb${isActive ? ' is-active' : ''}${isSel ? ' is-selected' : ''}`,
        dataset: { page: p },
        draggable: true,
        tabindex: '0',
        onclick: (e) => {
          if (e.target.closest('.rp-thumb-actions')) return;
          if (e.shiftKey && local.lastThumbClick !== null) {
            const a = Math.min(local.lastThumbClick, p);
            const b = Math.max(local.lastThumbClick, p);
            if (!e.ctrlKey && !e.metaKey) sel.clear();
            for (let k = a; k <= b; k++) sel.add(k);
            onSelectionChanged();
          } else if (e.ctrlKey || e.metaKey) {
            if (sel.has(p)) sel.delete(p);
            else sel.add(p);
            local.lastThumbClick = p;
            onSelectionChanged();
          } else {
            local.lastThumbClick = p;
            if (R() && typeof R().goToPage === 'function') R().goToPage(p);
          }
        },
        ondragstart: (e) => {
          local.dragPage = p;
          e.dataTransfer.effectAllowed = 'move';
          try { e.dataTransfer.setData('text/plain', String(p)); } catch { /* noop */ }
        },
        ondragover: (e) => {
          e.preventDefault();
          e.dataTransfer.dropEffect = 'move';
          if (local.dragPage === p) return;
          const rect = card.getBoundingClientRect();
          const before = e.clientX < rect.left + rect.width / 2;
          card.classList.toggle('is-drop-before', before);
          card.classList.toggle('is-drop-after', !before);
        },
        ondragleave: () => {
          card.classList.remove('is-drop-before', 'is-drop-after');
        },
        ondrop: async (e) => {
          e.preventDefault();
          card.classList.remove('is-drop-before', 'is-drop-after');
          const fromPage = local.dragPage;
          local.dragPage = null;
          if (!fromPage || fromPage === p) return;
          const rect = card.getBoundingClientRect();
          const before = e.clientX < rect.left + rect.width / 2;
          const order = pages.map((x, i) => x.page || (i + 1));
          const moving = (sel.has(fromPage) && sel.size > 1)
            ? order.filter((n) => sel.has(n))
            : [fromPage];
          if (moving.includes(p)) return;
          const remaining = order.filter((n) => !moving.includes(n));
          let targetIdx = remaining.indexOf(p);
          if (!before) targetIdx += 1;
          remaining.splice(targetIdx, 0, ...moving);
          const unchanged = remaining.every((n, i) => n === order[i]);
          if (unchanged) return;
          try {
            const res = await api('/api/pages/reorder', {
              method: 'POST',
              body: JSON.stringify({ order: remaining }),
            });
            sel.clear();
            applyDoc(res, `Reordered ${moving.length > 1 ? moving.length + ' pages' : 'page ' + fromPage}`);
          } catch (err) {
            toast(`Reorder failed: ${err.message}`, 'err');
          }
        },
      },
        el('div', {
          class: 'rp-thumb-check',
          title: 'Toggle page selection',
          onclick: (e) => {
            e.stopPropagation();
            if (sel.has(p)) sel.delete(p); else sel.add(p);
            local.lastThumbClick = p;
            onSelectionChanged();
          },
        }, isSel ? icon('check', 10) : ''),
        el('div', { class: 'rp-thumb-actions' },
          el('button', { type: 'button', title: 'Rotate left (-90°)', onclick: (e) => { e.stopPropagation(); pageRotate(String(p), -90); } }, icon('rotL', 11)),
          el('button', { type: 'button', title: 'Rotate right (+90°)', onclick: (e) => { e.stopPropagation(); pageRotate(String(p), 90); } }, icon('rotR', 11)),
          el('button', { type: 'button', title: 'Duplicate page', onclick: (e) => { e.stopPropagation(); pageDuplicate(String(p)); } }, icon('dup', 11)),
          el('button', { type: 'button', title: 'Delete page', onclick: (e) => { e.stopPropagation(); pageDelete(String(p)); } }, icon('trash', 11))
        ),
        el('img', {
          src: assetUrl(`/api/page/${p}/thumb?dpi=42&v=${ver}`),
          alt: `Page ${p}`,
          loading: 'lazy',
          draggable: 'false',
        }),
        el('div', { class: 'rp-thumb-meta' },
          el('span', null, String(p).padStart(2, '0')),
          el('span', { style: 'color:var(--ink-2,#787872);font-size:9px' }, `${w}×${h}${rot}`)
        )
      );

      grid.appendChild(card);
    });

    host.appendChild(grid);
  }

  function updateThumbHighlight(pageNum) {
    const host = document.getElementById('left-pages');
    if (!host) return;
    const cards = host.querySelectorAll('.rp-thumb');
    cards.forEach((c) => {
      const cp = Number(c.dataset.page);
      const isAct = cp === pageNum;
      c.classList.toggle('is-active', isAct);
      if (isAct && typeof c.scrollIntoView === 'function') {
        c.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      }
    });
  }

  // ── 2. #left-outline ────────────────────────────────────────────────────────
  function renderLeftOutline() {
    const host = document.getElementById('left-outline');
    if (!host) return;
    clear(host);

    const doc = state().doc;
    if (!doc) {
      host.appendChild(emptyState('No outline', 'Open a PDF to view, auto-synthesize, or edit bookmarks.'));
      return;
    }

    const items = Array.isArray(state().outline) ? state().outline : [];
    const curPage = Number(state().page) || 1;

    host.appendChild(el('div', { class: 'rp-toolbar' },
      el('div', { class: 'rp-row-wrap' },
        el('button', { class: 'btn rp-btn-xs', onclick: runAutoToc }, 'Auto-TOC'),
        el('button', {
          class: 'btn rp-btn-xs',
          onclick: () => {
            items.push({ id: `ol-${Date.now()}`, title: `Section ${items.length + 1}`, page: curPage, level: 0 });
            state().outline = items;
            local.outlineDirty = true;
            local.outlineEditingIdx = items.length - 1;
            renderLeftOutline();
          },
        }, icon('plus', 11), ' Add'),
        el('button', {
          class: 'btn rp-btn-xs',
          disabled: !items.length,
          onclick: () => copyText(outlineToMarkdown(items), 'Outline copied as Markdown'),
        }, icon('copy', 11), ' MD')
      ),
      el('button', {
        class: 'btn btn-primary rp-btn-xs',
        onclick: saveOutlineToPdf,
      }, local.outlineDirty ? 'Write PDF*' : 'Write PDF')
    ));

    if (local.outlineDirty) {
      host.appendChild(el('div', { class: 'rp-note', style: 'margin-bottom:6px;color:var(--accent,#D94E28)' },
        'Unsaved bookmark edits. Click Write PDF to embed /Outlines.'
      ));
    }

    if (!items.length) {
      host.appendChild(emptyState('No bookmarks', 'Click Auto-TOC to synthesize headings from typography, or Add manually.'));
      return;
    }

    const list = el('div', { class: 'rp-stack', style: 'gap:0' });
    items.forEach((item, idx) => {
      const lvl = Math.max(0, Math.min(4, Number(item.level) || 0));
      const isEditing = local.outlineEditingIdx === idx;
      const isCurrent = Number(item.page) === curPage;

      if (isEditing) {
        const titleIn = el('input', { class: 'input rp-btn-xs', value: item.title || '', style: 'flex:1;min-width:0' });
        const pageIn = el('input', { class: 'input rp-mono rp-btn-xs', type: 'number', min: 1, max: doc.pageCount || 9999, value: item.page || 1, style: 'width:50px' });
        const commit = () => {
          item.title = titleIn.value.trim() || 'Untitled';
          item.page = Math.max(1, Math.min(doc.pageCount || 9999, parseInt(pageIn.value, 10) || 1));
          local.outlineDirty = true;
          local.outlineEditingIdx = -1;
          renderLeftOutline();
        };
        const cancel = () => {
          local.outlineEditingIdx = -1;
          renderLeftOutline();
        };
        titleIn.addEventListener('keydown', (e) => {
          if (e.key === 'Enter') commit();
          else if (e.key === 'Escape') cancel();
        });
        pageIn.addEventListener('keydown', (e) => {
          if (e.key === 'Enter') commit();
          else if (e.key === 'Escape') cancel();
        });
        list.appendChild(el('div', { class: 'tree-item rp-tree-item is-active', style: { '--lvl': lvl } },
          titleIn, pageIn,
          el('button', { class: 'btn btn-primary rp-btn-xs', onclick: commit }, 'Save'),
          el('button', { class: 'icon-btn', onclick: cancel }, icon('close', 12))
        ));
        setTimeout(() => titleIn.focus(), 0);
        return;
      }

      list.appendChild(el('div', {
        class: `tree-item rp-tree-item${isCurrent ? ' is-active' : ''}`,
        style: { '--lvl': lvl },
      },
        el('button', {
          class: 'rp-tree-title',
          title: `${item.title} — Page ${item.page}`,
          onclick: () => { if (R() && typeof R().goToPage === 'function') R().goToPage(Number(item.page) || 1); },
          ondblclick: () => { local.outlineEditingIdx = idx; renderLeftOutline(); },
        }, item.title || 'Untitled'),
        el('span', { class: 'rp-mono', style: 'font-size:10px;color:var(--ink-2,#787872);flex-shrink:0' }, String(item.page || 1)),
        el('div', { class: 'rp-tree-ops' },
          el('button', { type: 'button', title: 'Rename', onclick: () => { local.outlineEditingIdx = idx; renderLeftOutline(); } }, icon('edit', 11)),
          el('button', { type: 'button', title: 'Outdent', onclick: () => { item.level = Math.max(0, lvl - 1); local.outlineDirty = true; renderLeftOutline(); } }, icon('left', 11)),
          el('button', { type: 'button', title: 'Indent', onclick: () => { item.level = Math.min(4, lvl + 1); local.outlineDirty = true; renderLeftOutline(); } }, icon('right', 11)),
          el('button', { type: 'button', title: 'Move up', disabled: idx === 0, onclick: () => { if (idx > 0) { const [m] = items.splice(idx, 1); items.splice(idx - 1, 0, m); local.outlineDirty = true; renderLeftOutline(); } } }, icon('up', 11)),
          el('button', { type: 'button', title: 'Move down', disabled: idx >= items.length - 1, onclick: () => { if (idx < items.length - 1) { const [m] = items.splice(idx, 1); items.splice(idx + 1, 0, m); local.outlineDirty = true; renderLeftOutline(); } } }, icon('down', 11)),
          el('button', { type: 'button', title: 'Delete', onclick: () => { items.splice(idx, 1); local.outlineDirty = true; renderLeftOutline(); } }, icon('close', 11))
        )
      ));
    });

    host.appendChild(list);
  }

  async function runAutoToc() {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    try {
      const res = await api('/api/outline/auto', { method: 'POST', body: JSON.stringify({}) });
      state().outline = Array.isArray(res.items) ? res.items : [];
      local.outlineDirty = true;
      local.outlineEditingIdx = -1;
      renderLeftOutline();
      if (R() && typeof R().toggleLeftTab === 'function') R().toggleLeftTab('outline');
      toast(`Synthesized ${state().outline.length} bookmarks`, 'ok');
    } catch (e) {
      toast(`Auto-TOC failed: ${e.message}`, 'err');
    }
  }

  async function saveOutlineToPdf() {
    if (!state().doc) return;
    const clean = (state().outline || []).map((it) => ({
      title: String(it.title || 'Untitled'),
      page: Number(it.page) || 1,
      level: Number(it.level) || 0,
    }));
    try {
      const res = await api('/api/outline/save', { method: 'POST', body: JSON.stringify({ items: clean }) });
      local.outlineDirty = false;
      applyDoc(res, `Embedded ${clean.length} bookmarks into PDF`);
    } catch (e) {
      toast(`Write outline failed: ${e.message}`, 'err');
    }
  }

  // ── 3. #left-audit ──────────────────────────────────────────────────────────
  function buildRiskGauge(score, level) {
    const clamped = Math.max(0, Math.min(100, Number(score) || 0));
    const r = 46;
    const cx = 64;
    const cy = 58;
    const arcLen = Math.PI * r;
    const dashOffset = arcLen * (1 - clamped / 100);
    const strokeColor = clamped >= 70 ? '#D94E28' : clamped >= 35 ? '#B27314' : '#2F7A4D';
    const dPath = `M ${cx - r} ${cy} A ${r} ${r} 0 0 1 ${cx + r} ${cy}`;

    return el('div', { class: 'risk-meter rp-gauge-wrap' },
      svgEl('svg', { width: 128, height: 68, viewBox: '0 0 128 68', role: 'img', 'aria-label': `Risk score ${clamped} of 100` },
        svgEl('path', { d: dPath, fill: 'none', stroke: 'currentColor', 'stroke-opacity': '0.16', 'stroke-width': 6, 'stroke-linecap': 'butt' }),
        svgEl('path', {
          d: dPath,
          fill: 'none',
          stroke: strokeColor,
          'stroke-width': 6,
          'stroke-linecap': 'butt',
          'stroke-dasharray': arcLen.toFixed(2),
          'stroke-dashoffset': dashOffset.toFixed(2),
        }),
        svgEl('text', {
          x: cx,
          y: cy - 6,
          'text-anchor': 'middle',
          fill: 'currentColor',
          style: 'font-family:var(--font-mono,"JetBrains Mono",ui-monospace,monospace);font-size:22px;font-weight:700;font-variant-numeric:tabular-nums',
        }, String(clamped)),
        svgEl('text', {
          x: cx,
          y: cy + 7,
          'text-anchor': 'middle',
          fill: strokeColor,
          style: 'font-family:var(--font-mono,"JetBrains Mono",ui-monospace,monospace);font-size:8px;font-weight:600;letter-spacing:0.12em',
        }, String(level || 'low').toUpperCase())
      )
    );
  }

  function renderLeftAudit() {
    const host = document.getElementById('left-audit');
    if (!host) return;
    clear(host);

    const doc = state().doc;
    if (!doc) {
      host.appendChild(emptyState('No audit data', 'Open a PDF to inspect forensic risks and byte distribution.'));
      return;
    }

    const audit = local.audit;
    const score = audit ? audit.riskScore : (doc.riskScore ?? 0);
    const level = audit ? audit.riskLevel : (doc.riskLevel || 'low');

    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'rp-between' },
        el('div', { class: 'section-title' }, 'Forensic Risk'),
        el('button', { class: 'icon-btn', title: 'Refresh audit', onclick: () => { ensureAudit(true); ensureSizeXray(true); } }, icon('refresh', 12))
      ),
      buildRiskGauge(score, level),
      audit ? el('div', { class: 'rp-row-wrap', style: 'justify-content:center;margin-bottom:8px' },
        audit.hasXmp ? el('span', { class: 'badge rp-sev-warn' }, 'XMP') : null,
        audit.hasJavaScript ? el('span', { class: 'badge rp-sev-high' }, 'JS') : null,
        audit.hasOpenAction ? el('span', { class: 'badge rp-sev-high' }, 'OpenAction') : null,
        audit.hasLaunchAction ? el('span', { class: 'badge rp-sev-critical' }, 'Launch') : null,
        audit.hasEmbeddedFiles ? el('span', { class: 'badge rp-sev-warn' }, 'Embedded') : null,
        audit.incrementalRevisions > 1 ? el('span', { class: 'badge rp-sev-warn rp-mono' }, `Rev:${audit.incrementalRevisions}`) : null,
        audit.encrypted ? el('span', { class: 'badge' }, 'AES') : null
      ) : null,
      el('button', {
        class: 'btn btn-primary rp-w-full rp-btn-sm',
        onclick: runParanoidScrub,
      }, icon('shield', 12), ' Paranoid Scrub')
    ));

    // Findings
    const findings = (audit && Array.isArray(audit.findings)) ? audit.findings : [];
    const findingsBox = el('div', { class: 'section' },
      el('div', { class: 'section-title' }, `Findings (${findings.length})`)
    );
    if (!audit) {
      findingsBox.appendChild(el('div', { class: 'rp-note' }, 'Scanning document...'));
    } else if (!findings.length) {
      findingsBox.appendChild(el('div', { class: 'rp-note' }, 'No forensic findings detected.'));
    } else {
      findings.forEach((f) => {
        const sev = String(f.severity || 'low').toLowerCase();
        const sevCls = sev === 'critical' ? 'rp-sev-critical' : sev === 'high' ? 'rp-sev-high' : sev === 'medium' ? 'rp-sev-medium' : 'rp-sev-low';
        findingsBox.appendChild(el('div', { class: 'finding-row', style: 'padding:6px 0;border-bottom:1px solid var(--border,rgba(128,128,120,.14))' },
          el('div', { class: 'rp-between', style: 'margin-bottom:2px' },
            el('span', { class: `badge ${sevCls}` }, sev.toUpperCase()),
            el('span', { class: 'rp-mono', style: 'font-size:9px;color:var(--ink-2,#787872)' }, f.category || '')
          ),
          el('div', { style: 'font-size:11px;font-weight:600' }, f.title || ''),
          f.detail ? el('div', { class: 'rp-note' }, f.detail) : null
        ));
      });
    }
    host.appendChild(findingsBox);

    // Size Bloat X-Ray
    const sizeSec = el('div', { class: 'section' },
      el('div', { class: 'rp-between', style: 'margin-bottom:6px' },
        el('div', { class: 'section-title' }, 'Size Bloat X-Ray'),
        local.sizeXray ? el('span', { class: 'rp-mono', style: 'font-size:10px' }, fmtBytes(local.sizeXray.totalBytes)) : null
      )
    );
    if (!local.sizeXray) {
      sizeSec.appendChild(el('div', { class: 'rp-note' }, 'Measuring object streams...'));
    } else {
      const segs = Array.isArray(local.sizeXray.segments) ? local.sizeXray.segments : [];
      const fallbackColors = ['#D94E28', '#2C2C2A', '#5F5F5A', '#8F8F88', '#B27314', '#C4C4BC'];
      const bar = el('div', { class: 'bar-chart rp-bar-track', style: 'margin-bottom:8px' });
      segs.forEach((sg, i) => {
        if (!sg.bytes && !sg.pct) return;
        const pct = Math.max(0.5, Number(sg.pct) || 0);
        bar.appendChild(el('div', {
          class: 'rp-bar-seg',
          style: { width: `${pct}%`, background: sg.color || fallbackColors[i % fallbackColors.length] },
          title: `${sg.label || sg.key}: ${fmtBytes(sg.bytes)} (${Number(sg.pct || 0).toFixed(1)}%)`,
        }));
      });
      sizeSec.appendChild(bar);
      segs.forEach((sg, i) => {
        sizeSec.appendChild(el('div', { class: 'kv-row' },
          el('span', { class: 'rp-row', style: 'font-size:11px' },
            el('span', { class: 'rp-swatch', style: { background: sg.color || fallbackColors[i % fallbackColors.length] } }),
            sg.label || sg.key
          ),
          el('span', { class: 'rp-mono', style: 'font-size:10px' }, `${fmtBytes(sg.bytes)} · ${Number(sg.pct || 0).toFixed(1)}%`)
        ));
      });
    }
    host.appendChild(sizeSec);
  }

  async function runParanoidScrub() {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    try {
      const res = await api('/api/security/scrub', {
        method: 'POST',
        body: JSON.stringify({
          metadata: true, xmp: true, actions: true, embedded: true, annotations: true, history: true,
        }),
      });
      local.scrubResult = res;
      applyDoc(res, `Paranoid scrub: risk ${res.beforeScore ?? '?'} → ${res.afterScore ?? '?'}`);
    } catch (e) {
      toast(`Scrub failed: ${e.message}`, 'err');
    }
  }

  // ── 4. #right-edit ──────────────────────────────────────────────────────────
  function renderRightEdit() {
    const host = document.getElementById('right-edit');
    if (!host) return;
    clear(host);

    const doc = state().doc;
    if (!doc) {
      host.appendChild(emptyState('Edit Tools', 'Open a PDF to find/replace text, watermark, Bates-stamp, or export color modes.'));
      return;
    }

    // 4a. Find & Replace
    const matches = Array.isArray(state().searchMatches) ? state().searchMatches : [];
    const findIn = el('input', {
      class: 'input',
      placeholder: 'Find text across all pages...',
      value: local.searchQuery,
      oninput: (e) => { local.searchQuery = e.target.value; },
      onkeydown: (e) => { if (e.key === 'Enter') runSearch(); },
    });
    const repIn = el('input', { class: 'input', placeholder: 'Replacement text...' });
    const repPagesIn = el('input', { class: 'input rp-mono', value: 'all', style: 'width:76px', title: 'Page spec (e.g. all, 1-3)' });
    const caseBtn = el('button', {
      class: `btn rp-btn-xs${local.searchCase ? ' btn-primary' : ''}`,
      title: 'Case sensitive',
      onclick: () => {
        local.searchCase = !local.searchCase;
        caseBtn.classList.toggle('btn-primary', local.searchCase);
        if (local.searchQuery) runSearch();
      },
    }, 'Aa');

    const curMatch = matches[local.searchIndex] || null;
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Find & Replace'),
      el('div', { class: 'rp-stack' },
        el('div', { class: 'rp-row' },
          el('div', { style: 'flex:1;min-width:0' }, findIn),
          caseBtn,
          el('button', { class: 'btn rp-btn-sm', title: 'Search', onclick: runSearch }, icon('search', 12))
        ),
        matches.length || local.searchQuery ? el('div', { class: 'rp-between', style: 'font-size:11px' },
          el('span', { class: 'rp-mono' }, matches.length ? `${local.searchIndex + 1} / ${matches.length} (p.${curMatch.page})` : '0 matches'),
          el('div', { class: 'rp-row' },
            el('button', { class: 'btn rp-btn-xs', disabled: !matches.length, onclick: () => jumpSearchMatch(-1) }, 'Prev'),
            el('button', { class: 'btn rp-btn-xs', disabled: !matches.length, onclick: () => jumpSearchMatch(1) }, 'Next'),
            matches.length ? el('button', { class: 'btn btn-ghost rp-btn-xs', onclick: clearSearch }, 'Clear') : null
          )
        ) : null,
        curMatch && curMatch.snippet ? el('div', { class: 'rp-feedback rp-mono', style: 'font-size:10px' }, curMatch.snippet) : null,
        el('div', { class: 'rp-row' },
          el('div', { style: 'flex:1;min-width:0' }, repIn),
          repPagesIn
        ),
        el('button', {
          class: 'btn btn-primary rp-btn-sm rp-w-full',
          onclick: async () => {
            const find = findIn.value;
            if (!find) return toast('Enter text to find', 'warn');
            try {
              const res = await api('/api/edit/replace_text', {
                method: 'POST',
                body: JSON.stringify({
                  find,
                  replace: repIn.value,
                  caseSensitive: local.searchCase,
                  pages: repPagesIn.value.trim() || 'all',
                }),
              });
              local.replaceFeedback = res;
              applyDoc(res, `${res.replacedCount ?? 0} replaced (${res.mode || 'literal'})`);
            } catch (err) {
              toast(`Replace failed: ${err.message}`, 'err');
            }
          },
        }, 'Replace Literal Stream Text'),
        local.replaceFeedback ? el('div', { class: 'rp-feedback' },
          el('div', { class: 'rp-mono', style: 'font-size:10px;font-weight:600' },
            `Replaced: ${local.replaceFeedback.replacedCount ?? 0} · Mode: ${local.replaceFeedback.mode || 'stream'}`
          ),
          local.replaceFeedback.message ? el('div', { class: 'rp-note' }, local.replaceFeedback.message) : null
        ) : null
      )
    ));

    // 4b. Watermark
    const wm = local.watermark;
    const wmOpReadout = el('span', { class: 'rp-mono', style: 'font-size:10px' }, `${Math.round(wm.opacity * 100)}%`);
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Watermark'),
      el('div', { class: 'rp-stack' },
        fieldRow('Text', el('input', { class: 'input', value: wm.text, oninput: (e) => { wm.text = e.target.value; } })),
        el('div', { class: 'rp-grid-2' },
          fieldRow('Pages', el('input', { class: 'input rp-mono', value: wm.pages, oninput: (e) => { wm.pages = e.target.value; } })),
          fieldRow('Angle (°)', el('input', { class: 'input rp-mono', type: 'number', value: wm.angle, oninput: (e) => { wm.angle = Number(e.target.value) || 0; } }))
        ),
        el('div', { class: 'rp-grid-2' },
          fieldRow('Font Size', el('input', { class: 'input rp-mono', type: 'number', min: 8, max: 180, value: wm.fontSize, oninput: (e) => { wm.fontSize = Number(e.target.value) || 44; } })),
          fieldRow('Color', el('div', { class: 'rp-row' },
            el('input', { class: 'rp-color-in', type: 'color', value: wm.color, oninput: (e) => { wm.color = e.target.value; } }),
            el('span', { class: 'rp-mono', style: 'font-size:10px' }, wm.color)
          ))
        ),
        el('div', { class: 'rp-between' },
          el('label', { class: 'rp-toggle' },
            el('input', { type: 'checkbox', checked: wm.tiled, onchange: (e) => { wm.tiled = e.target.checked; } }),
            'Tiled grid'
          ),
          el('div', { class: 'rp-row' },
            el('span', { class: 'rp-label' }, 'Opacity'),
            el('input', {
              type: 'range',
              min: 0.04,
              max: 0.65,
              step: 0.02,
              value: wm.opacity,
              style: 'width:76px;accent-color:#D94E28',
              oninput: (e) => { wm.opacity = Number(e.target.value); wmOpReadout.textContent = `${Math.round(wm.opacity * 100)}%`; },
            }),
            wmOpReadout
          )
        ),
        el('button', {
          class: 'btn btn-primary rp-btn-sm rp-w-full',
          onclick: async () => {
            if (!wm.text.trim()) return toast('Enter watermark text', 'warn');
            try {
              const res = await api('/api/edit/watermark', {
                method: 'POST',
                body: JSON.stringify({ ...wm, pages: wm.pages.trim() || 'all' }),
              });
              applyDoc(res, 'Watermark applied');
            } catch (err) {
              toast(`Watermark failed: ${err.message}`, 'err');
            }
          },
        }, 'Apply Watermark')
      )
    ));

    // 4c. Bates Numbering
    const b = local.bates;
    const bPrev = el('span', { class: 'badge rp-mono' }, previewBates(b));
    const positions = [
      ['top-left', 'TL'], ['top-center', 'TC'], ['top-right', 'TR'],
      ['bottom-left', 'BL'], ['bottom-center', 'BC'], ['bottom-right', 'BR'],
    ];
    const posGrid = el('div', { class: 'rp-pos-grid' });
    positions.forEach(([val, lbl]) => {
      posGrid.appendChild(el('button', {
        type: 'button',
        class: `rp-pos-btn${b.position === val ? ' is-active' : ''}`,
        onclick: () => {
          b.position = val;
          posGrid.querySelectorAll('.rp-pos-btn').forEach((btn, i) => btn.classList.toggle('is-active', positions[i][0] === val));
        },
      }, lbl));
    });

    host.appendChild(el('div', { class: 'section', 'data-adv-section': 'bates' },
      el('div', { class: 'rp-between', style: 'margin-bottom:6px' },
        el('div', { class: 'section-title' }, 'Bates Numbering'),
        bPrev
      ),
      el('div', { class: 'rp-stack' },
        el('div', { class: 'rp-grid-2' },
          fieldRow('Prefix', el('input', { class: 'input rp-mono', value: b.prefix, oninput: (e) => { b.prefix = e.target.value; bPrev.textContent = previewBates(b); } })),
          fieldRow('Suffix', el('input', { class: 'input rp-mono', value: b.suffix, oninput: (e) => { b.suffix = e.target.value; bPrev.textContent = previewBates(b); } }))
        ),
        el('div', { class: 'rp-grid-3' },
          fieldRow('Start', el('input', { class: 'input rp-mono', type: 'number', min: 0, value: b.start, oninput: (e) => { b.start = Number(e.target.value) || 0; bPrev.textContent = previewBates(b); } })),
          fieldRow('Digits', el('input', { class: 'input rp-mono', type: 'number', min: 1, max: 10, value: b.digits, oninput: (e) => { b.digits = Number(e.target.value) || 5; bPrev.textContent = previewBates(b); } })),
          fieldRow('Size', el('input', { class: 'input rp-mono', type: 'number', min: 6, max: 36, value: b.fontSize, oninput: (e) => { b.fontSize = Number(e.target.value) || 9; } }))
        ),
        fieldRow('Position', posGrid),
        el('div', { class: 'rp-grid-2' },
          fieldRow('Pages', el('input', { class: 'input rp-mono', value: b.pages, oninput: (e) => { b.pages = e.target.value; } })),
          fieldRow('Color', el('input', { class: 'rp-color-in', type: 'color', value: b.color, oninput: (e) => { b.color = e.target.value; } }))
        ),
        el('button', {
          class: 'btn btn-primary rp-btn-sm rp-w-full',
          onclick: async () => {
            try {
              const res = await api('/api/edit/bates', {
                method: 'POST',
                body: JSON.stringify({ ...b, pages: b.pages.trim() || 'all' }),
              });
              applyDoc(res, `Stamped Bates (${previewBates(b)}...)`);
            } catch (err) {
              toast(`Bates failed: ${err.message}`, 'err');
            }
          },
        }, 'Stamp Bates Numbers')
      )
    ));

    // 4d. Headers & Footers
    const hf = local.hf;
    const hfInputs = {};
    const makeHfInput = (key, ph) => {
      const inp = el('input', {
        class: 'input rp-btn-xs',
        placeholder: ph,
        value: hf[key] || '',
        onfocus: () => { local.hfLastField = key; },
        oninput: (e) => { hf[key] = e.target.value; },
      });
      hfInputs[key] = inp;
      return inp;
    };
    host.appendChild(el('div', { class: 'section', 'data-adv-section': 'bates' },
      el('div', { class: 'section-title' }, 'Headers & Footers'),
      el('div', { class: 'rp-stack' },
        el('div', { class: 'rp-grid-3' },
          makeHfInput('headerLeft', 'Hdr Left'),
          makeHfInput('headerCenter', 'Hdr Ctr'),
          makeHfInput('headerRight', 'Hdr Right')
        ),
        el('div', { class: 'rp-grid-3' },
          makeHfInput('footerLeft', 'Ftr Left'),
          makeHfInput('footerCenter', 'Ftr Ctr'),
          makeHfInput('footerRight', 'Ftr Right')
        ),
        el('div', { class: 'rp-row-wrap' },
          ['{page}', '{total}', '{date}', '{file}'].map((tok) =>
            el('button', {
              type: 'button',
              class: 'rp-chip',
              onclick: () => {
                const k = local.hfLastField || 'footerCenter';
                hf[k] = (hf[k] || '') + tok;
                if (hfInputs[k]) { hfInputs[k].value = hf[k]; hfInputs[k].focus(); }
              },
            }, tok)
          )
        ),
        el('div', { class: 'rp-grid-3' },
          fieldRow('Size', el('input', { class: 'input rp-mono', type: 'number', min: 6, max: 24, value: hf.fontSize, oninput: (e) => { hf.fontSize = Number(e.target.value) || 9; } })),
          fieldRow('Margin', el('input', { class: 'input rp-mono', type: 'number', min: 6, max: 96, value: hf.margin, oninput: (e) => { hf.margin = Number(e.target.value) || 24; } })),
          fieldRow('Pages', el('input', { class: 'input rp-mono', value: hf.pages, oninput: (e) => { hf.pages = e.target.value; } }))
        ),
        el('button', {
          class: 'btn btn-primary rp-btn-sm rp-w-full',
          onclick: async () => {
            try {
              const res = await api('/api/edit/header_footer', {
                method: 'POST',
                body: JSON.stringify({ ...hf, pages: hf.pages.trim() || 'all' }),
              });
              applyDoc(res, 'Headers & footers applied');
            } catch (err) {
              toast(`Header/footer failed: ${err.message}`, 'err');
            }
          },
        }, 'Apply Headers & Footers')
      )
    ));

    // 4e. Color / Export Modes
    const modes = [
      { id: 'ink-saver', label: 'Ink-Saver', desc: 'Lighten dark fills for economical printing' },
      { id: 'grayscale', label: 'Grayscale', desc: 'Convert colors to neutral luminance' },
      { id: 'dark-invert', label: 'Dark-Invert', desc: 'Invert page luminance for dark PDF export' },
      { id: 'sepia', label: 'Sepia', desc: 'Warm archival paper tone shift' },
    ];
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Color & Export Modes'),
      el('div', { class: 'rp-grid-2' },
        modes.map((m) => el('button', {
          type: 'button',
          class: 'btn rp-btn-sm',
          style: 'flex-direction:column;align-items:flex-start;text-align:left;padding:7px!important;height:auto',
          title: m.desc,
          onclick: async () => {
            try {
              const res = await api('/api/edit/theme_export', {
                method: 'POST',
                body: JSON.stringify({ mode: m.id }),
              });
              applyDoc(res, `Applied ${m.label} mode`);
            } catch (err) {
              toast(`${m.label} failed: ${err.message}`, 'err');
            }
          },
        },
          el('span', { style: 'font-weight:600;font-size:11px' }, m.label),
          el('span', { class: 'rp-note', style: 'font-size:9px;margin-top:2px' }, m.desc)
        ))
      )
    ));
  }

  async function runSearch() {
    if (!state().doc) return;
    const q = (local.searchQuery || '').trim();
    if (!q) {
      clearSearch();
      return;
    }
    try {
      const res = await api(`/api/search?q=${encodeURIComponent(q)}&case=${local.searchCase ? 1 : 0}`);
      state().searchMatches = Array.isArray(res.matches) ? res.matches : [];
      local.searchIndex = 0;
      if (R() && typeof R().renderHighlights === 'function') R().renderHighlights();
      if (state().searchMatches.length && R() && typeof R().goToPage === 'function') {
        R().goToPage(state().searchMatches[0].page);
      }
      renderRightEdit();
    } catch (err) {
      toast(`Search failed: ${err.message}`, 'err');
    }
  }

  function jumpSearchMatch(delta) {
    const matches = state().searchMatches || [];
    if (!matches.length) return;
    local.searchIndex = (local.searchIndex + delta + matches.length) % matches.length;
    const m = matches[local.searchIndex];
    if (R() && typeof R().goToPage === 'function') R().goToPage(m.page);
    if (R() && typeof R().renderHighlights === 'function') R().renderHighlights();
    renderRightEdit();
  }

  function clearSearch() {
    local.searchQuery = '';
    local.searchIndex = 0;
    state().searchMatches = [];
    if (R() && typeof R().renderHighlights === 'function') R().renderHighlights();
    renderRightEdit();
  }

  // ── 5. #right-page ──────────────────────────────────────────────────────────
  async function pageRotate(pages, degrees) {
    try {
      const res = await api('/api/pages/rotate', { method: 'POST', body: JSON.stringify({ pages, degrees }) });
      applyDoc(res, `Rotated ${pages} by ${degrees}°`);
    } catch (err) { toast(`Rotate failed: ${err.message}`, 'err'); }
  }

  async function pageDuplicate(pages) {
    try {
      const res = await api('/api/pages/duplicate', { method: 'POST', body: JSON.stringify({ pages }) });
      applyDoc(res, `Duplicated ${pages}`);
    } catch (err) { toast(`Duplicate failed: ${err.message}`, 'err'); }
  }

  async function pageDelete(pages) {
    try {
      const res = await api('/api/pages/delete', { method: 'POST', body: JSON.stringify({ pages }) });
      getSelectedSet().clear();
      applyDoc(res, `Deleted ${pages}`);
    } catch (err) { toast(`Delete failed: ${err.message}`, 'err'); }
  }

  async function pageExtract(pages) {
    try {
      const res = await apiRaw('/api/pages/extract', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ pages }),
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const ct = res.headers.get('content-type') || '';
      const name = `${baseName(state().doc && state().doc.name)}-p${pages.replace(/[^0-9,-]/g, '_')}.pdf`;
      if (ct.includes('application/json')) {
        const j = await res.json();
        if (!j.ok) throw new Error((j.error && j.error.message) || 'Extract failed');
        const bin = atob(j.base64);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
        downloadBlob(new Blob([bytes], { type: 'application/pdf' }), j.filename || name);
      } else {
        const blob = await res.blob();
        downloadBlob(blob, name);
      }
      toast(`Extracted pages ${pages}`, 'ok');
    } catch (err) {
      toast(`Extract failed: ${err.message}`, 'err');
    }
  }

  function renderRightPage() {
    const host = document.getElementById('right-page');
    if (!host) return;
    clear(host);

    const doc = state().doc;
    if (!doc) {
      host.appendChild(emptyState('Page Architect', 'Open a PDF to rotate, merge, interleave, crop, impose, or remove blanks.'));
      return;
    }

    const sel = getSelectedSet();
    const curPage = Number(state().page) || 1;
    const specIn = el('input', {
      class: 'input rp-mono',
      value: local.pageSpec,
      placeholder: 'all, odd, even, last, 1-3,5',
      oninput: (e) => { local.pageSpec = e.target.value; },
    });
    const setSpec = (val) => {
      local.pageSpec = val;
      specIn.value = val;
    };

    // 5a. Range & Quick Ops
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Page Range & Actions'),
      el('div', { class: 'rp-stack' },
        specIn,
        el('div', { class: 'rp-row-wrap' },
          ['all', 'odd', 'even', 'last'].map((v) => el('button', { type: 'button', class: 'rp-chip', onclick: () => setSpec(v) }, v)),
          el('button', { type: 'button', class: 'rp-chip', onclick: () => setSpec(String(curPage)) }, `cur:${curPage}`),
          sel.size ? el('button', { type: 'button', class: 'rp-chip is-active', onclick: () => setSpec(buildRangeFromSet(sel)) }, `sel:${sel.size}`) : null
        ),
        el('div', { class: 'rp-grid-3' },
          el('button', { class: 'btn rp-btn-xs', onclick: () => pageRotate(local.pageSpec || 'all', -90) }, icon('rotL', 11), ' -90°'),
          el('button', { class: 'btn rp-btn-xs', onclick: () => pageRotate(local.pageSpec || 'all', 90) }, icon('rotR', 11), ' +90°'),
          el('button', { class: 'btn rp-btn-xs', onclick: () => pageRotate(local.pageSpec || 'all', 180) }, '180°')
        ),
        el('div', { class: 'rp-grid-2' },
          el('button', {
            class: 'btn rp-btn-xs',
            onclick: async () => {
              try {
                const res = await api('/api/pages/reverse', { method: 'POST', body: JSON.stringify({}) });
                applyDoc(res, 'Reversed page order');
              } catch (err) { toast(`Reverse failed: ${err.message}`, 'err'); }
            },
          }, 'Reverse All'),
          el('button', { class: 'btn rp-btn-xs', onclick: () => pageDuplicate(local.pageSpec || String(curPage)) }, icon('dup', 11), ' Duplicate')
        ),
        el('div', { class: 'rp-grid-2' },
          el('button', { class: 'btn rp-btn-xs', onclick: () => pageExtract(local.pageSpec || 'all') }, icon('download', 11), ' Extract PDF'),
          el('button', { class: 'btn btn-danger rp-btn-xs', onclick: () => pageDelete(local.pageSpec || String(curPage)) }, icon('trash', 11), ' Delete')
        )
      )
    ));

    // 5b. Insert Template Page
    const tplSel = el('select', { class: 'select', onchange: (e) => { local.insertTemplate = e.target.value; } },
      ['blank', 'lined', 'grid', 'dot', 'cornell'].map((t) => el('option', { value: t, selected: local.insertTemplate === t }, t.charAt(0).toUpperCase() + t.slice(1)))
    );
    const szSel = el('select', { class: 'select', onchange: (e) => { local.insertSize = e.target.value; } },
      ['letter', 'a4', 'legal', 'a3'].map((t) => el('option', { value: t, selected: local.insertSize === t }, t.toUpperCase()))
    );
    const posSel = el('select', { class: 'select', onchange: (e) => { local.insertWhere = e.target.value; } },
      el('option', { id: 'rp-insert-pos-current', value: 'current', selected: local.insertWhere === 'current' }, `After current (p.${curPage})`),
      el('option', { value: 'end', selected: local.insertWhere === 'end' }, `At end (p.${doc.pageCount})`),
      el('option', { value: 'start', selected: local.insertWhere === 'start' }, 'At beginning (0)')
    );
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Insert Template Page'),
      el('div', { class: 'rp-stack' },
        el('div', { class: 'rp-grid-2' }, fieldRow('Template', tplSel), fieldRow('Size', szSel)),
        el('div', { class: 'rp-grid-2' },
          fieldRow('Count', el('input', { class: 'input rp-mono', type: 'number', min: 1, max: 100, value: local.insertCount, oninput: (e) => { local.insertCount = Math.min(100, Math.max(1, Number(e.target.value) || 1)); } })),
          fieldRow('Position', posSel)
        ),
        el('button', {
          class: 'btn btn-primary rp-btn-sm rp-w-full',
          onclick: async () => {
            const after = local.insertWhere === 'start' ? 0 : local.insertWhere === 'end' ? (doc.pageCount || 0) : curPage;
            try {
              const res = await api('/api/pages/insert', {
                method: 'POST',
                body: JSON.stringify({ after, count: local.insertCount, template: local.insertTemplate, size: local.insertSize }),
              });
              applyDoc(res, `Inserted ${local.insertCount} ${local.insertTemplate} page(s)`);
            } catch (err) { toast(`Insert failed: ${err.message}`, 'err'); }
          },
        }, 'Insert Page(s)')
      )
    ));

    // 5c. Merge / Interleave Duplex Scans
    const mergeLabel = el('span', { class: 'rp-note rp-truncate' }, local.mergeFile ? local.mergeFile.name : 'No PDF selected');
    const mergeInput = el('input', {
      id: 'rp-merge-file',
      type: 'file',
      accept: '.pdf,application/pdf',
      style: 'display:none',
      onchange: (e) => {
        local.mergeFile = e.target.files && e.target.files[0] ? e.target.files[0] : null;
        mergeLabel.textContent = local.mergeFile ? `${local.mergeFile.name} (${fmtBytes(local.mergeFile.size)})` : 'No PDF selected';
      },
    });
    const mergePosSel = el('select', { class: 'select', onchange: (e) => { local.mergePos = e.target.value; } },
      el('option', { value: 'end', selected: local.mergePos === 'end' }, 'Append at end'),
      el('option', { value: 'start', selected: local.mergePos === 'start' }, 'Prepend at start'),
      el('option', { value: 'interleave', selected: local.mergePos === 'interleave' }, 'Interleave (A1, B1, A2, B2)'),
      el('option', { value: 'interleave_rev', selected: local.mergePos === 'interleave_rev' }, 'Interleave Duplex Rev (A1, Bn...)')
    );
    host.appendChild(el('div', { class: 'section', dataset: { key: 'merge' } },
      el('div', { class: 'section-title' }, 'Merge / Interleave Duplex'),
      el('div', { class: 'rp-stack' },
        mergeInput,
        el('div', { class: 'rp-row' },
          el('button', { class: 'btn rp-btn-sm', onclick: () => mergeInput.click() }, icon('upload', 12), ' Pick PDF'),
          mergeLabel
        ),
        fieldRow('Mode', mergePosSel),
        el('button', {
          class: 'btn btn-primary rp-btn-sm rp-w-full',
          onclick: async () => {
            if (!local.mergeFile) { mergeInput.click(); return; }
            try {
              const buf = await local.mergeFile.arrayBuffer();
              const res = await apiRaw(`/api/pages/merge?position=${encodeURIComponent(local.mergePos)}`, {
                method: 'POST',
                headers: { 'Content-Type': 'application/pdf' },
                body: buf,
              });
              const data = await res.json();
              if (!res.ok || !data.ok) throw new Error((data.error && data.error.message) || `HTTP ${res.status}`);
              local.mergeFile = null;
              applyDoc(data, `Merged PDF (${local.mergePos})`);
            } catch (err) { toast(`Merge failed: ${err.message}`, 'err'); }
          },
        }, 'Merge / Interleave')
      )
    ));

    // 5d. Auto-Crop & Resize
    const resizeSel = el('select', { class: 'select', onchange: (e) => { local.resizeTarget = e.target.value; } },
      ['a4', 'letter', 'legal', 'a3', 'a5'].map((s) => el('option', { value: s, selected: local.resizeTarget === s }, s.toUpperCase()))
    );
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Auto-Crop & Normalize Size'),
      el('div', { class: 'rp-stack' },
        el('div', { class: 'rp-row' },
          fieldRow('Margin (pt)', el('input', { class: 'input rp-mono', type: 'number', min: 0, max: 120, value: local.cropMargin, style: 'width:80px', oninput: (e) => { local.cropMargin = Number(e.target.value) || 0; } })),
          el('button', {
            class: 'btn rp-btn-sm',
            style: 'align-self:flex-end;flex:1',
            onclick: async () => {
              try {
                const res = await api('/api/pages/crop', {
                  method: 'POST',
                  body: JSON.stringify({ pages: local.pageSpec || 'all', mode: 'auto', marginPt: local.cropMargin }),
                });
                applyDoc(res, 'Auto-cropped margins');
              } catch (err) { toast(`Crop failed: ${err.message}`, 'err'); }
            },
          }, 'Auto-Crop Margins')
        ),
        el('div', { class: 'rp-row' },
          el('div', { style: 'flex:1' }, resizeSel),
          el('button', {
            class: 'btn rp-btn-sm',
            onclick: async () => {
              try {
                const res = await api('/api/pages/resize', {
                  method: 'POST',
                  body: JSON.stringify({ pages: local.pageSpec || 'all', size: local.resizeTarget }),
                });
                applyDoc(res, `Resized to ${local.resizeTarget.toUpperCase()}`);
              } catch (err) { toast(`Resize failed: ${err.message}`, 'err'); }
            },
          }, 'Normalize Size')
        )
      )
    ));

    // 5e. N-up Imposition & Saddle-Stitch Booklet
    const nupGridSel = el('select', { class: 'select', onchange: (e) => { local.nupGrid = e.target.value; } },
      [['2x1', '2×1'], ['2x2', '2×2'], ['3x3', '3×3']].map(([v, l]) => el('option', { value: v, selected: local.nupGrid === v }, l))
    );
    const nupSzSel = el('select', { class: 'select', onchange: (e) => { local.nupSize = e.target.value; } },
      ['letter', 'a4'].map((s) => el('option', { value: s, selected: local.nupSize === s }, s.toUpperCase()))
    );
    const bkSzSel = el('select', { class: 'select', onchange: (e) => { local.bookletSize = e.target.value; } },
      ['letter', 'a4'].map((s) => el('option', { value: s, selected: local.bookletSize === s }, s.toUpperCase()))
    );
    host.appendChild(el('div', { class: 'section', 'data-adv-section': 'imposition' },
      el('div', { class: 'section-title' }, 'Imposition & Booklet'),
      el('div', { class: 'rp-stack' },
        el('div', { class: 'rp-grid-3' },
          fieldRow('Grid', nupGridSel),
          fieldRow('Sheet', nupSzSel),
          fieldRow('Gap', el('input', { class: 'input rp-mono', type: 'number', min: 0, max: 64, value: local.nupMargin, oninput: (e) => { local.nupMargin = Number(e.target.value) || 0; } }))
        ),
        el('button', {
          class: 'btn rp-btn-sm rp-w-full',
          onclick: async () => {
            try {
              const res = await api('/api/pages/nup', {
                method: 'POST',
                body: JSON.stringify({ grid: local.nupGrid, size: local.nupSize, margin: local.nupMargin }),
              });
              applyDoc(res, `Built ${local.nupGrid} N-up imposition`);
            } catch (err) { toast(`N-up failed: ${err.message}`, 'err'); }
          },
        }, 'Build N-up Sheet'),
        el('div', { class: 'rp-row', style: 'margin-top:4px' },
          el('div', { style: 'flex:1' }, bkSzSel),
          el('button', {
            class: 'btn rp-btn-sm',
            onclick: async () => {
              try {
                const res = await api('/api/pages/booklet', {
                  method: 'POST',
                  body: JSON.stringify({ size: local.bookletSize }),
                });
                applyDoc(res, 'Built saddle-stitch booklet');
              } catch (err) { toast(`Booklet failed: ${err.message}`, 'err'); }
            },
          }, 'Saddle-Stitch Booklet')
        )
      )
    ));

    // 5f. Detect / Remove Blank Pages
    const blanksBox = el('div', { class: 'section', 'data-adv-section': 'imposition', dataset: { key: 'blanks' } },
      el('div', { class: 'section-title' }, 'Blank Pages & Split Segments'),
      el('div', { class: 'rp-stack' },
        el('div', { class: 'rp-row' },
          fieldRow('White Threshold', el('input', { class: 'input rp-mono', type: 'number', step: '0.001', min: 0.9, max: 1.0, value: local.blankThreshold, style: 'width:92px', oninput: (e) => { local.blankThreshold = Number(e.target.value) || 0.992; } })),
          el('button', { class: 'btn rp-btn-sm', style: 'align-self:flex-end;flex:1', onclick: detectBlanks }, 'Scan Blanks')
        )
      )
    );
    if (local.blanks) {
      const bl = local.blanks.blanks || [];
      const segs = local.blanks.segments || [];
      const out = el('div', { class: 'rp-feedback rp-stack', style: 'margin-top:6px' },
        el('div', { class: 'rp-between' },
          el('span', { class: 'rp-mono', style: 'font-size:10px;font-weight:600' }, bl.length ? `${bl.length} blank page(s)` : 'No blank pages detected'),
          bl.length ? el('button', {
            class: 'btn btn-danger rp-btn-xs',
            onclick: async () => {
              try {
                const res = await api('/api/pages/split_blanks', {
                  method: 'POST',
                  body: JSON.stringify({ threshold: local.blankThreshold, remove: true }),
                });
                local.blanks = null;
                applyDoc(res, `Removed ${bl.length} blank page(s)`);
              } catch (err) { toast(`Remove blanks failed: ${err.message}`, 'err'); }
            },
          }, 'Remove Blanks') : null
        ),
        bl.length ? el('div', { class: 'rp-row-wrap' },
          bl.map((pn) => el('button', { class: 'rp-chip', onclick: () => R() && R().goToPage && R().goToPage(pn) }, `p.${pn}`))
        ) : null,
        segs.length ? el('div', { class: 'rp-stack', style: 'gap:3px' },
          el('div', { class: 'rp-label' }, 'Suggested Segments'),
          segs.map((sg) => el('div', { class: 'kv-row' },
            el('span', null, sg.label || sg.range),
            el('span', { class: 'rp-mono', style: 'font-size:10px' }, `${sg.range} (${sg.pageCount}p)`)
          ))
        ) : null
      );
      blanksBox.appendChild(out);
    }
    host.appendChild(blanksBox);
  }

  async function detectBlanks() {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    try {
      const res = await api('/api/pages/split_blanks', {
        method: 'POST',
        body: JSON.stringify({ threshold: local.blankThreshold }),
      });
      local.blanks = res;
      renderRightPage();
      toast(`Found ${(res.blanks || []).length} blank page(s)`, 'info');
    } catch (err) {
      toast(`Blank scan failed: ${err.message}`, 'err');
    }
  }

  // ── 6. #right-data ──────────────────────────────────────────────────────────
  function renderRightData() {
    const host = document.getElementById('right-data');
    if (!host) return;
    clear(host);

    const doc = state().doc;
    if (!doc) {
      host.appendChild(emptyState('Data & Forms', 'Open a PDF to extract tables, inspect images/fonts/links, manage attachments, or fill forms.'));
      return;
    }

    host.appendChild(el('div', { class: 'rp-toolbar' },
      el('span', { class: 'rp-mono', style: 'font-size:10px;color:var(--ink-2,#787872)' }, 'INVENTORIES & FORMS'),
      el('button', { class: 'btn rp-btn-xs', onclick: () => { ensureDataInventories(true); } }, icon('refresh', 11), ' Refresh')
    ));

    // 6a. Tables Extractor
    const scopeSel = el('select', { class: 'select', onchange: (e) => { local.tableScope = e.target.value; } },
      el('option', { value: '0', selected: local.tableScope === '0' }, 'All pages'),
      el('option', { value: String(state().page || 1), selected: local.tableScope !== '0' }, `Current (p.${state().page || 1})`)
    );
    const tblSec = el('div', { class: 'section', dataset: { key: 'tables' } },
      el('div', { class: 'section-title' }, 'Tables Extractor'),
      el('div', { class: 'rp-row', style: 'margin-bottom:6px' },
        el('div', { style: 'flex:1' }, scopeSel),
        el('button', { class: 'btn btn-primary rp-btn-sm', onclick: extractTables }, 'Extract Tables')
      )
    );
    if (local.tables !== null) {
      if (!local.tables.length) {
        tblSec.appendChild(el('div', { class: 'rp-note' }, 'No structured tables detected.'));
      } else {
        local.tables.forEach((t, ti) => {
          const rows = Array.isArray(t.rows) ? t.rows : [];
          const tbl = el('table', { class: 'rp-table' },
            rows.length ? el('thead', null, el('tr', null, rows[0].map((c) => el('th', null, c)))) : null,
            el('tbody', null, rows.slice(1).map((r) => el('tr', null, r.map((c) => el('td', null, c)))))
          );
          tblSec.appendChild(el('div', { class: 'rp-stack', style: 'margin-top:8px' },
            el('div', { class: 'rp-between' },
              el('span', { class: 'rp-mono', style: 'font-size:10px;font-weight:600' }, `Table ${ti + 1} · p.${t.page} (${rows.length}r)`),
              el('div', { class: 'rp-row-wrap' },
                el('button', { class: 'btn rp-btn-xs', onclick: () => downloadBlob(new Blob([t.csv || ''], { type: 'text/csv' }), `table-p${t.page}-${ti + 1}.csv`) }, 'CSV'),
                el('button', { class: 'btn rp-btn-xs', onclick: () => downloadBlob(new Blob([t.tsv || ''], { type: 'text/tab-separated-values' }), `table-p${t.page}-${ti + 1}.tsv`) }, 'TSV'),
                el('button', { class: 'btn rp-btn-xs', onclick: () => copyText(t.markdown || '', 'Markdown table copied') }, 'MD'),
                el('button', { class: 'btn rp-btn-xs', onclick: () => copyText(JSON.stringify(rows, null, 2), 'JSON copied') }, 'JSON')
              )
            ),
            el('div', { class: 'table-wrap', style: 'max-height:180px;overflow:auto;border:1px solid var(--border,rgba(128,128,120,.2))' }, tbl)
          ));
        });
      }
    }
    host.appendChild(tblSec);

    // 6b. Images Inventory
    const imgs = local.images || [];
    host.appendChild(el('div', { class: 'section', dataset: { key: 'images' } },
      el('div', { class: 'section-title' }, `Images (${local.images ? imgs.length : '…'})`),
      !local.images ? el('div', { class: 'rp-note' }, 'Loading...') :
      !imgs.length ? el('div', { class: 'rp-note' }, 'No embedded raster images.') :
      el('div', { class: 'table-wrap', style: 'max-height:150px;overflow:auto;border:1px solid var(--border,rgba(128,128,120,.2))' },
        el('table', { class: 'rp-table' },
          el('thead', null, el('tr', null, el('th', null, 'Pg'), el('th', null, 'Dims'), el('th', null, 'Color'), el('th', null, 'Enc'), el('th', null, 'Size'))),
          el('tbody', null, imgs.map((im) => el('tr', {
            class: 'is-click',
            onclick: () => R() && R().goToPage && R().goToPage(im.page || 1),
          },
            el('td', { class: 'rp-mono' }, String(im.page || 1)),
            el('td', { class: 'rp-mono' }, `${im.width}×${im.height}`),
            el('td', null, im.color || '—'),
            el('td', { class: 'rp-mono' }, im.enc || '—'),
            el('td', { class: 'rp-mono' }, im.size ? fmtBytes(im.size) : '—')
          )))
        )
      )
    ));

    // 6c. Attachments Manager
    const atts = local.attachments || [];
    const attInput = el('input', {
      type: 'file',
      style: 'display:none',
      onchange: async (e) => {
        const file = e.target.files && e.target.files[0];
        if (!file) return;
        try {
          const buf = await file.arrayBuffer();
          const res = await apiRaw(`/api/data/attachments/add?name=${encodeURIComponent(file.name)}`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/octet-stream' },
            body: buf,
          });
          const data = await res.json();
          if (!res.ok || !data.ok) throw new Error((data.error && data.error.message) || `HTTP ${res.status}`);
          local.attachments = null;
          applyDoc(data, `Attached ${file.name}`);
        } catch (err) { toast(`Attach failed: ${err.message}`, 'err'); }
      },
    });
    host.appendChild(el('div', { class: 'section', dataset: { key: 'attachments' } },
      el('div', { class: 'rp-between', style: 'margin-bottom:6px' },
        el('div', { class: 'section-title' }, `Attachments (${local.attachments ? atts.length : '…'})`),
        el('button', { class: 'btn rp-btn-xs', onclick: () => attInput.click() }, icon('upload', 11), ' Attach')
      ),
      attInput,
      !local.attachments ? el('div', { class: 'rp-note' }, 'Loading...') :
      !atts.length ? el('div', { class: 'rp-note' }, 'No embedded file attachments.') :
      el('div', { class: 'rp-list-scroll' },
        atts.map((a) => el('div', { class: 'rp-list-row' },
          el('div', { style: 'min-width:0;flex:1' },
            el('div', { class: 'rp-truncate rp-mono', style: 'font-size:11px' }, a.name),
            el('div', { class: 'rp-mono', style: 'font-size:9px;color:var(--ink-2,#787872)' }, fmtBytes(a.size))
          ),
          el('div', { class: 'rp-row' },
            el('button', {
              class: 'icon-btn',
              title: 'Download',
              onclick: async () => {
                try {
                  const res = await apiRaw(`/api/data/attachments/get?name=${encodeURIComponent(a.name)}`);
                  if (!res.ok) throw new Error(`HTTP ${res.status}`);
                  downloadBlob(await res.blob(), a.name);
                } catch (err) { toast(`Download failed: ${err.message}`, 'err'); }
              },
            }, icon('download', 12)),
            el('button', {
              class: 'icon-btn',
              title: 'Remove',
              onclick: async () => {
                try {
                  const res = await api('/api/data/attachments/remove', { method: 'POST', body: JSON.stringify({ name: a.name }) });
                  local.attachments = null;
                  applyDoc(res, `Removed ${a.name}`);
                } catch (err) { toast(`Remove failed: ${err.message}`, 'err'); }
              },
            }, icon('trash', 12))
          )
        ))
      )
    ));

    // 6d. Links / URIs
    const links = local.links || [];
    host.appendChild(el('div', { class: 'section', dataset: { key: 'links' } },
      el('div', { class: 'section-title' }, `Links / URIs (${local.links ? links.length : '…'})`),
      !local.links ? el('div', { class: 'rp-note' }, 'Loading...') :
      !links.length ? el('div', { class: 'rp-note' }, 'No hyperlinks found.') :
      el('div', { class: 'rp-list-scroll' },
        links.map((lk) => {
          const href = safeUrl(lk.uri);
          return el('div', { class: 'rp-list-row' },
            el('button', {
              class: 'rp-chip rp-btn-xs',
              onclick: () => R() && R().goToPage && R().goToPage(lk.page || 1),
            }, `p.${lk.page || 1}`),
            href
              ? el('a', { href, target: '_blank', rel: 'noopener noreferrer', class: 'rp-truncate rp-mono', style: 'flex:1;min-width:0;font-size:10px;color:var(--accent,#D94E28)' }, lk.uri)
              : el('span', { class: 'rp-truncate rp-mono', style: 'flex:1;min-width:0;font-size:10px' }, lk.uri || '')
          );
        })
      )
    ));

    // 6e. Fonts Inventory
    const fonts = local.fonts || [];
    host.appendChild(el('div', { class: 'section', dataset: { key: 'fonts' } },
      el('div', { class: 'section-title' }, `Fonts (${local.fonts ? fonts.length : '…'})`),
      !local.fonts ? el('div', { class: 'rp-note' }, 'Loading...') :
      !fonts.length ? el('div', { class: 'rp-note' }, 'No fonts listed.') :
      el('div', { class: 'table-wrap', style: 'max-height:170px;overflow:auto;border:1px solid var(--border,rgba(128,128,120,.2))' },
        el('table', { class: 'rp-table' },
          el('thead', null, el('tr', null, el('th', null, 'Name'), el('th', null, 'Type'), el('th', null, 'Flags'), el('th', null, 'Obj'))),
          el('tbody', null, fonts.map((f) => el('tr', null,
            el('td', { class: 'rp-mono', style: 'font-size:10px' }, f.name || '—'),
            el('td', { style: 'font-size:10px' }, f.type || '—'),
            el('td', null,
              el('span', { class: `badge ${f.embedded ? 'rp-sev-pass' : 'rp-sev-warn'}`, style: 'margin-right:3px' }, f.embedded ? 'EMB' : 'STD'),
              f.subset ? el('span', { class: 'badge' }, 'SUB') : null
            ),
            el('td', { class: 'rp-mono' }, f.objectId ? el('button', {
              class: 'rp-dict-ref',
              onclick: () => { if (window.RustyXray && window.RustyXray.inspectObject) window.RustyXray.inspectObject(f.objectId); },
            }, `${f.objectId} R`) : '—')
          )))
        )
      )
    ));

    // 6f. AcroForm Builder / Filler
    const forms = local.forms || [];
    const formSec = el('div', { class: 'section', dataset: { key: 'forms' } },
      el('div', { class: 'section-title' }, `AcroForms (${local.forms ? forms.length : '…'})`)
    );
    if (!local.forms) {
      formSec.appendChild(el('div', { class: 'rp-note' }, 'Loading...'));
    } else if (!forms.length) {
      formSec.appendChild(el('div', { class: 'rp-note' }, 'No interactive form fields detected.'));
    } else {
      const fStack = el('div', { class: 'rp-stack' });
      forms.forEach((f) => {
        const curVal = Object.prototype.hasOwnProperty.call(local.formDraft, f.name) ? local.formDraft[f.name] : (f.value ?? '');
        let ctrl;
        if (Array.isArray(f.options) && f.options.length) {
          ctrl = el('select', { class: 'select', onchange: (e) => { local.formDraft[f.name] = e.target.value; } },
            f.options.map((opt) => el('option', { value: opt, selected: String(curVal) === String(opt) }, opt))
          );
        } else if (String(f.type || '').toLowerCase().includes('btn') || String(f.type || '').toLowerCase().includes('check')) {
          const isOn = curVal === true || /^(yes|on|true|1)$/i.test(String(curVal));
          ctrl = el('label', { class: 'rp-toggle' },
            el('input', { type: 'checkbox', checked: isOn, onchange: (e) => { local.formDraft[f.name] = e.target.checked ? 'Yes' : 'Off'; } }),
            isOn ? 'Checked' : 'Unchecked'
          );
        } else {
          ctrl = el('input', { class: 'input', value: String(curVal), oninput: (e) => { local.formDraft[f.name] = e.target.value; } });
        }
        fStack.appendChild(el('div', { class: 'rp-stack', style: 'gap:2px' },
          el('div', { class: 'rp-between' },
            el('span', { class: 'rp-label' }, `${f.name} (${f.type || 'Tx'})`),
            f.page ? el('button', { class: 'rp-chip rp-btn-xs', onclick: () => R() && R().goToPage && R().goToPage(f.page) }, `p.${f.page}`) : null
          ),
          ctrl
        ));
      });
      fStack.appendChild(el('div', { class: 'rp-grid-2' },
        el('button', { class: 'btn btn-primary rp-btn-sm', onclick: () => submitForms(false) }, 'Fill Form'),
        el('button', { class: 'btn rp-btn-sm', onclick: () => submitForms(true) }, 'Fill & Flatten')
      ));
      fStack.appendChild(el('button', {
        class: 'btn btn-ghost rp-btn-xs rp-w-full',
        onclick: async () => {
          try {
            const res = await api('/api/forms/flatten', { method: 'POST', body: JSON.stringify({}) });
            applyDoc(res, 'Flattened all form fields');
          } catch (err) { toast(`Flatten failed: ${err.message}`, 'err'); }
        },
      }, 'Flatten Existing Fields Only'));
      formSec.appendChild(fStack);
    }
    host.appendChild(formSec);
  }

  async function extractTables() {
    if (!state().doc) return;
    try {
      const res = await api(`/api/data/tables?page=${encodeURIComponent(local.tableScope || '0')}`);
      local.tables = Array.isArray(res.tables) ? res.tables : [];
      renderRightData();
      toast(`Found ${local.tables.length} table(s)`, 'info');
    } catch (err) {
      toast(`Table extraction failed: ${err.message}`, 'err');
    }
  }

  async function extractTablesCsv() {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    if (R() && typeof R().toggleRightTab === 'function') R().toggleRightTab('data');
    local.tableScope = '0';
    await extractTables();
    if (local.tables && local.tables.length) {
      const combined = local.tables.map((t, i) => `# Table ${i + 1} (page ${t.page})\n${t.csv || ''}`).join('\n\n');
      downloadBlob(new Blob([combined], { type: 'text/csv' }), `${baseName(state().doc.name)}-tables.csv`);
    }
  }

  async function submitForms(flatten) {
    try {
      const res = await api('/api/forms/fill', {
        method: 'POST',
        body: JSON.stringify({ values: local.formDraft, flatten }),
      });
      local.forms = null;
      applyDoc(res, flatten ? 'Form filled and flattened' : 'Form fields updated');
    } catch (err) {
      toast(`Form fill failed: ${err.message}`, 'err');
    }
  }

  // ── 7. #right-protect ───────────────────────────────────────────────────────
  function renderRightProtect() {
    const host = document.getElementById('right-protect');
    if (!host) return;
    clear(host);

    const doc = state().doc;
    if (!doc) {
      host.appendChild(emptyState('Protect & Optimize', 'Open a PDF to hunt PII, burn-in redactions, scrub metadata, encrypt, or compress.'));
      return;
    }

    // 7a. PII Hunter & Burn-In Redactor
    const matches = Array.isArray(state().piiMatches) ? state().piiMatches : [];
    const piiSec = el('div', { class: 'section', dataset: { key: 'pii' } },
      el('div', { class: 'section-title' }, 'PII Hunter & Burn-In Redactor'),
      el('div', { class: 'rp-stack' },
        el('div', { class: 'rp-row-wrap' },
          PII_KINDS.map((k) => {
            const on = local.piiKinds.has(k.key);
            return el('button', {
              type: 'button',
              class: `rp-chip${on ? ' is-active' : ''}`,
              onclick: () => {
                if (local.piiKinds.has(k.key)) local.piiKinds.delete(k.key);
                else local.piiKinds.add(k.key);
                renderRightProtect();
              },
            }, k.label);
          })
        ),
        fieldRow('Custom Regex', el('input', {
          class: 'input rp-mono',
          placeholder: 'e.g. CASE-\\d{4}',
          value: local.piiCustomRegex,
          oninput: (e) => { local.piiCustomRegex = e.target.value; },
        })),
        fieldRow('Exemption Label (optional)', el('input', {
          class: 'input rp-mono',
          placeholder: 'e.g. (b)(6) or REDACTED',
          value: local.piiLabel,
          oninput: (e) => { local.piiLabel = e.target.value; },
        })),
        el('button', { class: 'btn btn-primary rp-btn-sm rp-w-full', onclick: runPiiScan }, 'Scan Document for PII'),
        el('div', { class: 'rp-note' }, 'True raster burn-in destroys underlying text so it cannot be extracted or searched.')
      )
    );

    if (matches.length) {
      const mList = el('div', { class: 'rp-list-scroll', style: 'margin-top:6px' });
      matches.forEach((m, idx) => {
        const mid = m.id !== undefined ? m.id : idx;
        const checked = local.piiSelected.has(mid);
        mList.appendChild(el('div', { class: 'rp-list-row' },
          el('input', {
            type: 'checkbox',
            checked,
            style: 'accent-color:#D94E28;margin:0',
            onchange: (e) => {
              if (e.target.checked) local.piiSelected.add(mid);
              else local.piiSelected.delete(mid);
            },
          }),
          el('div', {
            style: 'flex:1;min-width:0;cursor:pointer',
            onclick: () => R() && R().goToPage && R().goToPage(m.page || 1),
          },
            el('div', { class: 'rp-row' },
              el('span', { class: 'badge rp-sev-high' }, String(m.kind || 'pii').toUpperCase()),
              el('span', { class: 'rp-mono rp-truncate', style: 'font-size:10px' }, m.masked || m.value || '')
            ),
            el('div', { class: 'rp-mono', style: 'font-size:9px;color:var(--ink-2,#787872)' },
              `p.${m.page || 1} · conf ${Math.round((Number(m.confidence) || 1) * 100)}%`
            )
          )
        ));
      });
      piiSec.appendChild(mList);
      piiSec.appendChild(el('div', { class: 'rp-row-wrap', style: 'margin-top:6px' },
        el('button', {
          class: 'btn rp-btn-xs',
          onclick: () => {
            matches.forEach((m, idx) => local.piiSelected.add(m.id !== undefined ? m.id : idx));
            renderRightProtect();
          },
        }, 'Select All'),
        el('button', {
          class: 'btn rp-btn-xs',
          onclick: () => {
            local.piiSelected.clear();
            renderRightProtect();
          },
        }, 'Clear'),
        el('button', {
          class: 'btn rp-btn-xs',
          onclick: stageSelectedPii,
        }, 'Stage Selected'),
        el('button', {
          class: 'btn btn-danger rp-btn-xs',
          onclick: () => burnInPii(false),
        }, 'Burn-In Selected'),
        el('button', {
          class: 'btn btn-danger rp-btn-xs',
          onclick: () => burnInPii(true),
        }, `Redact All (${matches.length})`)
      ));
    }
    host.appendChild(piiSec);

    // 7b. Forensic Scrubber
    const sc = local.scrubOpts;
    const scrubSec = el('div', { class: 'section', dataset: { key: 'scrub' } },
      el('div', { class: 'section-title' }, 'Forensic Scrubber'),
      el('div', { class: 'rp-grid-2', style: 'margin-bottom:6px' },
        [
          ['metadata', 'Metadata'],
          ['xmp', 'XMP Stream'],
          ['actions', 'JS / Actions'],
          ['embedded', 'Embedded Files'],
          ['annotations', 'Annotations'],
          ['history', 'Incr. History'],
        ].map(([k, lbl]) => el('label', { class: 'rp-toggle' },
          el('input', { type: 'checkbox', checked: sc[k], onchange: (e) => { sc[k] = e.target.checked; } }),
          lbl
        ))
      ),
      el('button', {
        class: 'btn btn-primary rp-btn-sm rp-w-full',
        onclick: async () => {
          try {
            const res = await api('/api/security/scrub', { method: 'POST', body: JSON.stringify(sc) });
            local.scrubResult = res;
            applyDoc(res, `Scrubbed: risk ${res.beforeScore ?? '?'} → ${res.afterScore ?? '?'}`);
          } catch (err) { toast(`Scrub failed: ${err.message}`, 'err'); }
        },
      }, 'Scrub Document')
    );
    if (local.scrubResult) {
      const sr = local.scrubResult;
      scrubSec.appendChild(el('div', { class: 'rp-feedback', style: 'margin-top:6px' },
        el('div', { class: 'rp-mono', style: 'font-size:11px;font-weight:600' },
          `Risk Score: ${sr.beforeScore ?? '?'} → ${sr.afterScore ?? '?'}`
        ),
        Array.isArray(sr.removed) && sr.removed.length
          ? el('div', { class: 'rp-row-wrap', style: 'margin-top:4px' }, sr.removed.map((item) => el('span', { class: 'badge' }, item)))
          : el('div', { class: 'rp-note' }, 'Nothing additional removed.')
      ));
    }
    host.appendChild(scrubSec);

    // 7c. Metadata Editor
    const meta = (local.audit && local.audit.metadata) || {};
    const mDraft = {
      title: meta.title ?? doc.title ?? '',
      author: meta.author ?? doc.author ?? '',
      subject: meta.subject ?? doc.subject ?? '',
      keywords: meta.keywords ?? '',
      creator: meta.creator ?? doc.creator ?? '',
      producer: meta.producer ?? doc.producer ?? '',
      clearOthers: false,
    };
    host.appendChild(el('div', { class: 'section', dataset: { key: 'metadata' } },
      el('div', { class: 'section-title' }, 'Metadata Editor'),
      el('div', { class: 'rp-stack' },
        ['title', 'author', 'subject', 'keywords', 'creator', 'producer'].map((k) =>
          fieldRow(k, el('input', { class: 'input', value: mDraft[k], oninput: (e) => { mDraft[k] = e.target.value; } }))
        ),
        el('label', { class: 'rp-toggle' },
          el('input', { type: 'checkbox', onchange: (e) => { mDraft.clearOthers = e.target.checked; } }),
          'Clear other metadata keys'
        ),
        el('button', {
          class: 'btn rp-btn-sm rp-w-full',
          onclick: async () => {
            try {
              const res = await api('/api/security/metadata', { method: 'POST', body: JSON.stringify(mDraft) });
              applyDoc(res, 'Metadata updated');
            } catch (err) { toast(`Metadata save failed: ${err.message}`, 'err'); }
          },
        }, 'Save Metadata')
      )
    ));

    // 7d. AES-256 Encrypt / Decrypt
    const uPw = el('input', { class: 'input', type: 'password', placeholder: 'User password (required)' });
    const oPw = el('input', { class: 'input', type: 'password', placeholder: 'Owner password (optional)' });
    const allowPrint = el('input', { type: 'checkbox', checked: true });
    const allowCopy = el('input', { type: 'checkbox', checked: false });
    const allowMod = el('input', { type: 'checkbox', checked: false });
    const decPw = el('input', { class: 'input', type: 'password', placeholder: 'Password to decrypt' });

    host.appendChild(el('div', { class: 'section', dataset: { key: 'encrypt' } },
      el('div', { class: 'rp-between', style: 'margin-bottom:6px' },
        el('div', { class: 'section-title' }, 'AES-256 Encryption'),
        el('span', { class: `badge ${doc.encrypted ? 'rp-sev-warn' : ''}` }, doc.encrypted ? 'ENCRYPTED' : 'OPEN')
      ),
      el('div', { class: 'rp-stack' },
        uPw,
        oPw,
        el('div', { class: 'rp-row-wrap' },
          el('label', { class: 'rp-toggle' }, allowPrint, 'Print'),
          el('label', { class: 'rp-toggle' }, allowCopy, 'Copy'),
          el('label', { class: 'rp-toggle' }, allowMod, 'Modify')
        ),
        el('button', {
          class: 'btn rp-btn-sm rp-w-full',
          onclick: async () => {
            if (!uPw.value) return toast('Enter a user password', 'warn');
            try {
              const res = await api('/api/security/encrypt', {
                method: 'POST',
                body: JSON.stringify({
                  userPassword: uPw.value,
                  ownerPassword: oPw.value || undefined,
                  allowPrint: allowPrint.checked,
                  allowCopy: allowCopy.checked,
                  allowModify: allowMod.checked,
                }),
              });
              applyDoc(res, 'Encrypted with AES-256');
            } catch (err) { toast(`Encrypt failed: ${err.message}`, 'err'); }
          },
        }, 'Encrypt AES-256'),
        el('div', { class: 'rp-row', style: 'margin-top:4px' },
          el('div', { style: 'flex:1' }, decPw),
          el('button', {
            class: 'btn rp-btn-sm',
            onclick: async () => {
              if (!decPw.value) return toast('Enter password to decrypt', 'warn');
              try {
                const res = await api('/api/security/decrypt', {
                  method: 'POST',
                  body: JSON.stringify({ password: decPw.value }),
                });
                applyDoc(res, 'Document decrypted');
              } catch (err) { toast(`Decrypt failed: ${err.message}`, 'err'); }
            },
          }, 'Decrypt')
        )
      )
    ));

    // 7e. Optimization & Prepress Lab
    const prSel = el('select', { class: 'select', onchange: (e) => { local.compressPreset = e.target.value; } },
      [
        ['turbo', 'Turbo (Rust multi-core)'],
        ['lossless', 'Lossless Max (objstm)'],
        ['ebook', 'Balanced (150 dpi)'],
        ['screen', 'Small (72 dpi)'],
        ['printer', 'Print (300 dpi)'],
      ].map(([v, l]) => el('option', { value: v, selected: (local.compressPreset || 'turbo') === v }, l))
    );
    const optSec = el('div', { class: 'section', dataset: { key: 'optimize' } },
      el('div', { class: 'section-title' }, 'Optimization & Prepress Lab'),
      el('div', { class: 'rp-stack' },
        el('div', { class: 'rp-row' },
          el('div', { style: 'flex:1' }, prSel),
          el('button', { class: 'btn btn-primary rp-btn-sm', onclick: () => runCompress(local.compressPreset || 'turbo') }, 'Compress')
        ),
        local.compressResult ? el('div', { class: 'rp-feedback rp-mono', style: 'font-size:10px' },
          `${fmtBytes(local.compressResult.beforeBytes)} → ${fmtBytes(local.compressResult.afterBytes)} (${local.compressResult.savedPct >= 0 ? '-' : '+'}${Math.abs(Number(local.compressResult.savedPct || 0)).toFixed(1)}%)` +
          (local.compressResult.elapsedMs != null ? ` · ${Number(local.compressResult.elapsedMs).toFixed(1)} ms · ${Number(local.compressResult.throughputMBs || 0).toFixed(1)} MB/s` : '')
        ) : null,
        el('div', { class: 'rp-grid-3' },
          el('button', { class: 'btn rp-btn-xs', onclick: runLinearize }, 'Linearize'),
          el('button', { class: 'btn rp-btn-xs', onclick: runRepair }, 'Repair XRef'),
          el('button', { class: 'btn rp-btn-xs', onclick: runPdfa }, 'PDF/A-2b')
        )
      )
    );

    if (local.prepress) {
      const pp = local.prepress;
      optSec.appendChild(el('div', { class: 'rp-stack', style: 'margin-top:8px' },
        el('div', { class: 'rp-row-wrap' },
          el('span', { class: 'badge rp-mono' }, `PDF ${pp.pdfVersion || '?'}`),
          el('span', { class: `badge ${pp.linearized ? 'rp-sev-pass' : 'rp-sev-warn'}` }, pp.linearized ? 'LINEARIZED' : 'NOT LINEARIZED'),
          el('span', { class: `badge ${pp.tagged ? 'rp-sev-pass' : ''}` }, pp.tagged ? 'TAGGED' : 'UNTAGGED'),
          pp.mixedSizes ? el('span', { class: 'badge rp-sev-warn' }, 'MIXED SIZES') : null
        ),
        (pp.checks || []).map((c) => {
          const st = String(c.status || 'pass').toLowerCase();
          return el('div', { class: 'finding-row', style: 'padding:5px 0;border-bottom:1px solid var(--border,rgba(128,128,120,.14))' },
            el('div', { class: 'rp-row' },
              el('span', { class: `badge rp-sev-${st}` }, st.toUpperCase()),
              el('span', { style: 'font-size:11px;font-weight:600' }, c.title || '')
            ),
            c.detail ? el('div', { class: 'rp-note' }, c.detail) : null
          );
        })
      ));
    }
    host.appendChild(optSec);
  }

  async function runPiiScan() {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    try {
      const res = await api('/api/security/pii_scan', {
        method: 'POST',
        body: JSON.stringify({
          kinds: Array.from(local.piiKinds),
          customRegex: local.piiCustomRegex.trim() || undefined,
        }),
      });
      const matches = Array.isArray(res.matches) ? res.matches : [];
      state().piiMatches = matches;
      local.piiSelected = new Set(matches.map((m, i) => (m.id !== undefined ? m.id : i)));
      if (R() && typeof R().renderHighlights === 'function') R().renderHighlights();
      if (R() && typeof R().toggleRightTab === 'function') R().toggleRightTab('protect');
      renderRightProtect();
      if (matches.length && R() && typeof R().goToPage === 'function') R().goToPage(matches[0].page || 1);
      toast(`Found ${matches.length} PII match(es)`, matches.length ? 'warn' : 'ok');
    } catch (err) {
      toast(`PII scan failed: ${err.message}`, 'err');
    }
  }

  function stageSelectedPii() {
    const matches = state().piiMatches || [];
    const chosen = matches.filter((m, i) => local.piiSelected.has(m.id !== undefined ? m.id : i));
    if (!chosen.length) return toast('No PII matches selected', 'warn');
    if (!Array.isArray(state().pendingOverlays)) state().pendingOverlays = [];
    const label = local.piiLabel.trim();
    chosen.forEach((m) => {
      state().pendingOverlays.push({
        kind: 'redact_bar',
        page: m.page || 1,
        x: m.x,
        y: m.y,
        w: m.w,
        h: m.h,
        text: label,
        label,
        color: '#000000',
        opacity: 1,
        source: 'pii',
      });
    });
    if (window.RustyCanvas && typeof window.RustyCanvas.loadPageOverlays === 'function') window.RustyCanvas.loadPageOverlays();
    if (R() && typeof R().renderHighlights === 'function') R().renderHighlights();
    toast(`Staged ${chosen.length} redaction box(es) on canvas`, 'info');
  }

  async function burnInPii(all) {
    const matches = state().piiMatches || [];
    const chosen = all
      ? matches
      : matches.filter((m, i) => local.piiSelected.has(m.id !== undefined ? m.id : i));
    if (!chosen.length) return toast('Select PII matches to redact', 'warn');
    const label = local.piiLabel.trim();
    const boxes = chosen.map((m) => ({
      page: m.page || 1,
      x: Number(m.x) || 0,
      y: Number(m.y) || 0,
      w: Number(m.w) || 0,
      h: Number(m.h) || 0,
      label,
    }));
    try {
      const res = await api('/api/security/redact', {
        method: 'POST',
        body: JSON.stringify({ boxes, burnIn: true, dpi: 180, color: '#000000', labelColor: '#FFFFFF' }),
      });
      state().piiMatches = [];
      local.piiSelected.clear();
      if (Array.isArray(state().pendingOverlays)) {
        state().pendingOverlays = state().pendingOverlays.filter((o) => o.source !== 'pii');
      }
      applyDoc(res, `Burned in ${res.redactedCount ?? boxes.length} redaction(s)`);
    } catch (err) {
      toast(`Redaction failed: ${err.message}`, 'err');
    }
  }

  async function runCompress(preset = 'turbo', opts = {}) {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    try {
      const payload = {
        preset,
        dedupe: opts.dedupe !== undefined ? Boolean(opts.dedupe) : true,
        stripMeta: Boolean(opts.stripMeta),
      };
      const res = await api('/api/optimize/compress', { method: 'POST', body: JSON.stringify(payload) });
      local.compressResult = res;
      const ms = res.elapsedMs != null ? ` in ${Number(res.elapsedMs).toFixed(1)} ms` : '';
      applyDoc(res, `Compressed (${preset}): ${res.savedPct >= 0 ? '-' : '+'}${Math.abs(Number(res.savedPct || 0)).toFixed(1)}%${ms}`);
      return res;
    } catch (err) {
      toast(`Compress failed: ${err.message}`, 'err');
      return null;
    }
  }

  let compressModalState = { preset: 'turbo', dedupe: true, stripMeta: false, busy: false };

  function renderCompressModal() {
    const dlg = document.getElementById('modal-compress');
    if (!dlg) return;
    clear(dlg);
    const R = window.Rusty;
    const doc = state().doc;
    const presets = [
      ['turbo', 'Turbo', 'FASTEST · LOSSLESS', 'Pure-Rust in-memory parallel stream compression + SHA-256 deduplication across all CPU cores.'],
      ['lossless', 'Lossless Max', 'ZERO LOSS', 'Runs Rust Turbo + qpdf object-stream compaction & level-9 deflate, keeping the smaller output.'],
      ['ebook', 'Balanced', '150 DPI PARALLEL', 'Multi-core chunked image downsampling & duplicate-image collapse for sharp everyday sharing.'],
      ['screen', 'Small', '72 DPI PARALLEL', 'Aggressive parallel compression for email attachments and minimal file size.'],
      ['printer', 'Print', '300 DPI PARALLEL', 'High-resolution multi-core optimization retaining crisp print detail.'],
    ];

    const body = el('div', { class: 'dialog-body stack-md' },
      el('div', { style: 'display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:8px' },
        presets.map(([key, title, badge, desc]) => el('button', {
          type: 'button',
          class: `preset-card${compressModalState.preset === key ? ' selected' : ''}`,
          style: 'padding:10px 12px;gap:5px',
          onclick: () => {
            compressModalState.preset = key;
            renderCompressModal();
          },
        },
          el('div', { class: 'preset-card-top' },
            el('span', { style: 'font-size:13px;font-weight:600' }, title),
            el('span', { class: `preset-badge mono${key === 'turbo' ? '' : ' preset-badge-muted'}` }, badge)
          ),
          el('div', { style: 'font-size:11px;line-height:1.38;color:var(--ink-2)' }, desc)
        ))
      ),
      el('div', { style: 'border-top:1px solid var(--border);padding-top:8px;display:flex;flex-direction:column;gap:4px' },
        el('label', { class: 'setting-row', style: 'cursor:pointer;border-bottom:0;padding:2px 0' },
          el('span', null,
            el('span', null, 'Deduplicate identical streams'),
            el('span', { class: 'setting-row-sub mono' }, 'Merges repeated images, backgrounds & fonts via SHA-256')
          ),
          el('input', {
            type: 'checkbox',
            checked: compressModalState.dedupe,
            onchange: (e) => { compressModalState.dedupe = e.target.checked; },
          })
        ),
        el('label', { class: 'setting-row', style: 'cursor:pointer;border-bottom:0;padding:2px 0' },
          el('span', null,
            el('span', null, 'Strip bloat metadata'),
            el('span', { class: 'setting-row-sub mono' }, 'Removes /Info and XMP XML metadata packet')
          ),
          el('input', {
            type: 'checkbox',
            checked: compressModalState.stripMeta,
            onchange: (e) => { compressModalState.stripMeta = e.target.checked; },
          })
        )
      ),
      local.compressResult ? el('div', {
        class: 'rp-feedback rp-mono',
        style: 'padding:10px;border:1px solid var(--border-strong);background:var(--surface);display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:8px;font-size:10.5px',
      },
        el('div', null,
          el('div', { style: 'font-size:9px;color:var(--ink-meta)' }, 'SIZE'),
          el('div', { style: 'font-weight:700;color:var(--ink)' },
            `${fmtBytes(local.compressResult.beforeBytes)} → ${fmtBytes(local.compressResult.afterBytes)}`
          )
        ),
        el('div', null,
          el('div', { style: 'font-size:9px;color:var(--ink-meta)' }, 'SAVED'),
          el('div', { style: 'font-weight:700;color:var(--accent)' },
            `${local.compressResult.savedPct >= 0 ? '-' : '+'}${Math.abs(Number(local.compressResult.savedPct || 0)).toFixed(1)}%`
          )
        ),
        el('div', null,
          el('div', { style: 'font-size:9px;color:var(--ink-meta)' }, 'SPEED'),
          el('div', { style: 'font-weight:700;color:var(--ok)' },
            `${Number(local.compressResult.elapsedMs || 0).toFixed(1)} ms · ${Number(local.compressResult.throughputMBs || 0).toFixed(1)} MB/s`
          )
        ),
        el('div', { style: 'grid-column:1 / -1;font-size:9.5px;color:var(--ink-meta)' },
          `engine: ${local.compressResult.engine || local.compressResult.preset}` +
          ` · threads: ${local.compressResult.threadsUsed || 1}` +
          ` · deduped: ${local.compressResult.dedupedStreams || 0}` +
          ` · recompressed: ${local.compressResult.recompressedStreams || 0}`
        )
      ) : null,
      el('div', { class: 'dialog-foot', style: 'justify-content:space-between;padding-top:4px' },
        el('div', { class: 'rp-row' },
          local.compressResult && state().history?.canUndo ? el('button', {
            type: 'button',
            class: 'btn btn-ghost btn-sm',
            onclick: async () => { await R.undo(); renderCompressModal(); },
          }, 'Undo') : null,
          local.compressResult ? el('button', {
            type: 'button',
            class: 'btn btn-ghost btn-sm',
            onclick: () => R.downloadCurrent(),
          }, 'Download') : null
        ),
        el('div', { class: 'rp-row' },
          el('button', {
            type: 'button',
            class: 'btn btn-ghost btn-sm',
            onclick: () => R.closeModal('modal-compress'),
          }, 'Close'),
          el('button', {
            type: 'button',
            class: 'btn btn-primary btn-sm',
            disabled: compressModalState.busy || !doc,
            onclick: async () => {
              compressModalState.busy = true;
              renderCompressModal();
              await runCompress(compressModalState.preset, {
                dedupe: compressModalState.dedupe,
                stripMeta: compressModalState.stripMeta,
              });
              compressModalState.busy = false;
              renderCompressModal();
            },
          }, compressModalState.busy ? 'Compressing…' : 'Compress Now')
        )
      )
    );

    dlg.appendChild(el('div', { class: 'dialog-head' },
      el('div', null,
        el('div', { class: 'dialog-title' }, 'Turbo Compress PDF'),
        el('div', { class: 'dialog-sub mono' },
          doc ? `${doc.name} · ${fmtBytes(doc.size)} · ${doc.pageCount} page(s)` : 'Open a PDF to compress'
        )
      ),
      el('button', {
        class: 'icon-btn',
        type: 'button',
        'aria-label': 'Close compress dialog',
        onclick: () => R.closeModal('modal-compress'),
      }, '×')
    ));
    dlg.appendChild(body);
  }

  function openCompressModal() {
    renderCompressModal();
    window.Rusty?.openModal?.('modal-compress');
  }

  let ocrModalState = { pages: 'all', dpi: 200, lang: 'eng', mode: 'searchable', engine: 'auto', busy: false, status: null, result: null };

  async function ensureOcrStatus() {
    try {
      ocrModalState.status = await api('/api/ocr/status');
    } catch (_) {}
  }

  function renderOcrModal() {
    const dlg = document.getElementById('modal-ocr');
    if (!dlg) return;
    clear(dlg);
    const R = window.Rusty;
    const doc = state().doc;
    const st = ocrModalState.status;
    const langs = (st && Array.isArray(st.languages) && st.languages.length) ? st.languages : ['eng'];

    const combinedText = ocrModalState.result && Array.isArray(ocrModalState.result.textByPage)
      ? ocrModalState.result.textByPage.map((p) => `--- Page ${p.page} ---\n${p.text || '(no text detected)'}`).join('\n\n')
      : '';

    const body = el('div', { class: 'dialog-body stack-md' },
      el('div', {
        class: 'rp-feedback rp-mono',
        style: 'padding:8px 10px;border:1px solid var(--border-strong);background:var(--surface);font-size:10.5px',
      },
        el('div', { class: 'rp-between' },
          el('span', { style: 'font-weight:600;color:var(--ink)' }, st ? `Engine: ${st.activeEngine}` : 'Checking OCR backends…'),
          el('span', { class: `badge${st && st.tesseractInstalled ? '' : ' rp-sev-warn'}` },
            st && st.tesseractInstalled ? 'TESSERACT' : 'BUILT-IN RUST'
          )
        ),
        st && st.installHint ? el('div', { style: 'margin-top:4px;font-size:9.5px;color:var(--ink-meta)' }, st.installHint) : null
      ),
      el('div', { class: 'rp-grid-3' },
        fieldRow('Pages', el('input', {
          class: 'input rp-mono',
          value: ocrModalState.pages,
          placeholder: 'all or 1-3',
          oninput: (e) => { ocrModalState.pages = e.target.value; },
        })),
        fieldRow('DPI', el('select', {
          class: 'select rp-mono',
          onchange: (e) => { ocrModalState.dpi = Number(e.target.value) || 200; },
        }, [150, 200, 300].map((d) => el('option', { value: d, selected: ocrModalState.dpi === d }, `${d} dpi`)))),
        fieldRow('Language', el('select', {
          class: 'select rp-mono',
          onchange: (e) => { ocrModalState.lang = e.target.value; },
        }, langs.map((l) => el('option', { value: l, selected: ocrModalState.lang === l }, l))))
      ),
      el('div', { class: 'seg', style: 'display:grid;grid-template-columns:1fr 1fr;width:100%' },
        el('button', {
          type: 'button',
          class: ocrModalState.mode === 'searchable' ? 'seg-btn active' : 'seg-btn',
          onclick: () => { ocrModalState.mode = 'searchable'; renderOcrModal(); },
        }, 'Searchable PDF Layer (3 Tr)'),
        el('button', {
          type: 'button',
          class: ocrModalState.mode === 'extract' ? 'seg-btn active' : 'seg-btn',
          onclick: () => { ocrModalState.mode = 'extract'; renderOcrModal(); },
        }, 'Extract Text Only')
      ),
      ocrModalState.result ? el('div', { class: 'rp-stack' },
        el('div', {
          class: 'rp-feedback rp-mono',
          style: 'padding:8px 10px;border:1px solid var(--border-strong);background:var(--surface);display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:8px;font-size:10.5px',
        },
          el('div', null,
            el('div', { style: 'font-size:9px;color:var(--ink-meta)' }, 'WORDS'),
            el('div', { style: 'font-weight:700;color:var(--ink)' }, String(ocrModalState.result.wordsFound ?? 0))
          ),
          el('div', null,
            el('div', { style: 'font-size:9px;color:var(--ink-meta)' }, 'CONFIDENCE'),
            el('div', { style: 'font-weight:700;color:var(--accent)' }, `${Number(ocrModalState.result.avgConfidence || 0).toFixed(1)}%`)
          ),
          el('div', null,
            el('div', { style: 'font-size:9px;color:var(--ink-meta)' }, 'TIME'),
            el('div', { style: 'font-weight:700;color:var(--ok)' }, `${Number(ocrModalState.result.elapsedMs || 0).toFixed(0)} ms`)
          )
        ),
        el('div', { class: 'rp-between' },
          el('span', { class: 'rp-label' }, 'Recognized Text'),
          el('button', {
            type: 'button',
            class: 'btn btn-ghost rp-btn-xs',
            onclick: async () => {
              try {
                await navigator.clipboard.writeText(combinedText);
                toast('Copied OCR text', 'ok');
              } catch { toast('Clipboard unavailable', 'warn'); }
            },
          }, 'Copy Text')
        ),
        el('pre', {
          class: 'code-block rp-mono',
          style: 'max-height:190px;overflow:auto;font-size:10.5px;white-space:pre-wrap;margin:0',
        }, combinedText || '(no text recognized)')
      ) : null,
      el('div', { class: 'dialog-foot', style: 'justify-content:space-between;padding-top:4px' },
        el('div', { class: 'rp-row' },
          ocrModalState.result && ocrModalState.mode === 'searchable' && state().history?.canUndo ? el('button', {
            type: 'button',
            class: 'btn btn-ghost btn-sm',
            onclick: async () => { await R.undo(); renderOcrModal(); },
          }, 'Undo') : null,
          ocrModalState.result && ocrModalState.mode === 'searchable' ? el('button', {
            type: 'button',
            class: 'btn btn-ghost btn-sm',
            onclick: () => R.downloadCurrent(),
          }, 'Download') : null
        ),
        el('div', { class: 'rp-row' },
          el('button', { type: 'button', class: 'btn btn-ghost btn-sm', onclick: () => R.closeModal('modal-ocr') }, 'Close'),
          el('button', {
            type: 'button',
            class: 'btn btn-primary btn-sm',
            disabled: ocrModalState.busy || !doc,
            onclick: async () => {
              ocrModalState.busy = true;
              renderOcrModal();
              try {
                const res = await api('/api/ocr/run', {
                  method: 'POST',
                  body: JSON.stringify({
                    pages: ocrModalState.pages.trim() || 'all',
                    dpi: ocrModalState.dpi,
                    lang: ocrModalState.lang,
                    mode: ocrModalState.mode,
                    engine: ocrModalState.engine,
                  }),
                });
                ocrModalState.result = res;
                if (ocrModalState.mode === 'searchable' && res.doc) {
                  applyDoc(res, `OCR added ${res.wordsFound ?? 0} searchable word(s)`);
                } else {
                  toast(`OCR extracted ${res.wordsFound ?? 0} word(s)`, 'ok');
                }
              } catch (err) {
                toast(`OCR failed: ${err.message}`, 'err');
              }
              ocrModalState.busy = false;
              renderOcrModal();
            },
          }, ocrModalState.busy ? 'Running OCR…' : 'Run OCR')
        )
      )
    );

    dlg.appendChild(el('div', { class: 'dialog-head' },
      el('div', null,
        el('div', { class: 'dialog-title' }, 'OCR Studio'),
        el('div', { class: 'dialog-sub mono' },
          doc ? `${doc.name} · ${doc.pageCount} page(s) · invisible 3 Tr text layer` : 'Open a scanned PDF'
        )
      ),
      el('button', {
        class: 'icon-btn',
        type: 'button',
        'aria-label': 'Close OCR dialog',
        onclick: () => R.closeModal('modal-ocr'),
      }, '×')
    ));
    dlg.appendChild(body);
  }

  async function openOcrModal() {
    renderOcrModal();
    window.Rusty?.openModal?.('modal-ocr');
    await ensureOcrStatus();
    renderOcrModal();
  }

  async function runLinearize() {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    try {
      const res = await api('/api/optimize/linearize', { method: 'POST', body: JSON.stringify({}) });
      applyDoc(res, 'Linearized for fast web view');
    } catch (err) { toast(`Linearize failed: ${err.message}`, 'err'); }
  }

  async function runRepair() {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    try {
      const res = await api('/api/optimize/repair', { method: 'POST', body: JSON.stringify({}) });
      applyDoc(res, 'Repaired XRef structure');
    } catch (err) { toast(`Repair failed: ${err.message}`, 'err'); }
  }

  async function runPdfa() {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    try {
      const res = await api('/api/optimize/pdfa', { method: 'POST', body: JSON.stringify({}) });
      applyDoc(res, 'Converted to PDF/A-2b');
    } catch (err) { toast(`PDF/A failed: ${err.message}`, 'err'); }
  }

  // ── 8. #right-flow ──────────────────────────────────────────────────────────
  function renderStepParamEditor(step) {
    const p = step.params || (step.params = {});
    switch (step.op) {
      case 'bates':
        return el('div', { class: 'rp-grid-2' },
          fieldRow('Prefix', el('input', { class: 'input rp-mono rp-btn-xs', value: p.prefix ?? 'EX-', oninput: (e) => { p.prefix = e.target.value; updateCliPreview(); } })),
          fieldRow('Position', el('select', { class: 'select rp-btn-xs', onchange: (e) => { p.position = e.target.value; updateCliPreview(); } },
            ['bottom-right', 'bottom-center', 'bottom-left', 'top-right', 'top-center', 'top-left'].map((pos) =>
              el('option', { value: pos, selected: (p.position || 'bottom-right') === pos }, pos)
            )
          ))
        );
      case 'watermark':
        return el('div', { class: 'rp-grid-2' },
          fieldRow('Text', el('input', { class: 'input rp-btn-xs', value: p.text ?? 'CONFIDENTIAL', oninput: (e) => { p.text = e.target.value; updateCliPreview(); } })),
          fieldRow('Opacity', el('input', { class: 'input rp-mono rp-btn-xs', type: 'number', step: '0.02', min: 0.04, max: 0.6, value: p.opacity ?? 0.14, oninput: (e) => { p.opacity = Number(e.target.value) || 0.14; } }))
        );
      case 'rotate':
        return el('div', { class: 'rp-grid-2' },
          fieldRow('Degrees', el('select', { class: 'select rp-btn-xs', onchange: (e) => { p.degrees = Number(e.target.value); updateCliPreview(); } },
            [90, -90, 180].map((d) => el('option', { value: d, selected: Number(p.degrees ?? 90) === d }, `${d}°`))
          )),
          fieldRow('Pages', el('input', { class: 'input rp-mono rp-btn-xs', value: p.pages ?? 'all', oninput: (e) => { p.pages = e.target.value; } }))
        );
      case 'compress':
        return fieldRow('Preset', el('select', { class: 'select rp-btn-xs', onchange: (e) => { p.preset = e.target.value; updateCliPreview(); } },
          ['lossless', 'screen', 'ebook', 'printer'].map((pr) => el('option', { value: pr, selected: (p.preset || 'ebook') === pr }, pr))
        ));
      case 'auto_crop':
        return fieldRow('Margin (pt)', el('input', { class: 'input rp-mono rp-btn-xs', type: 'number', min: 0, max: 120, value: p.marginPt ?? 18, oninput: (e) => { p.marginPt = Number(e.target.value) || 0; updateCliPreview(); } }));
      case 'remove_blanks':
        return fieldRow('Threshold', el('input', { class: 'input rp-mono rp-btn-xs', type: 'number', step: '0.001', min: 0.9, max: 1, value: p.threshold ?? 0.992, oninput: (e) => { p.threshold = Number(e.target.value) || 0.992; updateCliPreview(); } }));
      case 'scrub':
        return el('div', { class: 'rp-row-wrap' },
          [['metadata', 'Meta'], ['xmp', 'XMP'], ['actions', 'JS'], ['embedded', 'Emb'], ['annotations', 'Annots'], ['history', 'Hist']].map(([k, lbl]) =>
            el('label', { class: 'rp-toggle', style: 'font-size:10px' },
              el('input', { type: 'checkbox', checked: Boolean(p[k]), onchange: (e) => { p[k] = e.target.checked; } }),
              lbl
            )
          )
        );
      default:
        return null;
    }
  }

  function updateCliPreview() {
    const code = document.getElementById('rp-flow-cli');
    if (code) code.textContent = local.flowCli || buildCliPreview(local.flowSteps);
  }

  function renderRightFlow() {
    const host = document.getElementById('right-flow');
    if (!host) return;
    clear(host);

    const doc = state().doc;
    const addSel = el('select', { class: 'select' },
      PIPELINE_OPS.map((o) => el('option', { value: o.op }, o.label))
    );

    // Presets
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Pipeline Presets'),
      el('div', { class: 'rp-row-wrap' },
        Object.entries(FLOW_PRESETS).map(([id, pr]) => el('button', {
          type: 'button',
          class: 'rp-chip',
          onclick: () => {
            local.flowLabel = pr.label;
            local.flowSteps = JSON.parse(JSON.stringify(pr.steps));
            local.flowCli = '';
            renderRightFlow();
          },
        }, pr.label))
      )
    ));

    // Recipe Builder
    const stepsWrap = el('div', { class: 'rp-stack' });
    local.flowSteps.forEach((step, idx) => {
      const def = PIPELINE_OPS.find((o) => o.op === step.op) || { label: step.op };
      stepsWrap.appendChild(el('div', { class: 'rp-step-card' },
        el('div', { class: 'rp-between' },
          el('span', { class: 'rp-mono', style: 'font-size:11px;font-weight:600' }, `${idx + 1}. ${def.label}`),
          el('div', { class: 'rp-row' },
            el('button', { class: 'icon-btn', title: 'Move up', disabled: idx === 0, onclick: () => { const [m] = local.flowSteps.splice(idx, 1); local.flowSteps.splice(idx - 1, 0, m); local.flowCli = ''; renderRightFlow(); } }, icon('up', 12)),
            el('button', { class: 'icon-btn', title: 'Move down', disabled: idx >= local.flowSteps.length - 1, onclick: () => { const [m] = local.flowSteps.splice(idx, 1); local.flowSteps.splice(idx + 1, 0, m); local.flowCli = ''; renderRightFlow(); } }, icon('down', 12)),
            el('button', { class: 'icon-btn', title: 'Remove step', onclick: () => { local.flowSteps.splice(idx, 1); local.flowCli = ''; renderRightFlow(); } }, icon('close', 12))
          )
        ),
        renderStepParamEditor(step)
      ));
    });

    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Macro Recipe'),
      el('div', { class: 'rp-stack' },
        fieldRow('Snapshot Label', el('input', {
          class: 'input',
          value: local.flowLabel,
          oninput: (e) => { local.flowLabel = e.target.value; },
        })),
        stepsWrap,
        el('div', { class: 'rp-row' },
          el('div', { style: 'flex:1' }, addSel),
          el('button', {
            class: 'btn rp-btn-sm',
            onclick: () => {
              const def = PIPELINE_OPS.find((o) => o.op === addSel.value);
              if (!def) return;
              local.flowSteps.push({ op: def.op, params: JSON.parse(JSON.stringify(def.defaults)) });
              local.flowCli = '';
              renderRightFlow();
            },
          }, icon('plus', 11), ' Step')
        ),
        el('button', {
          class: 'btn btn-primary rp-btn-sm rp-w-full',
          disabled: !doc || !local.flowSteps.length,
          onclick: executeFlow,
        }, icon('play', 12), ' Run Flow Atomically'),
        !doc ? el('div', { class: 'rp-note' }, 'Open a PDF to execute this recipe as a single undoable snapshot.') : null
      )
    ));

    // Log
    if (Array.isArray(local.flowLog) && local.flowLog.length) {
      host.appendChild(el('div', { class: 'section' },
        el('div', { class: 'section-title' }, 'Execution Log'),
        el('div', { class: 'rp-list-scroll' },
          local.flowLog.map((entry) => el('div', { class: 'rp-list-row' },
            el('div', { style: 'min-width:0;flex:1' },
              el('div', { class: 'rp-row' },
                el('span', { class: `badge ${entry.ok ? 'rp-sev-pass' : 'rp-sev-fail'}` }, entry.ok ? 'OK' : 'ERR'),
                el('span', { class: 'rp-mono', style: 'font-size:11px;font-weight:600' }, entry.op || '')
              ),
              entry.detail ? el('div', { class: 'rp-note' }, entry.detail) : null
            ),
            el('span', { class: 'rp-mono', style: 'font-size:10px;color:var(--ink-2,#787872)' }, `${entry.ms ?? 0}ms`)
          ))
        )
      ));
    }

    // Reproducible CLI command
    const cli = local.flowCli || buildCliPreview(local.flowSteps);
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'rp-between', style: 'margin-bottom:4px' },
        el('div', { class: 'section-title' }, 'Equivalent CLI Command'),
        el('button', { class: 'btn rp-btn-xs', onclick: () => copyText(local.flowCli || buildCliPreview(local.flowSteps), 'CLI command copied') }, icon('copy', 11), ' Copy')
      ),
      el('pre', { id: 'rp-flow-cli', class: 'code-block rp-mono', style: 'font-size:10px;white-space:pre-wrap;word-break:break-all;margin:0' }, cli)
    ));
  }

  async function executeFlow() {
    if (!state().doc) return toast('Open a PDF first', 'warn');
    if (!local.flowSteps.length) return toast('Add at least one step', 'warn');
    try {
      const res = await api('/api/pipeline/run', {
        method: 'POST',
        body: JSON.stringify({
          steps: local.flowSteps,
          label: local.flowLabel.trim() || 'Custom Flow',
        }),
      });
      local.flowLog = Array.isArray(res.log) ? res.log : [];
      local.flowCli = res.cliCommand || '';
      applyDoc(res, `Executed ${local.flowSteps.length}-step flow "${local.flowLabel}"`);
      renderRightFlow();
    } catch (err) {
      toast(`Pipeline failed: ${err.message}`, 'err');
    }
  }

  async function runFlowPreset(presetId) {
    const preset = FLOW_PRESETS[presetId];
    if (!preset) return;
    local.flowLabel = preset.label;
    local.flowSteps = JSON.parse(JSON.stringify(preset.steps));
    local.flowCli = '';
    if (R() && typeof R().toggleRightTab === 'function') R().toggleRightTab('flow');
    renderRightFlow();
    if (state().doc) await executeFlow();
  }

  function focusSection(panelTab, sectionKey) {
    if (R() && typeof R().toggleRightTab === 'function') R().toggleRightTab(panelTab);
    setTimeout(() => {
      const host = document.getElementById(`right-${panelTab}`);
      if (!host) return;
      const target = sectionKey ? host.querySelector(`[data-key="${sectionKey}"]`) : host;
      if (target && typeof target.scrollIntoView === 'function') {
        target.scrollIntoView({ behavior: 'smooth', block: 'start' });
      }
    }, 30);
  }

  // ── Lifecycle Hooks ─────────────────────────────────────────────────────────
  function onDocChanged() {
    if (!local.initialized) init();
    const doc = state().doc;
    const nextKey = docKeyOf(doc);
    if (nextKey !== local.docKey) {
      local.docKey = nextKey;
      local.audit = null;
      local.sizeXray = null;
      local.tables = null;
      local.images = null;
      local.links = null;
      local.fonts = null;
      local.attachments = null;
      local.forms = null;
      local.prepress = null;
      local.blanks = null;
      local.outlineDirty = false;
      local.outlineEditingIdx = -1;
      local.lastThumbClick = null;
      local.piiSelected.clear();
      state().piiMatches = [];
      state().searchMatches = [];
      if (!doc) state().outline = [];
    }

    renderLeftPages();
    renderLeftOutline();
    renderLeftAudit();
    renderRightEdit();
    renderRightPage();
    renderRightData();
    renderRightProtect();
    renderRightFlow();
    renderRightSettings();

    if (doc) {
      ensureAudit(false);
      ensureSizeXray(false);
      ensureOutline(false);
      ensureDataInventories(false);
      ensurePrepress(false);
    }
  }

  function renderRightSettings() {
    if (document.activeElement && document.activeElement.id === 'rp-setting-wm') return;
    const host = document.getElementById('right-settings');
    if (!host) return;
    clear(host);
    const R = window.Rusty;
    const cfg = (R && R.settings) || {};
    const curPreset = cfg.preset === 'advanced' ? 'advanced' : 'simple';

    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Workspace Preset'),
      el('div', { class: 'seg', style: 'width:100%;display:grid;grid-template-columns:1fr 1fr;margin-bottom:8px' },
        el('button', {
          type: 'button',
          class: curPreset === 'simple' ? 'seg-btn active' : 'seg-btn',
          onclick: () => R && R.setPreset('simple'),
        }, 'Simple'),
        el('button', {
          type: 'button',
          class: curPreset === 'advanced' ? 'seg-btn active' : 'seg-btn',
          onclick: () => R && R.setPreset('advanced'),
        }, 'Advanced')
      ),
      el('div', { class: 'rp-note', style: 'margin-bottom:8px' },
        curPreset === 'simple'
          ? 'Focused editing only: Pages, Edit, Page, Settings, and essential canvas tools.'
          : 'Full studio active: redaction, forensics, extraction, X-Ray, imposition, and flows.'
      ),
      el('button', {
        type: 'button',
        class: 'btn rp-btn-sm rp-w-full',
        onclick: () => R && R.openOnboarding(),
      }, 'Re-open Getting Started')
    ));

    const toggleRow = (label, sub, key) => el('label', { class: 'setting-row', style: 'cursor:pointer' },
      el('span', null,
        el('span', null, label),
        sub ? el('span', { class: 'setting-row-sub mono' }, sub) : null
      ),
      el('input', {
        type: 'checkbox',
        checked: Boolean(cfg[key]),
        onchange: (e) => R && R.updateSetting(key, e.target.checked),
      })
    );

    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Visible Panels & Tools'),
      toggleRow('Outline tab', 'Left dock TOC editor', 'showOutline'),
      toggleRow('Audit tab', 'Forensic risk & size chart', 'showAudit'),
      toggleRow('Data tab', 'Tables, images, links, forms', 'showData'),
      toggleRow('Protect tab', 'PII redaction, scrub, encrypt', 'showProtect'),
      toggleRow('X-Ray tab', 'Raw PDF object inspector', 'showXray'),
      toggleRow('Flow tab', 'Batch macro pipeline', 'showFlow'),
      toggleRow('Bates & Headers', 'Extra stamping in Edit tab', 'showBates'),
      toggleRow('Imposition & Blanks', 'N-up, booklet, blank scan', 'showImposition'),
      toggleRow('Advanced Canvas Tools', 'Redact, callout, rect, crop', 'advHud'),
      toggleRow('Technical Status Bar', 'Engines, coords, SHA, snap', 'techStatus')
    ));

    const curTheme = (R && R.state && R.state.theme) || 'dark';
    const curFilter = (R && R.state && R.state.readingFilter) || 'none';
    const wmVal = cfg.defaultWatermark || local.watermark.text || 'DO NOT DISTRIBUTE';

    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'section-title' }, 'Appearance & Defaults'),
      el('div', { class: 'rp-stack' },
        fieldRow('Theme', el('div', { class: 'seg', style: 'display:grid;grid-template-columns:1fr 1fr;width:100%' },
          el('button', { type: 'button', class: curTheme === 'dark' ? 'seg-btn active' : 'seg-btn', onclick: () => { R && R.setTheme('dark'); renderRightSettings(); } }, 'Obsidian'),
          el('button', { type: 'button', class: curTheme === 'light' ? 'seg-btn active' : 'seg-btn', onclick: () => { R && R.setTheme('light'); renderRightSettings(); } }, 'Paper')
        )),
        fieldRow('Reading Filter', el('select', {
          class: 'select',
          onchange: (e) => R && R.setReadingFilter(e.target.value),
        },
          [
            ['none', 'Paper (Original)'],
            ['night', 'Night (Inverted)'],
            ['sepia', 'Sepia (Warm)'],
            ['eink', 'E-Ink (High Contrast)'],
            ['blueprint', 'Blueprint'],
          ].map(([v, lbl]) => el('option', { value: v, selected: curFilter === v }, lbl))
        )),
        fieldRow('Default Watermark Label', el('input', {
          id: 'rp-setting-wm',
          class: 'input rp-mono',
          value: wmVal,
          placeholder: 'DO NOT DISTRIBUTE',
          oninput: (e) => {
            local.watermark.text = e.target.value;
            if (R && R.updateSetting) R.updateSetting('defaultWatermark', e.target.value);
          },
        }))
      )
    ));

    host.appendChild(el('div', { class: 'section' },
      el('button', {
        type: 'button',
        class: 'btn btn-ghost rp-btn-sm rp-w-full',
        onclick: () => R && R.resetSettings(),
      }, 'Reset Preferences & Show Setup')
    ));
  }

  function onPageChanged(p) {
    const pageNum = Number(p) || Number(state().page) || 1;
    updateThumbHighlight(pageNum);
    renderLeftOutline();
    const opt = document.getElementById('rp-insert-pos-current');
    if (opt) opt.textContent = `After current (p.${pageNum})`;
  }

  function onSelectionChanged() {
    renderLeftPages();
  }

  function init() {
    if (local.initialized) return;
    local.initialized = true;
    injectStyles();
    onDocChanged();
  }

  function onReady(fn) {
    if (document.readyState !== 'loading') fn();
    else document.addEventListener('DOMContentLoaded', fn, { once: true });
  }

  window.RustyPanels = {
    init,
    onDocChanged,
    onPageChanged,
    onSelectionChanged,
    runAutoToc,
    runParanoidScrub,
    runPiiScan,
    runCompress,
    openCompressModal,
    openOcrModal,
    runLinearize,
    runRepair,
    runPdfa,
    runFlowPreset,
    extractTablesCsv,
    detectBlanks,
    focusSection,
    refreshAudit: () => { ensureAudit(true); ensureSizeXray(true); },
    onSettingsChanged: () => {
      const wm = window.Rusty?.settings?.defaultWatermark;
      if (typeof wm === 'string' && wm) local.watermark.text = wm;
      renderRightSettings();
    },
  };

  onReady(init);
})();
