/* SPDX-License-Identifier: AGPL-3.0-only
 * Copyright (c) 2026 Prathamers / CinderPDF Contributors
 * This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF
 */

/* ==========================================================================
   codename:rusty pdf — Core Runtime (window.Rusty)
   Token bootstrap · API client · State · Shortcuts · Modals · Toasts
   ========================================================================== */
(function () {
  'use strict';

  const READING_FILTERS = ['none', 'night', 'sepia', 'eink', 'blueprint'];
  const READING_LABELS = {
    none: 'Paper',
    night: 'Night',
    sepia: 'Sepia',
    eink: 'E-Ink',
    blueprint: 'Blue',
  };

  const VALID_TOOLS = new Set([
    'select', 'pan', 'redact', 'text', 'note', 'highlight',
    'callout', 'rect', 'check', 'cross', 'ink', 'crop',
  ]);

  const BOOL_ATTRS = new Set([
    'disabled', 'hidden', 'checked', 'selected', 'readOnly',
    'required', 'multiple', 'open', 'autofocus',
  ]);

  function resolveToken() {
    const meta = document.querySelector('meta[name="rusty-token"]');
    const metaVal = meta ? (meta.getAttribute('content') || '').trim() : '';
    if (metaVal && metaVal !== '__RUSTY_TOKEN__') return metaVal;
    if (typeof window.__RUSTY_TOKEN__ === 'string' && window.__RUSTY_TOKEN__) {
      return window.__RUSTY_TOKEN__;
    }
    try {
      const qs = new URLSearchParams(window.location.search);
      return qs.get('t') || '';
    } catch (_) {
      return '';
    }
  }

  function safeStorageGet(key, fallback) {
    try {
      const val = window.localStorage.getItem(key);
      return val != null ? val : fallback;
    } catch (_) {
      return fallback;
    }
  }

  function safeStorageSet(key, val) {
    try {
      window.localStorage.setItem(key, val);
    } catch (_) {}
  }

  const SETTINGS_KEY = 'rusty.settings.v1';
  const ONBOARDED_KEY = 'rusty.onboarded.v1';

  const PRESETS = {
    simple: {
      preset: 'simple',
      showOutline: false,
      showAudit: false,
      showData: false,
      showProtect: false,
      showXray: false,
      showFlow: false,
      showBates: false,
      showImposition: false,
      advHud: false,
      techStatus: false,
      defaultWatermark: 'DO NOT DISTRIBUTE',
    },
    advanced: {
      preset: 'advanced',
      showOutline: true,
      showAudit: true,
      showData: true,
      showProtect: true,
      showXray: true,
      showFlow: true,
      showBates: true,
      showImposition: true,
      advHud: true,
      techStatus: true,
      defaultWatermark: 'DO NOT DISTRIBUTE',
    },
  };

  function loadSettings() {
    const raw = safeStorageGet(SETTINGS_KEY, '');
    if (raw) {
      try {
        const parsed = JSON.parse(raw);
        if (parsed && typeof parsed === 'object') {
          const base = parsed.preset === 'advanced' ? PRESETS.advanced : PRESETS.simple;
          return { ...base, ...parsed };
        }
      } catch (_) {}
    }
    return { ...PRESETS.simple };
  }

  const settings = loadSettings();

  function saveSettings() {
    safeStorageSet(SETTINGS_KEY, JSON.stringify(settings));
  }

  function applySettings() {
    const root = document.documentElement;
    root.setAttribute('data-preset', settings.preset === 'advanced' ? 'advanced' : 'simple');
    root.setAttribute('data-show-outline', settings.showOutline ? 'true' : 'false');
    root.setAttribute('data-show-audit', settings.showAudit ? 'true' : 'false');
    root.setAttribute('data-show-data', settings.showData ? 'true' : 'false');
    root.setAttribute('data-show-protect', settings.showProtect ? 'true' : 'false');
    root.setAttribute('data-show-xray', settings.showXray ? 'true' : 'false');
    root.setAttribute('data-show-flow', settings.showFlow ? 'true' : 'false');
    root.setAttribute('data-show-bates', settings.showBates ? 'true' : 'false');
    root.setAttribute('data-show-imposition', settings.showImposition ? 'true' : 'false');
    root.setAttribute('data-adv-hud', settings.advHud ? 'true' : 'false');
    root.setAttribute('data-tech-status', settings.techStatus ? 'true' : 'false');

    // Fall back gracefully if currently active tab or tool is now hidden
    const leftHidden =
      (state.activeLeftTab === 'outline' && !settings.showOutline) ||
      (state.activeLeftTab === 'audit' && !settings.showAudit);
    if (leftHidden) toggleLeftTab('pages');

    const rightHidden =
      (state.activeRightTab === 'data' && !settings.showData) ||
      (state.activeRightTab === 'protect' && !settings.showProtect) ||
      (state.activeRightTab === 'xray' && !settings.showXray) ||
      (state.activeRightTab === 'flow' && !settings.showFlow);
    if (rightHidden) toggleRightTab('edit');

    const advTools = new Set(['redact', 'callout', 'rect', 'check', 'cross', 'crop']);
    if (!settings.advHud && advTools.has(state.tool)) setTool('select');

    window.RustyPanels?.onSettingsChanged?.();
  }

  function setPreset(name, announce = true) {
    const key = name === 'advanced' ? 'advanced' : 'simple';
    const next = { ...PRESETS[key], defaultWatermark: settings.defaultWatermark || 'DO NOT DISTRIBUTE' };
    Object.assign(settings, next);
    saveSettings();
    applySettings();
    if (announce) {
      toast(key === 'simple' ? 'Switched to Simple preset' : 'Switched to Advanced preset', 'ok');
    }
  }

  function updateSetting(key, value) {
    settings[key] = value;
    saveSettings();
    applySettings();
  }

  function resetSettings() {
    Object.assign(settings, PRESETS.simple);
    saveSettings();
    try { window.localStorage.removeItem(ONBOARDED_KEY); } catch (_) {}
    applySettings();
    openOnboarding();
  }

  function syncOnboardingUi(choice) {
    document.querySelectorAll('[data-preset-choice]').forEach((card) => {
      const sel = card.dataset.presetChoice === choice;
      card.classList.toggle('selected', sel);
      card.setAttribute('aria-checked', sel ? 'true' : 'false');
    });
    const confirmBtn = document.getElementById('btn-onboarding-confirm');
    if (confirmBtn) {
      confirmBtn.textContent = choice === 'advanced' ? 'Start with Advanced →' : 'Start with Simple →';
    }
    document.querySelectorAll('[data-ob-theme]').forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.obTheme === state.theme);
    });
  }

  function openOnboarding() {
    const choice = settings.preset === 'advanced' ? 'advanced' : 'simple';
    onboardingChoice = choice;
    syncOnboardingUi(choice);
    openModal('modal-onboarding');
  }

  let onboardingChoice = settings.preset === 'advanced' ? 'advanced' : 'simple';

  const initialTheme = safeStorageGet('rusty-theme', 'dark') === 'light' ? 'light' : 'dark';
  const savedFilter = safeStorageGet('rusty-filter', 'none');
  const initialFilter = READING_FILTERS.includes(savedFilter) ? savedFilter : 'none';

  const state = {
    doc: null,
    history: { index: 0, entries: [], canUndo: false, canRedo: false },
    page: 1,
    zoom: 1,
    spread: 'single',
    tool: 'select',
    theme: initialTheme,
    readingFilter: initialFilter,
    selectedPages: new Set(),
    pendingOverlays: [],
    piiMatches: [],
    searchMatches: [],
    outline: [],
    activeLeftTab: 'pages',
    activeRightTab: 'edit',
    engines: {},
    token: resolveToken(),
    cursorPt: null,
    version: '',
    searchQuery: '',
  };

  function el(tag, attrs, ...children) {
    const node = document.createElement(tag);
    applyAttrs(node, attrs);
    appendChildren(node, children);
    return node;
  }

  function svg(tag, attrs, ...children) {
    const node = document.createElementNS('http://www.w3.org/2000/svg', tag);
    if (attrs && typeof attrs === 'object') {
      for (const [key, val] of Object.entries(attrs)) {
        if (val == null || val === false) continue;
        if (key === 'className' || key === 'class') {
          node.setAttribute('class', String(val));
        } else if (key === 'style' && typeof val === 'object') {
          Object.assign(node.style, val);
        } else if (key.startsWith('on') && typeof val === 'function') {
          node.addEventListener(key.slice(2).toLowerCase(), val);
        } else {
          node.setAttribute(key, String(val));
        }
      }
    }
    appendChildren(node, children);
    return node;
  }

  function applyAttrs(node, attrs) {
    if (!attrs || typeof attrs !== 'object') return;
    for (const [key, val] of Object.entries(attrs)) {
      if (val == null || val === false) continue;
      if (key === 'className' || key === 'class') {
        node.className = String(val);
      } else if (key === 'style') {
        if (typeof val === 'string') node.style.cssText = val;
        else if (typeof val === 'object') Object.assign(node.style, val);
      } else if (key === 'dataset' && typeof val === 'object') {
        for (const [dk, dv] of Object.entries(val)) {
          if (dv != null) node.dataset[dk] = String(dv);
        }
      } else if (key === 'text') {
        node.textContent = String(val);
      } else if (key === 'value') {
        node.value = String(val);
      } else if (key.startsWith('on') && typeof val === 'function') {
        node.addEventListener(key.slice(2).toLowerCase(), val);
      } else if (BOOL_ATTRS.has(key)) {
        node[key] = Boolean(val);
      } else {
        node.setAttribute(key, val === true ? '' : String(val));
      }
    }
  }

  function appendChildren(parent, list) {
    for (const child of list) {
      if (child == null || child === false || child === true) continue;
      if (Array.isArray(child)) {
        appendChildren(parent, child);
      } else if (child instanceof Node) {
        parent.appendChild(child);
      } else {
        parent.appendChild(document.createTextNode(String(child)));
      }
    }
  }

  function esc(str) {
    return String(str == null ? '' : str)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  function fmtBytes(n) {
    const bytes = Number(n) || 0;
    if (Math.abs(bytes) < 1024) return bytes + ' B';
    const units = ['KB', 'MB', 'GB'];
    let v = bytes / 1024;
    let i = 0;
    while (Math.abs(v) >= 1024 && i < units.length - 1) {
      v /= 1024;
      i += 1;
    }
    return v.toFixed(v >= 100 ? 0 : 1) + ' ' + units[i];
  }

  function buildHeaders(extra) {
    const headers = new Headers(extra || {});
    if (state.token) headers.set('X-Rusty-Token', state.token);
    return headers;
  }

  function isPlainJsonBody(body) {
    if (body == null || typeof body !== 'object') return false;
    return !(
      body instanceof Blob ||
      body instanceof ArrayBuffer ||
      ArrayBuffer.isView(body) ||
      body instanceof FormData ||
      body instanceof URLSearchParams ||
      body instanceof ReadableStream
    );
  }

  async function apiRaw(path, opts) {
    const options = opts ? Object.assign({}, opts) : {};
    const headers = buildHeaders(options.headers);
    if (isPlainJsonBody(options.body)) {
      if (!headers.has('Content-Type')) {
        headers.set('Content-Type', 'application/json');
      }
      options.body = JSON.stringify(options.body);
    }
    options.headers = headers;
    return fetch(path, options);
  }

  async function api(path, opts) {
    const res = await apiRaw(path, opts);
    const ct = (res.headers.get('content-type') || '').toLowerCase();
    let data = null;
    if (ct.includes('application/json')) {
      data = await res.json();
    } else {
      const text = await res.text();
      if (!res.ok) {
        throw new Error(text || 'HTTP ' + res.status);
      }
      try {
        data = JSON.parse(text);
      } catch (_) {
        data = { ok: true, text };
      }
    }
    if (!res.ok || (data && data.ok === false)) {
      const msg = (data && data.error && (data.error.message || data.error.code))
        || ('Request failed (' + res.status + ')');
      const err = new Error(msg);
      if (data && data.error && data.error.code) err.code = data.error.code;
      err.status = res.status;
      throw err;
    }
    return data;
  }

  function assetUrl(path, includeVersion) {
    const sep = path.includes('?') ? '&' : '?';
    let url = path;
    if (state.token && !/[?&]t=/.test(url)) {
      url += sep + 't=' + encodeURIComponent(state.token);
    }
    const wantsVersion =
      includeVersion === true ||
      (includeVersion !== false && path.startsWith('/api/page/'));
    if (wantsVersion && !/[?&]v=/.test(url)) {
      const ver = typeof includeVersion === 'string'
        ? includeVersion
        : (state.doc && state.doc.shortHash ? state.doc.shortHash : '');
      if (ver) {
        url += (url.includes('?') ? '&' : '?') + 'v=' + encodeURIComponent(ver);
      }
    }
    return url;
  }

  function toast(msg, kind) {
    const stack = document.getElementById('toast-stack');
    if (!stack || !msg) return;
    const tone = ['ok', 'warn', 'err', 'info'].includes(kind) ? kind : 'info';
    const node = el('div', {
      className: 'toast toast-' + tone,
      role: tone === 'err' ? 'alert' : 'status',
      onclick: () => remove(),
    }, String(msg));

    let timer = null;
    function remove() {
      if (timer) {
        clearTimeout(timer);
        timer = null;
      }
      if (node.parentNode) node.parentNode.removeChild(node);
    }

    stack.appendChild(node);
    while (stack.children.length > 5) {
      stack.removeChild(stack.firstElementChild);
    }
    timer = setTimeout(remove, tone === 'err' ? 5200 : 3200);
  }

  function openModal(id) {
    const dlg = document.getElementById(id);
    if (!dlg || typeof dlg.showModal !== 'function') return;
    closeHistoryPopover();
    if (!dlg.open) {
      dlg.showModal();
    }
  }

  function closeModal(id) {
    const dlg = document.getElementById(id);
    if (!dlg) return;
    if (dlg.open && typeof dlg.close === 'function') {
      dlg.close();
    }
  }

  function setupDialogDismiss(dlg) {
    let downOutside = false;
    dlg.addEventListener('pointerdown', (e) => {
      if (e.target !== dlg) {
        downOutside = false;
        return;
      }
      const r = dlg.getBoundingClientRect();
      downOutside =
        e.clientX < r.left || e.clientX > r.right ||
        e.clientY < r.top || e.clientY > r.bottom;
    });
    dlg.addEventListener('click', (e) => {
      if (downOutside && e.target === dlg) {
        dlg.close();
      }
      downOutside = false;
    });
  }

  function updateHeader() {
    const app = document.getElementById('app');
    const doc = state.doc;
    const hist = state.history || { index: 0, entries: [], canUndo: false, canRedo: false };
    const hasDoc = Boolean(doc);

    if (app) app.dataset.hasDoc = hasDoc ? 'true' : 'false';

    const welcome = document.getElementById('welcome-stage');
    const scroll = document.getElementById('stage-scroll');
    const hud = document.getElementById('stage-hud');
    const pill = document.getElementById('doc-pill');
    const idle = document.getElementById('doc-pill-idle');

    if (welcome) welcome.hidden = hasDoc;
    if (scroll) scroll.hidden = !hasDoc;
    if (hud) hud.hidden = !hasDoc;
    if (pill) pill.hidden = !hasDoc;
    if (idle) idle.hidden = hasDoc;

    if (doc) {
      const nameEl = document.getElementById('doc-pill-name');
      const pagesEl = document.getElementById('doc-pill-pages');
      const sizeEl = document.getElementById('doc-pill-size');
      const verEl = document.getElementById('doc-pill-ver');
      const healthEl = document.getElementById('doc-health-dot');
      const dirtyEl = document.getElementById('doc-dirty-dot');
      if (nameEl) nameEl.textContent = doc.name || 'untitled.pdf';
      if (pagesEl) pagesEl.textContent = (doc.pageCount || 0) + 'p';
      if (sizeEl) sizeEl.textContent = doc.sizeHuman || fmtBytes(doc.size || 0);
      if (verEl) verEl.textContent = 'PDF ' + (doc.pdfVersion || '—');
      if (healthEl) healthEl.dataset.level = doc.riskLevel || 'low';
      if (dirtyEl) dirtyEl.hidden = !doc.dirty;
      document.title = (doc.dirty ? '• ' : '') + (doc.name || 'document.pdf') + ' — rusty pdf';
    } else {
      document.title = 'codename:rusty pdf';
    }

    const total = Array.isArray(hist.entries) ? hist.entries.length : 0;
    const idx = total > 0 ? Math.min(Math.max(hist.index || 0, 0), total - 1) + 1 : 0;

    const btnUndo = document.getElementById('btn-undo');
    const btnRedo = document.getElementById('btn-redo');
    const btnHist = document.getElementById('btn-history');
    const btnOcr = document.getElementById('btn-ocr');
    const btnCompress = document.getElementById('btn-compress');
    const btnSave = document.getElementById('btn-save');
    const btnDl = document.getElementById('btn-download');

    if (btnOcr) btnOcr.disabled = !hasDoc;
    if (btnCompress) btnCompress.disabled = !hasDoc;
    if (btnUndo) btnUndo.disabled = !hasDoc || !hist.canUndo;
    if (btnRedo) btnRedo.disabled = !hasDoc || !hist.canRedo;
    if (btnHist) {
      btnHist.disabled = !hasDoc || total === 0;
      btnHist.textContent = idx + '/' + total;
    }
    if (btnSave) btnSave.disabled = !hasDoc;
    if (btnDl) btnDl.disabled = !hasDoc;

    updateStatusBar();
    updateHudReadout();
    renderHistoryPopover();
  }

  function updateStatusBar() {
    const engines = state.engines || {};
    const names = Object.keys(engines);
    const active = names.filter((k) => Boolean(engines[k]));
    const missing = names.filter((k) => !engines[k]);

    const statusDot = document.getElementById('status-engine-dot');
    const statusEngines = document.getElementById('status-engines');
    if (statusDot) {
      statusDot.classList.toggle('is-warn', names.length > 0 && active.length < 3);
      statusDot.classList.toggle('is-err', names.length > 0 && active.length === 0);
    }
    if (statusEngines) {
      if (names.length === 0) {
        statusEngines.textContent = 'engines: pure rust';
        statusEngines.title = 'Local CLI backends unavailable; pure Rust engine active';
      } else {
        const preview = active.slice(0, 4).join(' · ');
        statusEngines.textContent =
          'engines ' + active.length + '/' + names.length + (preview ? '  ' + preview : '');
        statusEngines.title =
          'Available: ' + (active.join(', ') || 'none') +
          '\nMissing: ' + (missing.join(', ') || 'none');
      }
    }

    const welcomeEngines = document.getElementById('welcome-engines');
    if (welcomeEngines) {
      welcomeEngines.replaceChildren();
      if (names.length === 0) {
        welcomeEngines.textContent = 'Pure Rust engine ready';
      } else {
        welcomeEngines.appendChild(
          el('span', { className: 'dim' }, 'ENGINES ' + active.length + '/' + names.length + ':')
        );
        for (const key of active) {
          welcomeEngines.appendChild(el('span', { className: 'badge badge-ok' }, key));
        }
        if (active.length === 0) {
          welcomeEngines.appendChild(el('span', { className: 'badge badge-muted' }, 'pure-rust'));
        }
      }
    }

    const toolEl = document.getElementById('status-tool');
    if (toolEl) toolEl.textContent = 'tool: ' + state.tool;

    const coordsEl = document.getElementById('status-coords');
    if (coordsEl) {
      if (state.cursorPt) {
        coordsEl.textContent =
          state.cursorPt.x.toFixed(1) + ', ' + state.cursorPt.y.toFixed(1) + ' pt';
      } else {
        coordsEl.textContent = '— pt';
      }
    }

    const dimsEl = document.getElementById('status-dims');
    const dimsSep = document.getElementById('status-dims-sep');
    const pMeta = getPageMeta(state.page);
    if (dimsEl && dimsSep) {
      if (state.doc && pMeta) {
        dimsEl.hidden = false;
        dimsSep.hidden = false;
        dimsEl.textContent =
          Math.round(pMeta.width) + ' × ' + Math.round(pMeta.height) + ' pt';
      } else {
        dimsEl.hidden = true;
        dimsSep.hidden = true;
      }
    }

    const filterEl = document.getElementById('status-filter');
    if (filterEl) filterEl.textContent = READING_LABELS[state.readingFilter].toLowerCase();

    const hashEl = document.getElementById('status-hash');
    if (hashEl) {
      hashEl.textContent = 'sha: ' + (state.doc && state.doc.shortHash ? state.doc.shortHash : '—');
    }

    const snapEl = document.getElementById('status-snap');
    if (snapEl) {
      const entries = (state.history && state.history.entries) || [];
      const cur = entries.length > 0 ? (state.history.index || 0) : 0;
      snapEl.textContent = 'snap ' + (entries.length ? cur + '/' + (entries.length - 1) : '0/0');
    }
  }

  function updateHudReadout() {
    const pageInput = document.getElementById('hud-page-input');
    const pageTotal = document.getElementById('hud-page-total');
    const prevBtn = document.getElementById('hud-prev');
    const nextBtn = document.getElementById('hud-next');
    const zoomVal = document.getElementById('hud-zoom-val');
    const filterBtn = document.getElementById('hud-filter');

    const total = (state.doc && state.doc.pageCount) || 0;
    if (pageInput && document.activeElement !== pageInput) {
      pageInput.value = total ? String(state.page) : '0';
    }
    if (pageTotal) pageTotal.textContent = '/ ' + total;
    if (prevBtn) prevBtn.disabled = !total || state.page <= 1;
    if (nextBtn) nextBtn.disabled = !total || state.page >= total;
    if (zoomVal) zoomVal.textContent = Math.round(state.zoom * 100) + '%';
    if (filterBtn) filterBtn.textContent = READING_LABELS[state.readingFilter] || 'Paper';

    document.querySelectorAll('[data-tool]').forEach((btn) => {
      const active = btn.dataset.tool === state.tool;
      btn.classList.toggle('active', active);
      btn.setAttribute('aria-pressed', active ? 'true' : 'false');
    });

    document.querySelectorAll('[data-spread]').forEach((btn) => {
      const active = btn.dataset.spread === state.spread;
      btn.classList.toggle('active', active);
      btn.setAttribute('aria-pressed', active ? 'true' : 'false');
    });
  }

  function renderHistoryPopover() {
    const list = document.getElementById('history-list');
    if (!list) return;
    list.replaceChildren();
    const entries = (state.history && state.history.entries) || [];
    if (entries.length === 0) {
      list.appendChild(el('div', { className: 'empty-note' }, 'No snapshots yet'));
      return;
    }
    for (let i = entries.length - 1; i >= 0; i -= 1) {
      const entry = entries[i];
      const active = entry.index === state.history.index;
      const delta = Number(entry.deltaBytes) || 0;
      const deltaStr = delta === 0 ? '' : (delta > 0 ? '+' : '-') + fmtBytes(Math.abs(delta));
      const row = el('button', {
        type: 'button',
        className: 'history-item' + (active ? ' active' : ''),
        onclick: () => {
          closeHistoryPopover();
          jumpHistory(entry.index);
        },
      },
        el('span', { className: 'history-idx tabular' }, '#' + entry.index),
        el('span', { className: 'history-label' },
          entry.pinned ? el('span', { className: 'history-pin', title: 'Pinned checkpoint' }) : null,
          entry.label || 'Snapshot'
        ),
        el('span', { className: 'history-meta tabular' },
          (entry.pageCount || 0) + 'p' + (deltaStr ? ' · ' + deltaStr : '')
        )
      );
      list.appendChild(row);
    }
  }

  function closeHistoryPopover() {
    const pop = document.getElementById('history-popover');
    const btn = document.getElementById('btn-history');
    if (pop) pop.hidden = true;
    if (btn) btn.setAttribute('aria-expanded', 'false');
  }

  function toggleHistoryPopover() {
    const pop = document.getElementById('history-popover');
    const btn = document.getElementById('btn-history');
    if (!pop || !state.doc) return;
    const willOpen = pop.hidden;
    pop.hidden = !willOpen;
    if (btn) btn.setAttribute('aria-expanded', willOpen ? 'true' : 'false');
    if (willOpen) renderHistoryPopover();
  }

  function getPageMeta(pageNum) {
    if (!state.doc || !Array.isArray(state.doc.pages)) return null;
    return state.doc.pages.find((p) => p.page === pageNum) || state.doc.pages[pageNum - 1] || null;
  }

  function applyDocUpdate(res, toastMsg, opts) {
    const options = opts || {};
    const prevHash = state.doc ? state.doc.shortHash : null;
    const wasEmpty = !state.doc;

    if (res && res.doc !== undefined) state.doc = res.doc;
    else if (res && typeof res.pageCount === 'number') state.doc = res;

    if (res && res.history) state.history = res.history;

    if (state.doc) {
      const count = Math.max(1, state.doc.pageCount || 1);
      state.page = Math.min(Math.max(1, state.page || 1), count);
      for (const p of Array.from(state.selectedPages)) {
        if (p < 1 || p > count) state.selectedPages.delete(p);
      }
      if (options.clearOverlays || (prevHash && state.doc.shortHash !== prevHash && options.keepOverlays !== true)) {
        if (options.clearOverlays) state.pendingOverlays = [];
      }
      if (options.resetSearch || wasEmpty) {
        state.searchMatches = [];
        state.piiMatches = [];
      }
    } else {
      state.page = 1;
      state.selectedPages.clear();
      state.pendingOverlays = [];
      state.searchMatches = [];
      state.piiMatches = [];
      state.outline = [];
    }

    updateHeader();

    if (wasEmpty && state.doc && window.RustyCanvas && typeof window.RustyCanvas.computeFitZoom === 'function') {
      requestAnimationFrame(() => {
        const fit = window.RustyCanvas.computeFitZoom('fit');
        if (fit) state.zoom = fit;
        updateHudReadout();
        refreshCanvas();
      });
    } else {
      refreshCanvas();
    }

    window.RustyPanels?.onDocChanged?.();
    if (state.activeRightTab === 'xray') {
      window.RustyXray?.refresh?.();
    }
    window.RustyCanvas?.loadPageOverlays?.();

    if (toastMsg) toast(toastMsg, options.toastKind || 'ok');
  }

  function goToPage(n) {
    if (!state.doc) return;
    const total = Math.max(1, state.doc.pageCount || 1);
    const target = Math.min(Math.max(1, Math.round(Number(n) || 1)), total);
    state.page = target;
    updateHudReadout();
    updateStatusBar();
    window.RustyCanvas?.scrollToPage?.(target);
    window.RustyPanels?.onPageChanged?.(target);
  }

  function setTool(name) {
    const tool = VALID_TOOLS.has(name) ? name : 'select';
    state.tool = tool;
    const scroll = document.getElementById('stage-scroll');
    if (scroll) scroll.dataset.tool = tool;
    updateHudReadout();
    updateStatusBar();
    window.RustyCanvas?.updateToolState?.();
    if (tool === 'ink' && state.doc) {
      toast('Click on the page to place an ink signature', 'info');
    }
  }

  function setZoom(z) {
    if (!state.doc) return;
    let next = state.zoom;
    if (z === 'fit' || z === 'width') {
      const computed = window.RustyCanvas?.computeFitZoom?.(z);
      next = computed || 1;
    } else {
      next = Number(z) || 1;
    }
    next = Math.min(4.0, Math.max(0.25, Math.round(next * 100) / 100));
    state.zoom = next;
    updateHudReadout();
    window.RustyCanvas?.applyZoom?.();
  }

  function setSpread(mode) {
    if (!['single', 'dual', 'grid'].includes(mode)) return;
    state.spread = mode;
    updateHudReadout();
    refreshCanvas();
  }

  function setTheme(mode) {
    const next = mode === 'light' ? 'light' : 'dark';
    state.theme = next;
    document.documentElement.dataset.theme = next;
    const moon = document.getElementById('icon-theme-moon');
    const sun = document.getElementById('icon-theme-sun');
    if (moon) moon.hidden = next === 'light';
    if (sun) sun.hidden = next !== 'light';
    safeStorageSet('rusty-theme', next);
  }

  function setReadingFilter(mode) {
    const next = READING_FILTERS.includes(mode) ? mode : 'none';
    state.readingFilter = next;
    const app = document.getElementById('app');
    if (app) app.dataset.readingFilter = next;
    safeStorageSet('rusty-filter', next);
    updateHudReadout();
    updateStatusBar();
  }

  function cycleReadingFilter() {
    const idx = READING_FILTERS.indexOf(state.readingFilter);
    const next = READING_FILTERS[(idx + 1) % READING_FILTERS.length];
    setReadingFilter(next);
    toast('Reading filter: ' + READING_LABELS[next], 'info');
  }

  function toggleLeft(force) {
    const app = document.getElementById('app');
    const btn = document.getElementById('btn-toggle-left');
    if (!app) return;
    const collapsed = force === undefined ? !app.classList.contains('left-collapsed') : !force;
    app.classList.toggle('left-collapsed', collapsed);
    if (btn) btn.setAttribute('aria-expanded', collapsed ? 'false' : 'true');
  }

  function toggleRight(force) {
    const app = document.getElementById('app');
    const btn = document.getElementById('btn-toggle-right');
    if (!app) return;
    const collapsed = force === undefined ? !app.classList.contains('right-collapsed') : !force;
    app.classList.toggle('right-collapsed', collapsed);
    if (btn) btn.setAttribute('aria-expanded', collapsed ? 'false' : 'true');
  }

  function toggleLeftTab(tab) {
    const valid = ['pages', 'outline', 'audit'];
    if (!valid.includes(tab)) return;
    state.activeLeftTab = tab;
    toggleLeft(true);
    document.querySelectorAll('[data-left-tab]').forEach((btn) => {
      const active = btn.dataset.leftTab === tab;
      btn.classList.toggle('active', active);
      btn.setAttribute('aria-selected', active ? 'true' : 'false');
    });
    for (const id of valid) {
      const panel = document.getElementById('left-' + id);
      if (panel) panel.hidden = id !== tab;
    }
  }

  function toggleRightTab(tab) {
    const valid = ['edit', 'page', 'data', 'protect', 'xray', 'flow', 'settings'];
    if (!valid.includes(tab)) return;
    state.activeRightTab = tab;
    toggleRight(true);
    document.querySelectorAll('[data-right-tab]').forEach((btn) => {
      const active = btn.dataset.rightTab === tab;
      btn.classList.toggle('active', active);
      btn.setAttribute('aria-selected', active ? 'true' : 'false');
    });
    for (const id of valid) {
      const panel = document.getElementById('right-' + id);
      if (panel) panel.hidden = id !== tab;
    }
    if (tab === 'xray' && state.doc) {
      window.RustyXray?.refresh?.();
    } else if (tab === 'settings') {
      window.RustyPanels?.onSettingsChanged?.();
    }
  }

  function refreshCanvas() {
    window.RustyCanvas?.refresh?.();
  }

  function renderHighlights() {
    window.RustyCanvas?.renderHighlights?.();
  }

  async function openDemo() {
    try {
      const res = await api('/api/doc/demo', { method: 'POST', body: {} });
      applyDocUpdate(res, 'Loaded 6-page showcase demo', { clearOverlays: true, resetSearch: true });
    } catch (err) {
      toast('Demo load failed: ' + err.message, 'err');
    }
  }

  async function createBlank(opts) {
    try {
      const res = await api('/api/doc/blank', { method: 'POST', body: opts || { pages: 4, template: 'blank' } });
      applyDocUpdate(res, 'Created ' + (opts && opts.template ? opts.template : 'blank') + ' PDF', {
        clearOverlays: true,
        resetSearch: true,
      });
    } catch (err) {
      toast('Create failed: ' + err.message, 'err');
    }
  }

  const MAX_PDF_BYTES = 500 * 1024 * 1024;

  async function uploadPdfFile(file) {
    if (!file) return;
    const isPdf = file.type === 'application/pdf' || /\.pdf$/i.test(file.name || '');
    if (!isPdf) {
      toast('Please choose a PDF file', 'warn');
      return;
    }
    if (file.size > MAX_PDF_BYTES) {
      toast('PDF exceeds 500 MB limit (' + fmtBytes(file.size) + ')', 'err');
      return;
    }
    try {
      const buf = await file.arrayBuffer();
      const name = encodeURIComponent(file.name || 'document.pdf');
      const res = await api('/api/doc/upload?name=' + name, {
        method: 'POST',
        headers: { 'Content-Type': 'application/pdf' },
        body: buf,
      });
      applyDocUpdate(res, 'Opened ' + (file.name || 'PDF'), { clearOverlays: true, resetSearch: true });
    } catch (err) {
      toast('Upload failed: ' + err.message, 'err');
    }
  }

  async function openLocalPath(path) {
    try {
      const res = await api('/api/doc/open', { method: 'POST', body: { path } });
      applyDocUpdate(res, 'Opened ' + path, { clearOverlays: true, resetSearch: true });
    } catch (err) {
      toast('Open failed: ' + err.message, 'err');
    }
  }

  async function saveCurrent(path) {
    if (!state.doc) return;
    const dest = path || state.doc.sourcePath;
    if (!dest) {
      const input = document.getElementById('input-save-path');
      if (input) input.value = '/tmp/' + (state.doc.name || 'output.pdf');
      openModal('modal-save-path');
      return;
    }
    try {
      const res = await api('/api/doc/save', { method: 'POST', body: { path: dest } });
      state.doc.sourcePath = res.path || dest;
      state.doc.dirty = false;
      updateHeader();
      toast('Saved to ' + (res.path || dest), 'ok');
    } catch (err) {
      toast('Save failed: ' + err.message, 'err');
    }
  }

  function downloadCurrent() {
    if (!state.doc) return;
    const name = encodeURIComponent(state.doc.name || 'rusty-output.pdf');
    const url = assetUrl('/api/doc/download?name=' + name, false);
    const a = document.createElement('a');
    a.href = url;
    a.download = state.doc.name || 'rusty-output.pdf';
    document.body.appendChild(a);
    a.click();
    a.remove();
    toast('Downloading ' + (state.doc.name || 'PDF'), 'info');
  }

  async function undo() {
    if (!state.doc || !state.history.canUndo) return;
    try {
      const res = await api('/api/history/undo', { method: 'POST', body: {} });
      applyDocUpdate(res, 'Undid last change', { clearOverlays: true });
    } catch (err) {
      toast('Undo failed: ' + err.message, 'err');
    }
  }

  async function redo() {
    if (!state.doc || !state.history.canRedo) return;
    try {
      const res = await api('/api/history/redo', { method: 'POST', body: {} });
      applyDocUpdate(res, 'Redid change', { clearOverlays: true });
    } catch (err) {
      toast('Redo failed: ' + err.message, 'err');
    }
  }

  async function jumpHistory(index) {
    try {
      const res = await api('/api/history/jump', { method: 'POST', body: { index } });
      applyDocUpdate(res, 'Jumped to snapshot #' + index, { clearOverlays: true });
    } catch (err) {
      toast('Snapshot jump failed: ' + err.message, 'err');
    }
  }

  async function checkpoint(label) {
    if (!state.doc) return;
    try {
      const res = await api('/api/history/checkpoint', {
        method: 'POST',
        body: { label: label || 'Checkpoint' },
      });
      if (res.history) state.history = res.history;
      updateHeader();
      toast('Pinned snapshot checkpoint', 'ok');
    } catch (err) {
      toast('Checkpoint failed: ' + err.message, 'err');
    }
  }

  function isEditableTarget(target) {
    if (!target || !(target instanceof Element)) return false;
    const tag = target.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
    return target.isContentEditable;
  }

  function bindUi() {
    // Theme, Settings & reading filter initial state
    setTheme(state.theme);
    setReadingFilter(state.readingFilter);
    applySettings();

    document.getElementById('btn-settings')?.addEventListener('click', () => {
      toggleRightTab('settings');
    });

    // Getting Started Onboarding Modal
    document.querySelectorAll('[data-preset-choice]').forEach((card) => {
      card.addEventListener('click', () => {
        onboardingChoice = card.dataset.presetChoice === 'advanced' ? 'advanced' : 'simple';
        syncOnboardingUi(onboardingChoice);
      });
    });
    document.querySelectorAll('[data-ob-theme]').forEach((btn) => {
      btn.addEventListener('click', () => {
        setTheme(btn.dataset.obTheme);
        syncOnboardingUi(onboardingChoice);
      });
    });
    document.getElementById('btn-onboarding-confirm')?.addEventListener('click', () => {
      safeStorageSet(ONBOARDED_KEY, '1');
      setPreset(onboardingChoice, false);
      closeModal('modal-onboarding');
      toast(
        onboardingChoice === 'simple'
          ? 'Simple mode active — change anytime in Settings'
          : 'Advanced mode active — all studio tools unlocked',
        'ok'
      );
    });
    document.getElementById('btn-onboarding-skip')?.addEventListener('click', () => {
      safeStorageSet(ONBOARDED_KEY, '1');
      closeModal('modal-onboarding');
    });

    // Header actions
    document.getElementById('btn-toggle-left')?.addEventListener('click', () => toggleLeft());
    document.getElementById('btn-toggle-right')?.addEventListener('click', () => toggleRight());
    document.getElementById('btn-open-file')?.addEventListener('click', () => {
      document.getElementById('file-input-open')?.click();
    });
    document.getElementById('file-input-open')?.addEventListener('change', (e) => {
      const file = e.target.files && e.target.files[0];
      if (file) uploadPdfFile(file);
      e.target.value = '';
    });
    document.getElementById('btn-new-menu')?.addEventListener('click', () => openModal('modal-new-doc'));
    document.getElementById('btn-new-blank')?.addEventListener('click', () => openModal('modal-new-doc'));
    document.getElementById('btn-open-path')?.addEventListener('click', () => openModal('modal-open-path'));
    document.getElementById('btn-load-demo')?.addEventListener('click', openDemo);
    document.getElementById('doc-pill')?.addEventListener('click', () => toggleLeftTab('audit'));
    document.getElementById('btn-undo')?.addEventListener('click', undo);
    document.getElementById('btn-redo')?.addEventListener('click', redo);
    document.getElementById('btn-history')?.addEventListener('click', (e) => {
      e.stopPropagation();
      toggleHistoryPopover();
    });
    document.getElementById('btn-checkpoint')?.addEventListener('click', () => {
      const hist = state.history || { index: 0 };
      checkpoint('Checkpoint #' + (hist.index || 0));
    });
    document.getElementById('btn-theme')?.addEventListener('click', () => {
      setTheme(state.theme === 'dark' ? 'light' : 'dark');
    });
    document.getElementById('btn-palette')?.addEventListener('click', () => {
      if (window.RustyPalette && typeof window.RustyPalette.open === 'function') {
        window.RustyPalette.open();
      } else {
        openModal('modal-palette');
      }
    });
    document.getElementById('btn-ocr')?.addEventListener('click', () => {
      if (window.RustyPanels?.openOcrModal) {
        window.RustyPanels.openOcrModal();
      } else {
        openModal('modal-ocr');
      }
    });
    document.getElementById('btn-compress')?.addEventListener('click', () => {
      if (window.RustyPanels?.openCompressModal) {
        window.RustyPanels.openCompressModal();
      } else {
        openModal('modal-compress');
      }
    });
    document.getElementById('btn-save')?.addEventListener('click', () => saveCurrent());
    document.getElementById('btn-download')?.addEventListener('click', downloadCurrent);
    document.getElementById('btn-shortcuts-hint')?.addEventListener('click', () => openModal('modal-shortcuts'));

    // Welcome dropzone
    const dz = document.getElementById('dropzone');
    if (dz) {
      dz.addEventListener('click', () => document.getElementById('file-input-open')?.click());
      dz.addEventListener('keydown', (e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          document.getElementById('file-input-open')?.click();
        }
      });
    }

    // Dock tabs
    document.querySelectorAll('[data-left-tab]').forEach((btn) => {
      btn.addEventListener('click', () => toggleLeftTab(btn.dataset.leftTab));
    });
    document.querySelectorAll('[data-right-tab]').forEach((btn) => {
      btn.addEventListener('click', () => toggleRightTab(btn.dataset.rightTab));
    });

    // HUD controls
    document.querySelectorAll('[data-tool]').forEach((btn) => {
      btn.addEventListener('click', () => setTool(btn.dataset.tool));
    });
    document.querySelectorAll('[data-spread]').forEach((btn) => {
      btn.addEventListener('click', () => setSpread(btn.dataset.spread));
    });
    document.getElementById('hud-prev')?.addEventListener('click', () => goToPage(state.page - 1));
    document.getElementById('hud-next')?.addEventListener('click', () => goToPage(state.page + 1));
    const pageInput = document.getElementById('hud-page-input');
    if (pageInput) {
      pageInput.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') {
          goToPage(parseInt(pageInput.value, 10));
          pageInput.blur();
        } else if (e.key === 'Escape') {
          pageInput.value = String(state.page);
          pageInput.blur();
        }
      });
      pageInput.addEventListener('blur', () => {
        const parsed = parseInt(pageInput.value, 10);
        if (state.doc && !Number.isNaN(parsed) && parsed !== state.page) {
          goToPage(parsed);
        } else {
          pageInput.value = state.doc ? String(state.page) : '0';
        }
      });
    }
    document.getElementById('hud-zoom-out')?.addEventListener('click', () => setZoom(state.zoom - 0.15));
    document.getElementById('hud-zoom-in')?.addEventListener('click', () => setZoom(state.zoom + 0.15));
    document.getElementById('hud-zoom-val')?.addEventListener('click', () => setZoom(1));
    document.getElementById('hud-zoom-fit')?.addEventListener('click', () => setZoom('fit'));
    document.getElementById('hud-filter')?.addEventListener('click', cycleReadingFilter);

    // Close modals via data-close-modal
    document.querySelectorAll('[data-close-modal]').forEach((btn) => {
      btn.addEventListener('click', () => closeModal(btn.dataset.closeModal));
    });
    document.querySelectorAll('dialog.dialog-box').forEach(setupDialogDismiss);

    // New doc template chooser
    const tplHidden = document.getElementById('new-doc-template');
    document.querySelectorAll('#new-doc-templates .tpl-card').forEach((card) => {
      card.addEventListener('click', () => {
        document.querySelectorAll('#new-doc-templates .tpl-card').forEach((c) => c.classList.remove('active'));
        card.classList.add('active');
        if (tplHidden) tplHidden.value = card.dataset.template || 'blank';
      });
    });

    const sizeDims = {
      letter: [612, 792],
      a4: [595.28, 841.89],
      legal: [612, 1008],
      a3: [841.89, 1190.55],
    };

    document.getElementById('form-new-doc')?.addEventListener('submit', (e) => {
      e.preventDefault();
      const template = (document.getElementById('new-doc-template')?.value) || 'blank';
      const pages = Math.min(100, Math.max(1, parseInt(document.getElementById('new-doc-pages')?.value, 10) || 4));
      const sizeKey = (document.getElementById('new-doc-size')?.value) || 'letter';
      const dims = sizeDims[sizeKey] || sizeDims.letter;
      closeModal('modal-new-doc');
      createBlank({ pages, width: dims[0], height: dims[1], template });
    });

    document.getElementById('form-open-path')?.addEventListener('submit', (e) => {
      e.preventDefault();
      const path = (document.getElementById('input-open-path')?.value || '').trim();
      if (!path) return;
      closeModal('modal-open-path');
      openLocalPath(path);
    });

    document.getElementById('form-save-path')?.addEventListener('submit', (e) => {
      e.preventDefault();
      const path = (document.getElementById('input-save-path')?.value || '').trim();
      if (!path) return;
      closeModal('modal-save-path');
      saveCurrent(path);
    });

    // Dismiss history popover on outside click
    document.addEventListener('click', (e) => {
      const pop = document.getElementById('history-popover');
      const btn = document.getElementById('btn-history');
      if (pop && !pop.hidden && !pop.contains(e.target) && (!btn || !btn.contains(e.target))) {
        closeHistoryPopover();
      }
    });

    // Window-wide Drag & Drop PDF upload
    let dragDepth = 0;
    const overlay = document.getElementById('drop-overlay');
    function hasFiles(e) {
      return e.dataTransfer && Array.from(e.dataTransfer.types || []).includes('Files');
    }
    window.addEventListener('dragenter', (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      dragDepth += 1;
      if (overlay) overlay.hidden = false;
      dz?.classList.add('drag-over');
    });
    window.addEventListener('dragover', (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = 'copy';
    });
    window.addEventListener('dragleave', (e) => {
      if (!hasFiles(e)) return;
      dragDepth = Math.max(0, dragDepth - 1);
      if (dragDepth === 0) {
        if (overlay) overlay.hidden = true;
        dz?.classList.remove('drag-over');
      }
    });
    window.addEventListener('drop', (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      dragDepth = 0;
      if (overlay) overlay.hidden = true;
      dz?.classList.remove('drag-over');
      const file = e.dataTransfer.files && e.dataTransfer.files[0];
      if (file) uploadPdfFile(file);
    });

    // Global Keyboard Shortcuts
    window.addEventListener('keydown', (e) => {
      const mod = e.metaKey || e.ctrlKey;
      const key = e.key;
      const lower = key.toLowerCase();

      if (mod && lower === 'k') {
        e.preventDefault();
        if (window.RustyPalette && typeof window.RustyPalette.open === 'function') {
          window.RustyPalette.open();
        } else {
          openModal('modal-palette');
        }
        return;
      }

      if (mod && lower === 's') {
        e.preventDefault();
        saveCurrent();
        return;
      }

      if (mod && lower === 'o') {
        e.preventDefault();
        document.getElementById('file-input-open')?.click();
        return;
      }

      if (mod && lower === 'b') {
        e.preventDefault();
        toggleLeft();
        return;
      }

      if (mod && lower === 'z') {
        if (isEditableTarget(e.target)) return;
        e.preventDefault();
        if (e.shiftKey) redo();
        else undo();
        return;
      }

      if (mod && lower === 'y') {
        if (isEditableTarget(e.target)) return;
        e.preventDefault();
        redo();
        return;
      }

      if (key === 'Escape') {
        const pop = document.getElementById('history-popover');
        if (pop && !pop.hidden) {
          closeHistoryPopover();
          return;
        }
        if (window.RustyCanvas?.cancelTransient?.()) return;
        if (state.tool !== 'select') {
          setTool('select');
        }
        return;
      }

      // Pause single-key shortcuts while typing
      if (isEditableTarget(e.target) || mod || e.altKey) return;
      if (document.querySelector('dialog[open]')) return;

      if (key === '?') {
        e.preventDefault();
        openModal('modal-shortcuts');
        return;
      }

      if (!state.doc) return;

      if (lower === 'j' || key === ']') {
        e.preventDefault();
        goToPage(state.page + 1);
      } else if (lower === 'k' || key === '[') {
        e.preventDefault();
        goToPage(state.page - 1);
      } else if (key === 'g') {
        e.preventDefault();
        goToPage(1);
      } else if (key === 'G') {
        e.preventDefault();
        goToPage(state.doc.pageCount || 1);
      } else if (key === '+' || key === '=') {
        e.preventDefault();
        setZoom(state.zoom + 0.15);
      } else if (key === '-') {
        e.preventDefault();
        setZoom(state.zoom - 0.15);
      } else if (key === '0') {
        e.preventDefault();
        setZoom(1);
      } else if (lower === 'f') {
        e.preventDefault();
        setZoom('fit');
      } else if (lower === 'v') {
        setTool('select');
      } else if (lower === 'p') {
        setTool('pan');
      } else if (lower === 'r') {
        setTool('redact');
      } else if (lower === 't') {
        setTool('text');
      } else if (lower === 'n') {
        setTool('note');
      } else if (lower === 'h') {
        setTool('highlight');
      } else if (lower === 's') {
        setTool('ink');
      } else if (lower === 'c') {
        setTool('crop');
      } else if (key === 'Delete' || key === 'Backspace') {
        if (window.RustyCanvas?.deleteSelectedOverlay?.()) {
          e.preventDefault();
        }
      }
    });
  }

  async function boot() {
    updateHeader();
    try {
      const res = await api('/api/status');
      state.engines = res.engines || {};
      state.version = res.version || '';
      if (res.history) state.history = res.history;
      if (res.hasDoc && res.doc) {
        applyDocUpdate(res, '', { clearOverlays: true, resetSearch: true });
      } else {
        updateStatusBar();
      }
    } catch (err) {
      updateStatusBar();
      toast('Backend unreachable: ' + err.message, 'err');
    }
    if (!safeStorageGet(ONBOARDED_KEY, '')) {
      openOnboarding();
    }
  }

  window.Rusty = {
    state,
    settings,
    applySettings,
    setPreset,
    updateSetting,
    resetSettings,
    openOnboarding,
    api,
    apiRaw,
    assetUrl,
    applyDocUpdate,
    goToPage,
    setTool,
    setZoom,
    setSpread,
    setTheme,
    setReadingFilter,
    cycleReadingFilter,
    toggleLeft,
    toggleRight,
    toggleLeftTab,
    toggleRightTab,
    toast,
    openModal,
    closeModal,
    refreshCanvas,
    renderHighlights,
    el,
    svg,
    fmtBytes,
    esc,
    // Convenience session methods
    openDemo,
    createBlank,
    uploadPdfFile,
    openLocalPath,
    saveCurrent,
    downloadCurrent,
    undo,
    redo,
    jumpHistory,
    checkpoint,
    getPageMeta,
    updateStatusBar,
    updateHudReadout,
  };

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', () => {
      bindUi();
      boot();
    });
  } else {
    bindUi();
    boot();
  }
})();
