/* SPDX-License-Identifier: AGPL-3.0-only
 * Copyright (c) 2026 Prathamers / CinderPDF Contributors
 * This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF
 */

/* codename:rusty pdf — Developer X-Ray Mode (ui/xray.js)
 * Owns: #right-xray, <dialog id="modal-xray-obj">
 * Strictly XSS-safe DOM construction (never uses innerHTML).
 */
(() => {
  'use strict';

  const local = {
    initialized: false,
    filter: '',
    filterTimer: null,
    summary: null,
    historyStack: [],
    currentObj: null,
    modalTab: 'dict',     // 'dict' | 'stream' | 'json'
    streamView: 'ops',    // 'ops' | 'raw' | 'hex'
    opFilter: '',
    qpdfJson: null,
    loadingObj: false,
  };

  function R() { return window.Rusty || null; }
  function S() { return (R() && R().state) || { doc: null }; }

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
        } else if (k === 'disabled' || k === 'checked' || k === 'selected') {
          node[k] = Boolean(v);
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

  function fmtBytes(n) {
    if (R() && typeof R().fmtBytes === 'function') return R().fmtBytes(n);
    const num = Number(n) || 0;
    if (num < 1024) return `${num} B`;
    return `${(num / 1024).toFixed(1)} KB`;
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

  async function copyText(text, label = 'Copied') {
    try {
      await navigator.clipboard.writeText(text);
      toast(label, 'ok');
    } catch {
      toast('Clipboard unavailable', 'warn');
    }
  }

  // XSS-safe PDF dictionary tokenizer with clickable indirect references (`N G R`)
  function renderHighlightedDict(rawText) {
    const pre = el('pre', {
      class: 'code-block rp-mono',
      style: 'font-size:11px;line-height:1.55;white-space:pre-wrap;word-break:break-word;margin:0;max-height:300px;overflow:auto',
    });
    const text = String(rawText || '');
    const tokenRe = /(\b(\d+)\s+(\d+)\s+R\b)|(\/[A-Za-z0-9._+#-]+)|(\((?:\\.|[^\\)])*\))|(-?\d+(?:\.\d+)?)/g;
    let last = 0;
    let match;
    while ((match = tokenRe.exec(text)) !== null) {
      if (match.index > last) {
        pre.appendChild(document.createTextNode(text.slice(last, match.index)));
      }
      if (match[1]) {
        const refId = parseInt(match[2], 10);
        pre.appendChild(el('button', {
          type: 'button',
          class: 'rp-dict-ref',
          title: `Inspect object ${refId}`,
          onclick: () => inspectObject(refId, true),
        }, match[1]));
      } else if (match[4]) {
        pre.appendChild(el('span', { class: 'rp-dict-key' }, match[4]));
      } else if (match[5]) {
        pre.appendChild(el('span', { class: 'rp-dict-str' }, match[5]));
      } else if (match[6]) {
        pre.appendChild(el('span', { class: 'rp-dict-num' }, match[6]));
      }
      last = tokenRe.lastIndex;
    }
    if (last < text.length) pre.appendChild(document.createTextNode(text.slice(last)));
    return pre;
  }

  // ── #right-xray Panel ───────────────────────────────────────────────────────
  function renderPanel() {
    const host = document.getElementById('right-xray');
    if (!host) return;
    clear(host);

    if (!S().doc) {
      host.appendChild(el('div', { class: 'rp-empty' },
        el('div', { class: 'rp-empty-title' }, 'Developer X-Ray'),
        el('div', { class: 'rp-empty-sub' }, 'Open a PDF to inspect raw objects, xref tables, indirect references, and content streams.')
      ));
      return;
    }

    const sum = local.summary;

    // Header summary strip
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'rp-between', style: 'margin-bottom:6px' },
        el('div', { class: 'section-title', style: 'margin:0' }, 'PDF Object Structure'),
        el('div', { class: 'rp-row' },
          el('button', { class: 'btn rp-btn-xs', onclick: openQpdfJson }, 'qpdf JSON'),
          el('button', { class: 'btn rp-btn-xs', onclick: refresh }, 'Refresh')
        )
      ),
      sum ? el('div', { class: 'rp-row-wrap' },
        el('span', { class: 'badge rp-mono' }, sum.header || '%PDF-?'),
        el('span', { class: 'badge rp-mono' }, `XRef: ${sum.xrefKind || '?'}`),
        el('span', { class: 'badge rp-mono' }, `${sum.totalObjects ?? 0} objs`)
      ) : el('div', { class: 'rp-note' }, 'Loading object table...')
    ));

    // Filter controls
    const filterIn = el('input', {
      class: 'input rp-mono',
      placeholder: 'Filter: Font, Page, Annot, Stream, JS, or ID...',
      value: local.filter,
      oninput: (e) => {
        local.filter = e.target.value;
        clearTimeout(local.filterTimer);
        local.filterTimer = setTimeout(refresh, 200);
      },
      onkeydown: (e) => {
        if (e.key === 'Enter') {
          clearTimeout(local.filterTimer);
          refresh();
        }
      },
    });
    const quickFilters = ['', 'Page', 'Font', 'Annot', 'Stream', 'JS', 'XObject', 'Metadata'];
    host.appendChild(el('div', { class: 'section' },
      el('div', { class: 'rp-stack' },
        filterIn,
        el('div', { class: 'rp-row-wrap' },
          quickFilters.map((qf) => el('button', {
            type: 'button',
            class: `rp-chip${local.filter === qf ? ' is-active' : ''}`,
            onclick: () => {
              local.filter = qf;
              refresh();
            },
          }, qf || 'All'))
        )
      )
    ));

    // Object table
    const objs = (sum && Array.isArray(sum.objects)) ? sum.objects : [];
    const wrap = el('div', { class: 'table-wrap', style: 'max-height:calc(100vh - 280px);overflow:auto;border:1px solid var(--border,rgba(128,128,120,.2))' });
    if (!sum) {
      wrap.appendChild(el('div', { class: 'rp-empty', style: 'border:0' }, 'Fetching XRef objects...'));
    } else if (!objs.length) {
      wrap.appendChild(el('div', { class: 'rp-empty', style: 'border:0' }, 'No matching PDF objects.'));
    } else {
      const tbl = el('table', { class: 'rp-table' },
        el('thead', null,
          el('tr', null,
            el('th', null, 'ID'),
            el('th', null, 'Type / Subtype'),
            el('th', null, 'Size'),
            el('th', null, 'Stream')
          )
        ),
        el('tbody', null,
          objs.map((o) => {
            const typeStr = [o.objType, o.subtype].filter(Boolean).join(' / ') || '—';
            return el('tr', {
              class: 'is-click',
              title: o.preview || `Object ${o.id} ${o.gen} R`,
              onclick: () => inspectObject(o.id, true),
            },
              el('td', { class: 'rp-mono', style: 'font-weight:600;color:var(--accent,#D94E28)' }, `${o.id} ${o.gen}`),
              el('td', { class: 'rp-mono', style: 'max-width:120px;overflow:hidden;text-overflow:ellipsis' }, typeStr),
              el('td', { class: 'rp-mono' }, fmtBytes(o.size || 0)),
              el('td', { class: 'rp-mono' }, o.hasStream ? el('span', { class: 'badge' }, fmtBytes(o.streamLen || 0)) : '—')
            );
          })
        )
      );
      wrap.appendChild(tbl);
    }
    host.appendChild(wrap);
  }

  // ── <dialog id="modal-xray-obj"> ────────────────────────────────────────────
  function renderModal() {
    const dlg = document.getElementById('modal-xray-obj');
    if (!dlg) return;
    clear(dlg);
    dlg.classList.add('dialog-box');

    const obj = local.currentObj;
    const stack = local.historyStack;

    const headerTitle = local.modalTab === 'json'
      ? 'qpdf JSON Structure'
      : obj ? `Object ${obj.id} ${obj.gen ?? 0} R` : 'Object Inspector';

    const container = el('div', { style: 'width:min(820px,94vw);max-height:86vh;display:flex;flex-direction:column;padding:14px;gap:10px' });

    // Top bar
    container.appendChild(el('div', { class: 'rp-between', style: 'border-bottom:1px solid var(--border,rgba(128,128,120,.2));padding-bottom:8px' },
      el('div', { class: 'rp-row' },
        el('button', {
          class: 'btn rp-btn-xs',
          disabled: stack.length <= 1 || local.modalTab === 'json',
          onclick: () => {
            if (stack.length > 1) {
              stack.pop();
              const prevId = stack[stack.length - 1];
              inspectObject(prevId, false);
            }
          },
        }, '← Back'),
        el('span', { class: 'rp-mono', style: 'font-size:13px;font-weight:700' }, headerTitle)
      ),
      el('button', { class: 'btn btn-ghost rp-btn-xs', onclick: closeModal }, 'Close')
    ));

    // Breadcrumbs
    if (stack.length && local.modalTab !== 'json') {
      const crumbs = el('div', { class: 'rp-row-wrap', style: 'font-size:11px' });
      stack.forEach((cid, i) => {
        if (i > 0) crumbs.appendChild(el('span', { style: 'color:var(--ink-2,#787872)' }, '›'));
        crumbs.appendChild(el('button', {
          type: 'button',
          class: `rp-crumb${i === stack.length - 1 ? ' is-last' : ''}`,
          onclick: () => {
            local.historyStack = stack.slice(0, i + 1);
            inspectObject(cid, false);
          },
        }, `${cid} R`));
      });
      container.appendChild(crumbs);
    }

    // Tabs
    const hasStream = Boolean(obj && (obj.decompressedStream || (Array.isArray(obj.streamOps) && obj.streamOps.length) || obj.hexPreview));
    container.appendChild(el('div', { class: 'seg' },
      el('button', { type: 'button', class: local.modalTab === 'dict' ? 'seg-btn active' : 'seg-btn', onclick: () => { local.modalTab = 'dict'; renderModal(); } }, 'Dictionary & Refs'),
      el('button', { type: 'button', class: local.modalTab === 'stream' ? 'seg-btn active' : 'seg-btn', disabled: !hasStream && local.modalTab !== 'stream', onclick: () => { local.modalTab = 'stream'; renderModal(); } }, 'Content Stream'),
      el('button', { type: 'button', class: local.modalTab === 'json' ? 'seg-btn active' : 'seg-btn', onclick: openQpdfJson }, 'qpdf JSON')
    ));

    // Body
    const body = el('div', { style: 'overflow-y:auto;flex:1;display:flex;flex-direction:column;gap:10px;min-height:200px' });

    if (local.modalTab === 'json') {
      if (local.qpdfJson === null) {
        body.appendChild(el('div', { class: 'rp-empty' }, 'Loading qpdf JSON...'));
      } else {
        body.appendChild(el('div', { class: 'rp-between' },
          el('span', { class: 'rp-note' }, 'Truncated cleanly at 120 KB when large.'),
          el('button', { class: 'btn rp-btn-xs', onclick: () => copyText(local.qpdfJson, 'qpdf JSON copied') }, 'Copy JSON')
        ));
        body.appendChild(el('pre', {
          class: 'code-block rp-mono',
          style: 'font-size:10px;white-space:pre-wrap;word-break:break-word;margin:0;max-height:54vh;overflow:auto',
        }, local.qpdfJson));
      }
    } else if (local.loadingObj) {
      body.appendChild(el('div', { class: 'rp-empty' }, 'Inspecting PDF object...'));
    } else if (!obj) {
      body.appendChild(el('div', { class: 'rp-empty' }, 'Select an object from the X-Ray table.'));
    } else if (local.modalTab === 'dict') {
      body.appendChild(renderHighlightedDict(obj.rawDict || obj.rawText || ''));

      if (Array.isArray(obj.refs) && obj.refs.length) {
        body.appendChild(el('div', null,
          el('div', { class: 'rp-label', style: 'margin-bottom:4px' }, `Indirect References (${obj.refs.length})`),
          el('div', { class: 'rp-row-wrap' },
            obj.refs.map((rid) => el('button', {
              type: 'button',
              class: 'rp-dict-ref',
              onclick: () => inspectObject(rid, true),
            }, `${rid} 0 R`))
          )
        ));
      }

      // Live Dictionary Key Patcher
      const keyIn = el('input', { class: 'input rp-mono', placeholder: '/Rotate or /Title' });
      const valIn = el('input', { class: 'input rp-mono', placeholder: '90 or (New Title) or true' });
      body.appendChild(el('div', { class: 'section', style: 'border:1px solid var(--border,rgba(128,128,120,.24));padding:10px;margin:0' },
        el('div', { class: 'section-title' }, 'Live Dictionary Key Patcher'),
        el('div', { class: 'rp-grid-2', style: 'margin-bottom:6px' },
          el('label', { class: 'rp-field' }, el('span', { class: 'rp-label' }, 'Key'), keyIn),
          el('label', { class: 'rp-field' }, el('span', { class: 'rp-label' }, 'Raw PDF Value'), valIn)
        ),
        el('div', { class: 'rp-between' },
          el('span', { class: 'rp-note' }, 'Patches object live as an undoable snapshot and re-renders canvas.'),
          el('button', {
            class: 'btn btn-primary rp-btn-sm',
            onclick: async () => {
              const key = keyIn.value.trim();
              const value = valIn.value.trim();
              if (!key || !value) return toast('Provide both key and value', 'warn');
              try {
                const res = await api('/api/xray/patch', {
                  method: 'POST',
                  body: JSON.stringify({ id: obj.id, key, value }),
                });
                if (R() && typeof R().applyDocUpdate === 'function') {
                  R().applyDocUpdate(res, `Patched ${obj.id} 0 R ${key}`);
                }
                local.qpdfJson = null;
                await inspectObject(obj.id, false);
                await refresh();
              } catch (err) {
                toast(`Patch failed: ${err.message}`, 'err');
              }
            },
          }, 'Patch Object')
        )
      ));
    } else if (local.modalTab === 'stream') {
      const ops = Array.isArray(obj.streamOps) ? obj.streamOps : [];
      const tbody = el('tbody', null);
      const fillOps = () => {
        clear(tbody);
        const needle = local.opFilter.trim().toLowerCase();
        const filtered = needle
          ? ops.filter((op) =>
            String(op.op || '').toLowerCase().includes(needle) ||
            String(op.desc || '').toLowerCase().includes(needle) ||
            (Array.isArray(op.args) ? op.args.join(' ') : '').toLowerCase().includes(needle)
          )
          : ops;
        if (!filtered.length) {
          tbody.appendChild(el('tr', null, el('td', { colspan: '3', style: 'text-align:center;color:var(--ink-2,#787872);padding:14px' }, 'No operators match filter')));
          return;
        }
        filtered.forEach((op) => tbody.appendChild(el('tr', null,
          el('td', { class: 'rp-mono', style: 'font-weight:700;color:var(--accent,#D94E28)' }, op.op || ''),
          el('td', { class: 'rp-mono', style: 'font-size:10px;white-space:normal;word-break:break-all' }, Array.isArray(op.args) ? op.args.join(' ') : String(op.args || '')),
          el('td', { style: 'font-size:11px;white-space:normal' }, op.desc || '')
        )));
      };
      const opFilterIn = el('input', {
        class: 'input rp-mono rp-btn-xs',
        placeholder: 'Filter operator (e.g. Tj, Tm, cm, re)...',
        value: local.opFilter,
        style: 'width:240px',
        oninput: (e) => {
          local.opFilter = e.target.value;
          fillOps();
        },
      });
      body.appendChild(el('div', { class: 'rp-between' },
        el('div', { class: 'seg' },
          el('button', { type: 'button', class: local.streamView === 'ops' ? 'seg-btn active' : 'seg-btn', onclick: () => { local.streamView = 'ops'; renderModal(); } }, `Ops (${ops.length})`),
          el('button', { type: 'button', class: local.streamView === 'raw' ? 'seg-btn active' : 'seg-btn', onclick: () => { local.streamView = 'raw'; renderModal(); } }, 'Raw Stream'),
          el('button', { type: 'button', class: local.streamView === 'hex' ? 'seg-btn active' : 'seg-btn', onclick: () => { local.streamView = 'hex'; renderModal(); } }, 'Hex Dump')
        ),
        local.streamView === 'ops' ? opFilterIn : null
      ));

      if (local.streamView === 'ops') {
        fillOps();
        body.appendChild(el('div', { class: 'table-wrap', style: 'max-height:46vh;overflow:auto;border:1px solid var(--border,rgba(128,128,120,.2))' },
          el('table', { class: 'rp-table' },
            el('thead', null, el('tr', null, el('th', null, 'Op'), el('th', null, 'Args'), el('th', null, 'Description'))),
            tbody
          )
        ));
      } else if (local.streamView === 'raw') {
        body.appendChild(el('pre', {
          class: 'code-block rp-mono',
          style: 'font-size:10px;white-space:pre-wrap;word-break:break-word;margin:0;max-height:46vh;overflow:auto',
        }, obj.decompressedStream || '(empty stream)'));
      } else {
        body.appendChild(el('pre', {
          class: 'code-block rp-mono',
          style: 'font-size:10px;white-space:pre;overflow:auto;margin:0;max-height:46vh',
        }, obj.hexPreview || '(no hex preview)'));
      }
    }

    container.appendChild(body);
    dlg.appendChild(container);
  }

  function openModal() {
    const dlg = document.getElementById('modal-xray-obj');
    if (!dlg || dlg.open) return;
    if (R() && typeof R().openModal === 'function') R().openModal('modal-xray-obj');
    else dlg.showModal();
  }

  function closeModal() {
    const dlg = document.getElementById('modal-xray-obj');
    if (!dlg || !dlg.open) return;
    if (R() && typeof R().closeModal === 'function') R().closeModal('modal-xray-obj');
    else dlg.close();
  }

  async function refresh() {
    if (!local.initialized) init();
    if (!S().doc) {
      local.summary = null;
      local.qpdfJson = null;
      renderPanel();
      return;
    }
    try {
      const q = `/api/xray/objects?limit=250&filter=${encodeURIComponent(local.filter || '')}`;
      const res = await api(q);
      local.summary = res;
      renderPanel();
    } catch (err) {
      toast(`X-Ray load failed: ${err.message}`, 'err');
    }
  }

  async function inspectObject(id, pushHistory = true) {
    if (!S().doc) return toast('Open a PDF first', 'warn');
    if (pushHistory) {
      if (local.historyStack[local.historyStack.length - 1] !== id) {
        local.historyStack.push(id);
      }
    }
    local.modalTab = 'dict';
    local.loadingObj = true;
    local.opFilter = '';
    openModal();
    renderModal();
    try {
      const res = await api(`/api/xray/object/${encodeURIComponent(id)}`);
      local.currentObj = res;
      local.loadingObj = false;
      renderModal();
    } catch (err) {
      local.loadingObj = false;
      local.currentObj = null;
      toast(`Object ${id} failed: ${err.message}`, 'err');
      renderModal();
    }
  }

  async function openQpdfJson() {
    if (!S().doc) return toast('Open a PDF first', 'warn');
    local.modalTab = 'json';
    openModal();
    renderModal();
    if (local.qpdfJson !== null) return;
    try {
      const res = await api('/api/xray/qpdf_json');
      local.qpdfJson = typeof res.json === 'string' ? res.json : JSON.stringify(res.json, null, 2);
      renderModal();
    } catch (err) {
      local.qpdfJson = `Error: ${err.message}`;
      renderModal();
    }
  }

  function init() {
    if (local.initialized) return;
    local.initialized = true;
    const dlg = document.getElementById('modal-xray-obj');
    if (dlg) {
      dlg.addEventListener('click', (e) => { if (e.target === dlg) closeModal(); });
    }
    renderPanel();
  }

  function onReady(fn) {
    if (document.readyState !== 'loading') fn();
    else document.addEventListener('DOMContentLoaded', fn, { once: true });
  }

  window.RustyXray = { init, refresh, inspectObject, openQpdfJson };
  onReady(init);
})();
