/* SPDX-License-Identifier: AGPL-3.0-only
 * Copyright (c) 2026 Prathamers / CinderPDF Contributors
 * This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF
 */

/* ==========================================================================
   codename:rusty pdf — Precision Drafting Canvas (window.RustyCanvas)
   Multi-DPI rendering · Spreads · Overlays · Redaction · Signature Pad · Crop
   ========================================================================== */
(function () {
  'use strict';

  const DPI_TIERS = [72, 96, 120, 144, 192, 216, 288];

  let nextOverlayId = 1;
  let selectedOverlayId = null;
  let activeComposer = null;
  let activeScrollLock = false;

  // Signature pad state
  const sigState = {
    strokes: [],
    current: null,
    color: '#161614',
    width: 2.4,
    anchor: null, // { page, x, y } in PDF pt
    initialized: false,
  };

  function pickDpi(zoom, isGrid) {
    if (isGrid) return 84;
    const dpr = Math.min(2.5, Math.max(1, window.devicePixelRatio || 1));
    const needed = 72 * zoom * dpr;
    for (const tier of DPI_TIERS) {
      if (tier >= needed - 2) return tier;
    }
    return DPI_TIERS[DPI_TIERS.length - 1];
  }

  function getSheetDims(meta) {
    const w = (meta && Number(meta.width)) || 612;
    const h = (meta && Number(meta.height)) || 792;
    const rot = Math.abs(((meta && Number(meta.rotation)) || 0) % 180);
    // Keep reported dimensions unless rotated and unswapped; img.onload refines ratio
    return rot === 90 ? { w: h, h: w } : { w, h };
  }

  function computeFitZoom(mode) {
    const scroll = document.getElementById('stage-scroll');
    const doc = Rusty.state.doc;
    if (!scroll || !doc) return 1;
    const meta = Rusty.getPageMeta(Rusty.state.page);
    const dims = getSheetDims(meta);
    const availW = Math.max(220, scroll.clientWidth - 96);
    const availH = Math.max(220, scroll.clientHeight - 168);
    if (mode === 'width') {
      const target = Rusty.state.spread === 'dual' ? (availW - 24) / 2 : availW;
      return clampZoom(target / dims.w);
    }
    const zW = (Rusty.state.spread === 'dual' ? (availW - 24) / 2 : availW) / dims.w;
    const zH = availH / dims.h;
    return clampZoom(Math.min(zW, zH));
  }

  function clampZoom(z) {
    return Math.min(4.0, Math.max(0.25, Math.round(z * 100) / 100));
  }

  function screenToPdf(sheetEl, clientX, clientY) {
    const rect = sheetEl.getBoundingClientRect();
    const wPt = Number(sheetEl.dataset.wPt) || 612;
    const hPt = Number(sheetEl.dataset.hPt) || 792;
    const x = Math.min(wPt, Math.max(0, ((clientX - rect.left) / Math.max(1, rect.width)) * wPt));
    const y = Math.min(hPt, Math.max(0, ((clientY - rect.top) / Math.max(1, rect.height)) * hPt));
    return { x, y, wPt, hPt };
  }

  function pct(val, total) {
    return ((val / Math.max(1, total)) * 100).toFixed(4) + '%';
  }

  function buildSheet(pageMeta) {
    const pageNum = pageMeta.page;
    const dims = getSheetDims(pageMeta);
    const isGrid = Rusty.state.spread === 'grid';
    const dpi = pickDpi(Rusty.state.zoom, isGrid);
    const ver = (Rusty.state.doc && Rusty.state.doc.shortHash) || '0';

    const frame = Rusty.el('div', {
      className: 'sheet-frame' + (pageNum === Rusty.state.page ? ' is-active' : ''),
      dataset: { page: String(pageNum) },
    });

    const sheet = Rusty.el('div', {
      className: 'pdf-sheet',
      dataset: {
        page: String(pageNum),
        wPt: String(dims.w),
        hPt: String(dims.h),
        dpi: String(dpi),
      },
      style: isGrid
        ? { width: '100%', aspectRatio: dims.w + ' / ' + dims.h }
        : {
            width: Math.round(dims.w * Rusty.state.zoom) + 'px',
            height: Math.round(dims.h * Rusty.state.zoom) + 'px',
          },
    });

    const img = Rusty.el('img', {
      className: 'pdf-page-img',
      src: Rusty.assetUrl('/api/page/' + pageNum + '/render?dpi=' + dpi, ver),
      alt: 'Page ' + pageNum,
      draggable: 'false',
      loading: pageNum <= 3 || isGrid ? 'eager' : 'lazy',
      decoding: 'async',
    });

    img.addEventListener('load', () => {
      if (!img.naturalWidth || !img.naturalHeight) return;
      const imgRatio = img.naturalWidth / img.naturalHeight;
      const metaRatio = dims.w / dims.h;
      if (Math.abs(imgRatio - metaRatio) / metaRatio > 0.025) {
        const adjH = dims.w / imgRatio;
        sheet.dataset.hPt = String(adjH);
        if (isGrid) {
          sheet.style.aspectRatio = dims.w + ' / ' + adjH;
        } else {
          sheet.style.height = Math.round(adjH * Rusty.state.zoom) + 'px';
        }
        renderSheetOverlays(sheet);
      }
    });

    const overlayLayer = Rusty.el('div', { className: 'pdf-overlay-layer' },
      Rusty.el('div', { className: 'layer-search' }),
      Rusty.el('div', { className: 'layer-pii' }),
      Rusty.el('div', { className: 'layer-pending' }),
      Rusty.el('div', { className: 'layer-draft' })
    );

    sheet.appendChild(img);
    sheet.appendChild(overlayLayer);

    const total = (Rusty.state.doc && Rusty.state.doc.pageCount) || 1;
    const labelStr = String(pageNum).padStart(2, '0') + ' / ' + String(total).padStart(2, '0');
    const caption = Rusty.el('div', { className: 'sheet-caption tabular' },
      Rusty.el('span', {}, labelStr),
      !isGrid
        ? Rusty.el('span', { className: 'dim' }, Math.round(dims.w) + ' × ' + Math.round(dims.h) + ' pt')
        : null
    );

    bindSheetEvents(sheet);

    frame.appendChild(sheet);
    frame.appendChild(caption);
    return frame;
  }

  function refresh() {
    const container = document.getElementById('pages-container');
    if (!container) return;
    const doc = Rusty.state.doc;
    if (!doc) {
      container.replaceChildren();
      updatePendingBar();
      return;
    }

    const spread = Rusty.state.spread || 'single';
    container.className = 'pages-container mode-' + spread;

    const pages = Array.isArray(doc.pages) && doc.pages.length
      ? doc.pages
      : Array.from({ length: doc.pageCount || 1 }, (_, i) => ({
          page: i + 1, width: 612, height: 792, rotation: 0,
        }));

    cancelTransient();
    container.replaceChildren();
    const frag = document.createDocumentFragment();
    for (const pm of pages) {
      frag.appendChild(buildSheet(pm));
    }
    container.appendChild(frag);

    renderHighlights();
    updatePageLabels();
    updatePendingBar();
    updateToolState();
  }

  function applyZoom() {
    const container = document.getElementById('pages-container');
    if (!container || !Rusty.state.doc) return;
    if (Rusty.state.spread === 'grid') return;

    const dpi = pickDpi(Rusty.state.zoom, false);
    const ver = Rusty.state.doc.shortHash || '0';

    container.querySelectorAll('.pdf-sheet').forEach((sheet) => {
      const wPt = Number(sheet.dataset.wPt) || 612;
      const hPt = Number(sheet.dataset.hPt) || 792;
      sheet.style.width = Math.round(wPt * Rusty.state.zoom) + 'px';
      sheet.style.height = Math.round(hPt * Rusty.state.zoom) + 'px';

      const prevDpi = Number(sheet.dataset.dpi) || 0;
      if (dpi > prevDpi) {
        const img = sheet.querySelector('.pdf-page-img');
        const pageNum = Number(sheet.dataset.page);
        if (img && pageNum) {
          sheet.dataset.dpi = String(dpi);
          img.src = Rusty.assetUrl('/api/page/' + pageNum + '/render?dpi=' + dpi, ver);
        }
      }
    });

    // Update pending text font sizes proportionally
    container.querySelectorAll('.ov-text, .ov-callout').forEach((node) => {
      const basePt = Number(node.dataset.fontPt);
      if (basePt) {
        node.style.fontSize = Math.max(7, basePt * Rusty.state.zoom) + 'px';
      }
    });
  }

  function scrollToPage(page) {
    const container = document.getElementById('pages-container');
    const scroll = document.getElementById('stage-scroll');
    if (!container || !scroll) return;
    const frame = container.querySelector('.sheet-frame[data-page="' + page + '"]');
    if (frame) {
      activeScrollLock = true;
      frame.scrollIntoView({ behavior: 'smooth', block: 'start' });
      setTimeout(() => { activeScrollLock = false; }, 380);
    }
    updatePageLabels();
  }

  function updatePageLabels() {
    document.querySelectorAll('.sheet-frame').forEach((frame) => {
      frame.classList.toggle('is-active', Number(frame.dataset.page) === Rusty.state.page);
    });
  }

  function updateToolState() {
    const scroll = document.getElementById('stage-scroll');
    if (scroll) scroll.dataset.tool = Rusty.state.tool;
    if (Rusty.state.tool !== 'select') {
      selectedOverlayId = null;
      document.querySelectorAll('.ov-item.is-selected').forEach((n) => n.classList.remove('is-selected'));
    }
  }

  function renderHighlights() {
    document.querySelectorAll('.pdf-sheet').forEach((sheet) => renderSheetOverlays(sheet));
    updatePendingBar();
  }

  function renderSheetOverlays(sheet) {
    const pageNum = Number(sheet.dataset.page);
    const wPt = Number(sheet.dataset.wPt) || 612;
    const hPt = Number(sheet.dataset.hPt) || 792;

    const searchLayer = sheet.querySelector('.layer-search');
    const piiLayer = sheet.querySelector('.layer-pii');
    const pendingLayer = sheet.querySelector('.layer-pending');

    if (searchLayer) {
      searchLayer.replaceChildren();
      const matches = (Rusty.state.searchMatches || []).filter((m) => m.page === pageNum);
      for (const m of matches) {
        searchLayer.appendChild(Rusty.el('div', {
          className: 'hl-search',
          title: m.text || m.snippet || 'Match',
          style: {
            left: pct(m.x, wPt),
            top: pct(m.y, hPt),
            width: pct(Math.max(4, m.w), wPt),
            height: pct(Math.max(4, m.h), hPt),
          },
        }));
      }
    }

    if (piiLayer) {
      piiLayer.replaceChildren();
      const pii = (Rusty.state.piiMatches || []).filter((m) => m.page === pageNum);
      for (const m of pii) {
        const box = Rusty.el('div', {
          className: 'hl-pii',
          title: (m.kind || 'PII').toUpperCase() + ': ' + (m.masked || '') + ' — click to stage redaction',
          style: {
            left: pct(m.x, wPt),
            top: pct(m.y, hPt),
            width: pct(Math.max(6, m.w), wPt),
            height: pct(Math.max(6, m.h), hPt),
          },
          onclick: (e) => {
            e.stopPropagation();
            stageOverlay({
              kind: 'redact',
              page: pageNum,
              x: m.x - 1.5,
              y: m.y - 1.5,
              w: m.w + 3,
              h: m.h + 3,
              label: (document.getElementById('pending-redact-label')?.value || '').trim()
                || (m.kind || 'PII').toUpperCase(),
            });
            Rusty.toast('Staged redaction for ' + (m.kind || 'PII') + ' — click Burn In', 'info');
          },
        },
          Rusty.el('span', { className: 'hl-pii-tag' }, (m.kind || 'PII').toUpperCase())
        );
        piiLayer.appendChild(box);
      }
    }

    if (pendingLayer) {
      pendingLayer.replaceChildren();
      const items = (Rusty.state.pendingOverlays || []).filter((it) => it.page === pageNum);
      const renderedGroups = new Set();

      for (const item of items) {
        if (item.kind === 'ink' && item.groupId) {
          if (renderedGroups.has(item.groupId)) continue;
          renderedGroups.add(item.groupId);
          const groupItems = items.filter((g) => g.groupId === item.groupId);
          pendingLayer.appendChild(buildInkGroupNode(groupItems, sheet, wPt, hPt));
        } else {
          pendingLayer.appendChild(buildOverlayNode(item, sheet, wPt, hPt));
        }
      }
    }
  }

  function buildInkGroupNode(groupItems, sheet, wPt, hPt) {
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const g of groupItems) {
      minX = Math.min(minX, g.x);
      minY = Math.min(minY, g.y);
      maxX = Math.max(maxX, g.x + (g.w || 40));
      maxY = Math.max(maxY, g.y + (g.h || 20));
    }
    const bw = Math.max(12, maxX - minX);
    const bh = Math.max(12, maxY - minY);
    const first = groupItems[0];

    const svgEl = Rusty.svg('svg', {
      class: 'ov-ink-svg',
      viewBox: minX + ' ' + minY + ' ' + bw + ' ' + bh,
      preserveAspectRatio: 'none',
    });

    for (const g of groupItems) {
      if (!Array.isArray(g.points) || g.points.length < 2) continue;
      const d = pointsToPath(g.points);
      svgEl.appendChild(Rusty.svg('path', {
        d,
        fill: 'none',
        stroke: g.color || '#161614',
        'stroke-width': String(g.strokeWidth || 2),
        'stroke-linecap': 'round',
        'stroke-linejoin': 'round',
      }));
    }

    const wrap = Rusty.el('div', {
      className: 'ov-item ov-stamp' + (selectedOverlayId === first.groupId ? ' is-selected' : ''),
      dataset: { oid: first.groupId },
      style: {
        left: pct(minX, wPt),
        top: pct(minY, hPt),
        width: pct(bw, wPt),
        height: pct(bh, hPt),
      },
    },
      svgEl,
      Rusty.el('button', {
        type: 'button',
        className: 'ov-del',
        title: 'Remove signature',
        onclick: (e) => {
          e.stopPropagation();
          removeOverlayById(first.groupId);
        },
      }, '×')
    );

    attachOverlayDrag(wrap, first.groupId, sheet, true);
    return wrap;
  }

  function pointsToPath(pts) {
    if (!pts.length) return '';
    let d = 'M ' + pts[0][0].toFixed(2) + ' ' + pts[0][1].toFixed(2);
    for (let i = 1; i < pts.length - 1; i += 1) {
      const mx = (pts[i][0] + pts[i + 1][0]) / 2;
      const my = (pts[i][1] + pts[i + 1][1]) / 2;
      d += ' Q ' + pts[i][0].toFixed(2) + ' ' + pts[i][1].toFixed(2) + ' ' + mx.toFixed(2) + ' ' + my.toFixed(2);
    }
    const last = pts[pts.length - 1];
    d += ' L ' + last[0].toFixed(2) + ' ' + last[1].toFixed(2);
    return d;
  }

  function buildOverlayNode(item, sheet, wPt, hPt) {
    const isSel = selectedOverlayId === item.id;
    let extraClass = '';
    const content = [];
    const style = {
      left: pct(item.x, wPt),
      top: pct(item.y, hPt),
    };

    if (item.kind === 'redact') {
      extraClass = 'ov-redact';
      style.width = pct(Math.max(8, item.w || 60), wPt);
      style.height = pct(Math.max(8, item.h || 16), hPt);
      if (item.label) {
        content.push(Rusty.el('span', { className: 'ov-redact-label' }, item.label));
      }
    } else if (item.kind === 'highlight') {
      extraClass = 'ov-highlight';
      style.width = pct(Math.max(8, item.w || 60), wPt);
      style.height = pct(Math.max(6, item.h || 14), hPt);
    } else if (item.kind === 'rect') {
      extraClass = 'ov-rect';
      style.width = pct(Math.max(8, item.w || 40), wPt);
      style.height = pct(Math.max(8, item.h || 24), hPt);
    } else if (item.kind === 'text') {
      extraClass = 'ov-text';
      style.minWidth = pct(40, wPt);
      style.fontSize = Math.max(7, (item.fontSize || 12) * Rusty.state.zoom) + 'px';
      if (item.color) style.color = item.color;
      content.push(document.createTextNode(item.text || 'Text'));
    } else if (item.kind === 'note') {
      extraClass = 'ov-note';
      style.width = '20px';
      style.height = '20px';
      content.push(document.createTextNode('N'));
    } else if (item.kind === 'callout') {
      extraClass = 'ov-callout';
      style.width = pct(Math.max(60, item.w || 148), wPt);
      style.height = pct(Math.max(24, item.h || 48), hPt);
      style.fontSize = Math.max(7, (item.fontSize || 10) * Rusty.state.zoom) + 'px';
      content.push(document.createTextNode(item.text || 'Callout'));
    } else if (item.kind === 'check' || item.kind === 'cross') {
      extraClass = 'ov-stamp';
      style.width = pct(item.w || 18, wPt);
      style.height = pct(item.h || 18, hPt);
      content.push(Rusty.svg('svg', { viewBox: '0 0 16 16', class: 'ov-ink-svg' },
        item.kind === 'check'
          ? Rusty.svg('path', {
              d: 'M2.5 8.5 L6.2 12.2 L13.5 3.8',
              fill: 'none',
              stroke: item.color || '#2D7A4F',
              'stroke-width': '2.3',
              'stroke-linecap': 'round',
              'stroke-linejoin': 'round',
            })
          : Rusty.svg('path', {
              d: 'M3.2 3.2 L12.8 12.8 M12.8 3.2 L3.2 12.8',
              fill: 'none',
              stroke: item.color || '#C4401D',
              'stroke-width': '2.3',
              'stroke-linecap': 'round',
            })
      ));
    } else if (item.kind === 'ink') {
      extraClass = 'ov-stamp';
      const bw = Math.max(12, item.w || 100);
      const bh = Math.max(12, item.h || 40);
      style.width = pct(bw, wPt);
      style.height = pct(bh, hPt);
      if (Array.isArray(item.points) && item.points.length >= 2) {
        content.push(Rusty.svg('svg', {
          class: 'ov-ink-svg',
          viewBox: item.x + ' ' + item.y + ' ' + bw + ' ' + bh,
          preserveAspectRatio: 'none',
        }, Rusty.svg('path', {
          d: pointsToPath(item.points),
          fill: 'none',
          stroke: item.color || '#161614',
          'stroke-width': '2',
          'stroke-linecap': 'round',
          'stroke-linejoin': 'round',
        })));
      }
    }

    const node = Rusty.el('div', {
      className: 'ov-item ' + extraClass + (isSel ? ' is-selected' : ''),
      dataset: { oid: item.id, fontPt: item.fontSize ? String(item.fontSize) : '' },
      title: item.text || item.label || item.kind,
      style,
    },
      ...content,
      Rusty.el('button', {
        type: 'button',
        className: 'ov-del',
        title: 'Remove item (Delete)',
        onclick: (e) => {
          e.stopPropagation();
          removeOverlayById(item.id);
        },
      }, '×')
    );

    attachOverlayDrag(node, item.id, sheet, false);
    return node;
  }

  function attachOverlayDrag(node, idOrGroup, sheet, isGroup) {
    node.addEventListener('pointerdown', (e) => {
      if (e.target && e.target.classList && e.target.classList.contains('ov-del')) return;
      if (Rusty.state.tool !== 'select') return;
      e.stopPropagation();
      selectedOverlayId = idOrGroup;
      document.querySelectorAll('.ov-item.is-selected').forEach((n) => n.classList.remove('is-selected'));
      node.classList.add('is-selected');

      const startPt = screenToPdf(sheet, e.clientX, e.clientY);
      const targets = (Rusty.state.pendingOverlays || []).filter((it) =>
        isGroup ? it.groupId === idOrGroup : it.id === idOrGroup
      );
      if (!targets.length) return;
      const snapshot = targets.map((t) => ({
        item: t,
        ox: t.x,
        oy: t.y,
        opts: Array.isArray(t.points) ? t.points.map((p) => [p[0], p[1]]) : null,
      }));
      const baseLeft = Math.min(...targets.map((t) => t.x));
      const baseTop = Math.min(...targets.map((t) => t.y));

      function onMove(ev) {
        const cur = screenToPdf(sheet, ev.clientX, ev.clientY);
        const dx = cur.x - startPt.x;
        const dy = cur.y - startPt.y;
        const nextLeft = Math.max(0, Math.min(cur.wPt - 4, baseLeft + dx));
        const nextTop = Math.max(0, Math.min(cur.hPt - 4, baseTop + dy));
        const adx = nextLeft - baseLeft;
        const ady = nextTop - baseTop;
        for (const s of snapshot) {
          s.item.x = Math.max(0, Math.min(cur.wPt - 4, s.ox + adx));
          s.item.y = Math.max(0, Math.min(cur.hPt - 4, s.oy + ady));
          if (s.opts) {
            s.item.points = s.opts.map((p) => [p[0] + adx, p[1] + ady]);
          }
        }
        node.style.left = pct(nextLeft, cur.wPt);
        node.style.top = pct(nextTop, cur.hPt);
      }

      function onUp() {
        window.removeEventListener('pointermove', onMove);
        window.removeEventListener('pointerup', onUp);
        window.removeEventListener('pointercancel', onUp);
        renderSheetOverlays(sheet);
      }

      window.addEventListener('pointermove', onMove);
      window.addEventListener('pointerup', onUp);
      window.addEventListener('pointercancel', onUp);
    });
  }

  function stageOverlay(item) {
    const id = item.id || ('ov-' + nextOverlayId++);
    const entry = Object.assign({ id }, item);
    Rusty.state.pendingOverlays.push(entry);
    selectedOverlayId = entry.groupId || entry.id;
    renderHighlights();
    return entry;
  }

  function removeOverlayById(idOrGroup) {
    const before = Rusty.state.pendingOverlays.length;
    Rusty.state.pendingOverlays = Rusty.state.pendingOverlays.filter(
      (it) => it.id !== idOrGroup && it.groupId !== idOrGroup
    );
    if (selectedOverlayId === idOrGroup) selectedOverlayId = null;
    if (Rusty.state.pendingOverlays.length !== before) {
      renderHighlights();
      return true;
    }
    return false;
  }

  function deleteSelectedOverlay() {
    if (!selectedOverlayId) return false;
    return removeOverlayById(selectedOverlayId);
  }

  function openInlineComposer(sheet, pageNum, xPt, yPt, kind, boxW, boxH) {
    cancelTransient();
    const wPt = Number(sheet.dataset.wPt) || 612;
    const hPt = Number(sheet.dataset.hPt) || 792;
    const draftLayer = sheet.querySelector('.layer-draft');
    if (!draftLayer) return;

    const placeLeft = Math.min(xPt, wPt - 200);
    const ta = Rusty.el('textarea', {
      placeholder: kind === 'note' ? 'Sticky note text…' : (kind === 'callout' ? 'Callout annotation…' : 'Type text to place…'),
      rows: kind === 'text' ? 2 : 3,
    });

    function commit() {
      const val = (ta.value || '').trim();
      if (!val) {
        cancelTransient();
        return;
      }
      if (kind === 'text') {
        stageOverlay({
          kind: 'text',
          page: pageNum,
          x: xPt,
          y: yPt,
          w: Math.max(80, Math.min(wPt - xPt, val.length * 6.8 + 12)),
          h: 22,
          text: val,
          fontSize: 12,
          color: '#161614',
        });
      } else if (kind === 'note') {
        stageOverlay({
          kind: 'note',
          page: pageNum,
          x: xPt,
          y: yPt,
          w: 20,
          h: 20,
          text: val,
        });
      } else if (kind === 'callout') {
        stageOverlay({
          kind: 'callout',
          page: pageNum,
          x: xPt,
          y: yPt,
          w: boxW || 152,
          h: boxH || 54,
          text: val,
          fontSize: 10,
          color: '#1E1C17',
          bg: '#FFFAEB',
          border: true,
        });
      }
      cancelTransient();
    }

    const composer = Rusty.el('div', {
      className: 'inline-composer',
      style: {
        left: pct(Math.max(4, placeLeft), wPt),
        top: pct(Math.max(4, Math.min(yPt, hPt - 80)), hPt),
      },
      onpointerdown: (e) => e.stopPropagation(),
      onclick: (e) => e.stopPropagation(),
    },
      ta,
      Rusty.el('div', { className: 'inline-composer-bar' },
        Rusty.el('span', {}, 'Enter place · Esc cancel'),
        Rusty.el('div', { className: 'row' },
          Rusty.el('button', { type: 'button', className: 'btn btn-ghost btn-xs', onclick: cancelTransient }, 'Cancel'),
          Rusty.el('button', { type: 'button', className: 'btn btn-primary btn-xs', onclick: commit }, 'Place')
        )
      )
    );

    ta.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.key === 'Escape') {
        cancelTransient();
      } else if (e.key === 'Enter' && (!e.shiftKey || e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        commit();
      }
    });

    draftLayer.appendChild(composer);
    activeComposer = composer;
    requestAnimationFrame(() => ta.focus());
  }

  function cancelTransient() {
    if (activeComposer && activeComposer.parentNode) {
      activeComposer.parentNode.removeChild(activeComposer);
      activeComposer = null;
      return true;
    }
    return false;
  }

  function bindSheetEvents(sheet) {
    const pageNum = Number(sheet.dataset.page);

    sheet.addEventListener('pointermove', (e) => {
      const pt = screenToPdf(sheet, e.clientX, e.clientY);
      Rusty.state.cursorPt = { x: pt.x, y: pt.y, page: pageNum };
      const coordsEl = document.getElementById('status-coords');
      if (coordsEl) {
        coordsEl.textContent = pt.x.toFixed(1) + ', ' + pt.y.toFixed(1) + ' pt';
      }
    });

    sheet.addEventListener('pointerleave', () => {
      Rusty.state.cursorPt = null;
      const coordsEl = document.getElementById('status-coords');
      if (coordsEl) coordsEl.textContent = '— pt';
    });

    sheet.addEventListener('pointerdown', (e) => {
      if (e.button !== 0) return;

      // In grid overview mode, click opens page in single view
      if (Rusty.state.spread === 'grid') {
        Rusty.state.page = pageNum;
        Rusty.setSpread('single');
        requestAnimationFrame(() => scrollToPage(pageNum));
        window.RustyPanels?.onPageChanged?.(pageNum);
        return;
      }

      const tool = Rusty.state.tool;
      if (tool === 'pan') return; // Handled by #stage-scroll

      if (pageNum !== Rusty.state.page) {
        Rusty.state.page = pageNum;
        Rusty.updateHudReadout();
        Rusty.updateStatusBar();
        updatePageLabels();
        window.RustyPanels?.onPageChanged?.(pageNum);
      }

      if (tool === 'select') {
        selectedOverlayId = null;
        document.querySelectorAll('.ov-item.is-selected').forEach((n) => n.classList.remove('is-selected'));
        cancelTransient();
        return;
      }

      const start = screenToPdf(sheet, e.clientX, e.clientY);

      if (tool === 'text' || tool === 'note') {
        e.preventDefault();
        openInlineComposer(sheet, pageNum, start.x, start.y, tool);
        return;
      }

      if (tool === 'check' || tool === 'cross') {
        e.preventDefault();
        stageOverlay({
          kind: tool,
          page: pageNum,
          x: Math.max(0, start.x - 9),
          y: Math.max(0, start.y - 9),
          w: 18,
          h: 18,
          color: tool === 'check' ? '#2D7A4F' : '#C4401D',
        });
        return;
      }

      if (tool === 'ink') {
        e.preventDefault();
        openSignaturePad({ page: pageNum, x: start.x, y: start.y });
        return;
      }

      // Drag marquee tools: redact, highlight, rect, callout, crop
      if (['redact', 'highlight', 'rect', 'callout', 'crop'].includes(tool)) {
        e.preventDefault();
        cancelTransient();
        const draftLayer = sheet.querySelector('.layer-draft');
        if (!draftLayer) return;

        const cls = tool === 'redact' ? ' is-redact'
          : tool === 'crop' ? ' is-crop'
          : tool === 'highlight' ? ' is-highlight'
          : '';
        const dimsTag = Rusty.el('span', { className: 'draft-dims' }, '0 × 0 pt');
        const box = Rusty.el('div', { className: 'draft-box' + cls }, dimsTag);
        draftLayer.appendChild(box);
        sheet.setPointerCapture?.(e.pointerId);

        let minX = start.x, minY = start.y, w = 0, h = 0;

        function onMove(ev) {
          const cur = screenToPdf(sheet, ev.clientX, ev.clientY);
          minX = Math.min(start.x, cur.x);
          minY = Math.min(start.y, cur.y);
          w = Math.abs(cur.x - start.x);
          h = Math.abs(cur.y - start.y);
          box.style.left = pct(minX, cur.wPt);
          box.style.top = pct(minY, cur.hPt);
          box.style.width = pct(w, cur.wPt);
          box.style.height = pct(h, cur.hPt);
          dimsTag.textContent = Math.round(w) + ' × ' + Math.round(h) + ' pt';
        }

        async function onUp() {
          sheet.removeEventListener('pointermove', onMove);
          sheet.removeEventListener('pointerup', onUp);
          sheet.removeEventListener('pointercancel', onUp);
          if (box.parentNode) box.parentNode.removeChild(box);

          if (tool === 'callout') {
            const cw = w >= 24 ? w : 152;
            const ch = h >= 18 ? h : 54;
            openInlineComposer(sheet, pageNum, minX, minY, 'callout', cw, ch);
            return;
          }

          if (w < 6 || h < 6) return;

          if (tool === 'redact') {
            const lbl = (document.getElementById('pending-redact-label')?.value || '').trim();
            stageOverlay({
              kind: 'redact',
              page: pageNum,
              x: roundPt(minX),
              y: roundPt(minY),
              w: roundPt(w),
              h: roundPt(h),
              label: lbl,
            });
          } else if (tool === 'highlight') {
            stageOverlay({
              kind: 'highlight',
              page: pageNum,
              x: roundPt(minX),
              y: roundPt(minY),
              w: roundPt(w),
              h: roundPt(h),
              color: '#F2C94C',
              opacity: 0.36,
            });
          } else if (tool === 'rect') {
            stageOverlay({
              kind: 'rect',
              page: pageNum,
              x: roundPt(minX),
              y: roundPt(minY),
              w: roundPt(w),
              h: roundPt(h),
              color: '#D94E28',
              border: true,
            });
          } else if (tool === 'crop') {
            if (w < 24 || h < 24) {
              Rusty.toast('Crop box is too small', 'warn');
              return;
            }
            const top = roundPt(minY);
            const left = roundPt(minX);
            const right = roundPt(Math.max(0, start.wPt - (minX + w)));
            const bottom = roundPt(Math.max(0, start.hPt - (minY + h)));
            try {
              const res = await Rusty.api('/api/pages/crop', {
                method: 'POST',
                body: { pages: String(pageNum), mode: 'manual', top, right, bottom, left },
              });
              Rusty.applyDocUpdate(res, 'Cropped page ' + pageNum + ' (' + Math.round(w) + '×' + Math.round(h) + ' pt)');
              Rusty.setTool('select');
            } catch (err) {
              Rusty.toast('Crop failed: ' + err.message, 'err');
            }
          }
        }

        sheet.addEventListener('pointermove', onMove);
        sheet.addEventListener('pointerup', onUp);
        sheet.addEventListener('pointercancel', onUp);
      }
    });
  }

  function roundPt(n) {
    return Math.round(n * 10) / 10;
  }

  function updatePendingBar() {
    const bar = document.getElementById('pending-bar');
    const summary = document.getElementById('pending-summary');
    const labelInput = document.getElementById('pending-redact-label');
    const applyBtn = document.getElementById('btn-pending-apply');
    if (!bar || !summary || !applyBtn) return;

    const items = Rusty.state.pendingOverlays || [];
    if (!items.length) {
      bar.hidden = true;
      return;
    }

    const redactCount = items.filter((i) => i.kind === 'redact').length;
    const otherItems = items.filter((i) => i.kind !== 'redact');
    const groupIds = new Set(otherItems.filter((i) => i.groupId).map((i) => i.groupId));
    const singleOthers = otherItems.filter((i) => !i.groupId).length;
    const otherCount = singleOthers + groupIds.size;

    const parts = [];
    if (redactCount) parts.push(redactCount + ' redaction' + (redactCount === 1 ? '' : 's'));
    if (otherCount) parts.push(otherCount + ' overlay' + (otherCount === 1 ? '' : 's'));
    summary.textContent = parts.join(' · ');

    if (labelInput) labelInput.hidden = redactCount === 0;
    applyBtn.textContent = redactCount && otherCount
      ? 'Burn In & Apply'
      : redactCount
        ? 'Burn In ' + redactCount
        : 'Apply ' + otherCount;

    bar.hidden = false;
  }

  async function commitPending() {
    const items = Rusty.state.pendingOverlays || [];
    if (!items.length || !Rusty.state.doc) return;

    const applyBtn = document.getElementById('btn-pending-apply');
    if (applyBtn) applyBtn.disabled = true;

    const globalLabel = (document.getElementById('pending-redact-label')?.value || '').trim();
    const redacts = items.filter((i) => i.kind === 'redact');
    const others = items.filter((i) => i.kind !== 'redact');

    try {
      let lastRes = null;

      if (redacts.length) {
        const boxes = redacts.map((r) => ({
          page: r.page,
          x: roundPt(r.x),
          y: roundPt(r.y),
          w: roundPt(r.w),
          h: roundPt(r.h),
          label: r.label || globalLabel || '',
        }));
        lastRes = await Rusty.api('/api/security/redact', {
          method: 'POST',
          body: {
            boxes,
            burnIn: true,
            dpi: 180,
            color: '#000000',
            labelColor: '#FFFFFF',
          },
        });
        // Drop redacted PII highlights on affected pages so view stays accurate
        Rusty.state.piiMatches = [];
      }

      if (others.length) {
        const payload = others.map((it) => {
          const out = {
            kind: it.kind,
            page: it.page,
            x: roundPt(it.x),
            y: roundPt(it.y),
          };
          if (it.w != null) out.w = roundPt(it.w);
          if (it.h != null) out.h = roundPt(it.h);
          if (it.text) out.text = it.text;
          if (it.fontSize) out.fontSize = it.fontSize;
          if (it.color) out.color = it.color;
          if (it.bg) out.bg = it.bg;
          if (it.opacity != null) out.opacity = it.opacity;
          if (it.border != null) out.border = it.border;
          if (Array.isArray(it.points)) {
            out.points = it.points.map((p) => [roundPt(p[0]), roundPt(p[1])]);
          }
          return out;
        });
        lastRes = await Rusty.api('/api/edit/overlay', {
          method: 'POST',
          body: { items: payload, flatten: true },
        });
      }

      Rusty.state.pendingOverlays = [];
      selectedOverlayId = null;
      if (labelInputHasVal()) {
        document.getElementById('pending-redact-label').value = '';
      }

      const msg = redacts.length && others.length
        ? 'Burned in ' + redacts.length + ' redaction(s) & applied overlays'
        : redacts.length
          ? 'Burned in ' + redacts.length + ' permanent redaction(s)'
          : 'Applied overlays to document';

      Rusty.applyDocUpdate(lastRes, msg, { clearOverlays: true });
      Rusty.setTool('select');
    } catch (err) {
      Rusty.toast('Apply failed: ' + err.message, 'err');
    } finally {
      if (applyBtn) applyBtn.disabled = false;
    }
  }

  function labelInputHasVal() {
    const el = document.getElementById('pending-redact-label');
    return Boolean(el && el.value);
  }

  function clearPending() {
    Rusty.state.pendingOverlays = [];
    selectedOverlayId = null;
    renderHighlights();
    Rusty.toast('Cleared pending overlays', 'info');
  }

  function loadPageOverlays() {
    renderHighlights();
  }

  /* ----------------------------------------------------------------------
     Freehand Bezier Ink Signature Pad (#modal-signature)
     ---------------------------------------------------------------------- */
  function initSignaturePad() {
    if (sigState.initialized) return;
    const canvas = document.getElementById('sig-canvas');
    if (!canvas) return;
    sigState.initialized = true;
    const ctx = canvas.getContext('2d');

    function redraw() {
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      const all = sigState.current ? sigState.strokes.concat([sigState.current]) : sigState.strokes;
      for (const stroke of all) {
        const pts = stroke.points;
        if (!pts.length) continue;
        ctx.beginPath();
        ctx.strokeStyle = stroke.color;
        ctx.lineWidth = stroke.width;
        ctx.lineCap = 'round';
        ctx.lineJoin = 'round';
        ctx.moveTo(pts[0][0], pts[0][1]);
        for (let i = 1; i < pts.length - 1; i += 1) {
          const mx = (pts[i][0] + pts[i + 1][0]) / 2;
          const my = (pts[i][1] + pts[i + 1][1]) / 2;
          ctx.quadraticCurveTo(pts[i][0], pts[i][1], mx, my);
        }
        const last = pts[pts.length - 1];
        ctx.lineTo(last[0], last[1]);
        ctx.stroke();
      }
      const btn = document.getElementById('btn-sig-place');
      if (btn) btn.disabled = sigState.strokes.length === 0;
    }

    function canvasPt(e) {
      const r = canvas.getBoundingClientRect();
      return [
        ((e.clientX - r.left) / Math.max(1, r.width)) * canvas.width,
        ((e.clientY - r.top) / Math.max(1, r.height)) * canvas.height,
      ];
    }

    canvas.addEventListener('pointerdown', (e) => {
      e.preventDefault();
      canvas.setPointerCapture?.(e.pointerId);
      const pt = canvasPt(e);
      sigState.current = { color: sigState.color, width: sigState.width, points: [pt] };
      redraw();
    });

    canvas.addEventListener('pointermove', (e) => {
      if (!sigState.current) return;
      const pt = canvasPt(e);
      const pts = sigState.current.points;
      const prev = pts[pts.length - 1];
      if (Math.hypot(pt[0] - prev[0], pt[1] - prev[1]) >= 2.2) {
        pts.push(pt);
        redraw();
      }
    });

    function endStroke() {
      if (!sigState.current) return;
      if (sigState.current.points.length >= 2) {
        sigState.strokes.push(sigState.current);
      }
      sigState.current = null;
      redraw();
    }

    canvas.addEventListener('pointerup', endStroke);
    canvas.addEventListener('pointercancel', endStroke);

    document.querySelectorAll('[data-sig-color]').forEach((sw) => {
      sw.addEventListener('click', () => {
        sigState.color = sw.dataset.sigColor || '#161614';
        document.querySelectorAll('[data-sig-color]').forEach((s) => {
          const active = s === sw;
          s.classList.toggle('active', active);
          s.setAttribute('aria-pressed', active ? 'true' : 'false');
        });
      });
    });

    document.querySelectorAll('[data-sig-width]').forEach((btn) => {
      btn.addEventListener('click', () => {
        sigState.width = Number(btn.dataset.sigWidth) || 2.4;
        document.querySelectorAll('[data-sig-width]').forEach((b) => b.classList.toggle('active', b === btn));
      });
    });

    document.getElementById('btn-sig-clear')?.addEventListener('click', () => {
      sigState.strokes = [];
      sigState.current = null;
      redraw();
    });

    document.getElementById('btn-sig-place')?.addEventListener('click', placeSignature);
    sigState.redraw = redraw;
  }

  function openSignaturePad(anchor) {
    initSignaturePad();
    sigState.anchor = anchor || null;
    sigState.strokes = [];
    sigState.current = null;
    sigState.redraw?.();
    Rusty.openModal('modal-signature');
  }

  function placeSignature() {
    if (!sigState.strokes.length || !Rusty.state.doc) return;
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const s of sigState.strokes) {
      for (const [x, y] of s.points) {
        minX = Math.min(minX, x);
        minY = Math.min(minY, y);
        maxX = Math.max(maxX, x);
        maxY = Math.max(maxY, y);
      }
    }
    const rawW = Math.max(10, maxX - minX);
    const rawH = Math.max(10, maxY - minY);
    const targetW = 136;
    const scale = targetW / rawW;
    const targetH = rawH * scale;

    const page = (sigState.anchor && sigState.anchor.page) || Rusty.state.page;
    const pMeta = Rusty.getPageMeta(page);
    const dims = getSheetDims(pMeta);
    const placeX = sigState.anchor
      ? Math.min(dims.w - targetW - 8, Math.max(8, sigState.anchor.x - targetW * 0.2))
      : (dims.w - targetW) / 2;
    const placeY = sigState.anchor
      ? Math.min(dims.h - targetH - 8, Math.max(8, sigState.anchor.y - targetH * 0.5))
      : dims.h - targetH - 96;

    const groupId = 'sig-' + nextOverlayId++;
    for (const stroke of sigState.strokes) {
      const pts = stroke.points.map(([x, y]) => [
        placeX + (x - minX) * scale,
        placeY + (y - minY) * scale,
      ]);
      let sx1 = Infinity, sy1 = Infinity, sx2 = -Infinity, sy2 = -Infinity;
      for (const [px, py] of pts) {
        sx1 = Math.min(sx1, px); sy1 = Math.min(sy1, py);
        sx2 = Math.max(sx2, px); sy2 = Math.max(sy2, py);
      }
      Rusty.state.pendingOverlays.push({
        id: 'ov-' + nextOverlayId++,
        groupId,
        kind: 'ink',
        page,
        x: sx1,
        y: sy1,
        w: Math.max(4, sx2 - sx1),
        h: Math.max(4, sy2 - sy1),
        color: stroke.color,
        strokeWidth: Math.max(1.2, stroke.width * 0.72),
        points: pts,
      });
    }

    selectedOverlayId = groupId;
    Rusty.closeModal('modal-signature');
    Rusty.setTool('select');
    renderHighlights();
    Rusty.toast('Signature placed — drag to adjust, then click Apply', 'info');
  }

  /* ----------------------------------------------------------------------
     Viewport Panning, Ctrl+Wheel Zoom & Active Page Tracking
     ---------------------------------------------------------------------- */
  function bindStageEvents() {
    const scroll = document.getElementById('stage-scroll');
    if (!scroll) return;

    // Pan tool drag-to-scroll
    scroll.addEventListener('pointerdown', (e) => {
      if (Rusty.state.tool !== 'pan' || e.button !== 0) return;
      e.preventDefault();
      scroll.classList.add('panning');
      scroll.setPointerCapture?.(e.pointerId);
      const sx = e.clientX, sy = e.clientY;
      const sl = scroll.scrollLeft, st = scroll.scrollTop;

      function onMove(ev) {
        scroll.scrollLeft = sl - (ev.clientX - sx);
        scroll.scrollTop = st - (ev.clientY - sy);
      }
      function onUp() {
        scroll.classList.remove('panning');
        scroll.removeEventListener('pointermove', onMove);
        scroll.removeEventListener('pointerup', onUp);
        scroll.removeEventListener('pointercancel', onUp);
      }
      scroll.addEventListener('pointermove', onMove);
      scroll.addEventListener('pointerup', onUp);
      scroll.addEventListener('pointercancel', onUp);
    });

    // Ctrl/Meta + Wheel zoom
    scroll.addEventListener('wheel', (e) => {
      if (!(e.ctrlKey || e.metaKey) || !Rusty.state.doc) return;
      e.preventDefault();
      const delta = e.deltaY < 0 ? 0.12 : -0.12;
      Rusty.setZoom(Rusty.state.zoom + delta);
    }, { passive: false });

    // Scroll tracking updates active page cleanly
    let scrollRaf = 0;
    scroll.addEventListener('scroll', () => {
      if (activeScrollLock || scrollRaf || !Rusty.state.doc || Rusty.state.spread === 'grid') return;
      scrollRaf = requestAnimationFrame(() => {
        scrollRaf = 0;
        const viewRect = scroll.getBoundingClientRect();
        const midY = viewRect.top + viewRect.height * 0.42;
        let bestPage = Rusty.state.page;
        let bestDist = Infinity;
        scroll.querySelectorAll('.sheet-frame').forEach((frame) => {
          const r = frame.getBoundingClientRect();
          const dist = Math.abs((r.top + r.bottom) / 2 - midY);
          if (dist < bestDist) {
            bestDist = dist;
            bestPage = Number(frame.dataset.page) || bestPage;
          }
        });
        if (bestPage !== Rusty.state.page) {
          Rusty.state.page = bestPage;
          Rusty.updateHudReadout();
          Rusty.updateStatusBar();
          updatePageLabels();
          window.RustyPanels?.onPageChanged?.(bestPage);
        }
      });
    }, { passive: true });

    // Pending bar actions
    document.getElementById('btn-pending-apply')?.addEventListener('click', commitPending);
    document.getElementById('btn-pending-clear')?.addEventListener('click', clearPending);
    document.getElementById('pending-redact-label')?.addEventListener('input', (e) => {
      const val = e.target.value;
      for (const it of Rusty.state.pendingOverlays) {
        if (it.kind === 'redact') it.label = val;
      }
      renderHighlights();
    });
  }

  window.RustyCanvas = {
    refresh,
    render: refresh,
    applyZoom,
    computeFitZoom,
    scrollToPage,
    renderHighlights,
    loadPageOverlays,
    updateToolState,
    updatePageLabels,
    updatePendingBar,
    commitPending,
    clearPending,
    stageOverlay,
    openSignaturePad,
    cancelTransient,
    deleteSelectedOverlay,
  };

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', bindStageEvents);
  } else {
    bindStageEvents();
  }
})();
