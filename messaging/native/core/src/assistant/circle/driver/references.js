const U = window.__u || (window.__u = (() => {
  let n = 0; const ids = new WeakMap(), els = new Map();
  return {
    ref(el) { let r = ids.get(el); if (!r) { r = 'ref_' + (++n); ids.set(el, r); els.set(r, new WeakRef(el)); } return r; },
    get(r) { const w = els.get(r); const el = w && w.deref(); return el && el.isConnected ? el : null; },
  };
})());
