/* SPDX-License-Identifier: AGPL-3.0-only
 * Copyright (c) 2026 Prathamers / CinderPDF Contributors
 * This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF
 */
// Open-core stub for Visual Diff Studio (available in CinderPDF Pro).
(function () {
  'use strict';
  window.RustyDiff = {
    open() {
      if (window.Rusty && typeof window.Rusty.toast === 'function') {
        window.Rusty.toast('Visual Diff Studio is available in CinderPDF Pro', 'info');
      }
    },
  };
})();
