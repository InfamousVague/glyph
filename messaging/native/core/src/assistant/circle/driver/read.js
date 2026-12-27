(o) => {
  const W = innerWidth, H = innerHeight, most = o.most || 50000;
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK', 'TITLE', 'BASE', 'DATALIST']);
  const INTERACTIVE = new Set(['link', 'button', 'textbox', 'searchbox', 'checkbox', 'radio', 'combobox', 'listbox', 'option',
    'slider', 'spinbutton', 'switch', 'tab', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'treeitem', 'clickable']);
  const FROM_CONTENT = new Set(['link', 'button', 'heading', 'tab', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'option',
    'cell', 'columnheader', 'rowheader', 'treeitem', 'switch', 'checkbox', 'radio', 'tooltip', 'clickable', 'paragraph',
    'label', 'legend', 'caption', 'code', 'blockquote', 'term', 'definition', 'status', 'alert']);
  const clean = (s, n) => { s = String(s || '').replace(/\s+/g, ' ').trim(); return s.length > n ? s.slice(0, n - 1) + '…' : s; };
  const q = (s) => JSON.stringify(s);
  const textOf = (el) => clean(el.innerText !== undefined ? el.innerText : el.textContent, 300);
  const byIds = (ids) => clean(ids.split(/\s+/).map((id) => { const e = document.getElementById(id); return e ? (e.innerText || e.textContent || '') : ''; }).join(' '), 300);
  const landmark = (el) => !el.closest('article, aside, main, nav, section');
  const tagRole = (el) => {
    const t = el.localName;
    switch (t) {
      case 'a': case 'area': return el.hasAttribute('href') ? 'link' : null;
      case 'button': case 'summary': return 'button';
      case 'input': {
        const ty = (el.getAttribute('type') || 'text').toLowerCase();
        if (ty === 'hidden') return null;
        return ({button: 'button', submit: 'button', reset: 'button', image: 'button', file: 'button', color: 'button',
          checkbox: 'checkbox', radio: 'radio', range: 'slider', number: 'spinbutton', search: 'searchbox'})[ty] || (el.list ? 'combobox' : 'textbox');
      }
      case 'textarea': return 'textbox';
      case 'select': return el.multiple || el.size > 1 ? 'listbox' : 'combobox';
      case 'option': return 'option';
      case 'img': return el.getAttribute('alt') === '' ? null : 'img';
      case 'h1': case 'h2': case 'h3': case 'h4': case 'h5': case 'h6': return 'heading';
      case 'nav': return 'navigation';
      case 'main': return 'main';
      case 'header': return landmark(el) ? 'banner' : null;
      case 'footer': return landmark(el) ? 'contentinfo' : null;
      case 'aside': return 'complementary';
      case 'form': return 'form';
      case 'section': return el.hasAttribute('aria-label') || el.hasAttribute('aria-labelledby') ? 'region' : null;
      case 'article': return 'article';
      case 'ul': case 'ol': case 'menu': return 'list';
      case 'li': return 'listitem';
      case 'dl': return 'list';
      case 'dt': return 'term';
      case 'dd': return 'definition';
      case 'table': return 'table';
      case 'caption': return 'caption';
      case 'tr': return 'row';
      case 'th': return el.closest('thead') || el.getAttribute('scope') === 'col' ? 'columnheader' : 'rowheader';
      case 'td': return 'cell';
      case 'dialog': return 'dialog';
      case 'p': return 'paragraph';
      case 'label': return 'label';
      case 'legend': return 'legend';
      case 'details': case 'fieldset': return 'group';
      case 'figure': return 'figure';
      case 'iframe': case 'frame': return 'iframe';
      case 'video': return 'video';
      case 'audio': return 'audio';
      case 'canvas': return 'canvas';
      case 'hr': return 'separator';
      case 'blockquote': return 'blockquote';
      case 'pre': return 'code';
      case 'progress': return 'progressbar';
      case 'meter': return 'meter';
      case 'output': return 'status';
      case 'svg': return el.getAttribute('aria-label') || el.querySelector(':scope > title') ? 'img' : null;
    }
    if (el.isContentEditable && !(el.parentElement && el.parentElement.isContentEditable)) return 'textbox';
    return null;
  };
  const roleOf = (el) => {
    const r = (el.getAttribute('role') || '').trim().split(/\s+/)[0].toLowerCase();
    if (r === 'presentation' || r === 'none') return null;
    if (r && r !== 'generic') return r;
    return tagRole(el);
  };
  const nameOf = (el, role) => {
    const al = el.getAttribute('aria-label');
    if (al && al.trim()) return clean(al, 300);
    const lb = el.getAttribute('aria-labelledby');
    if (lb) { const n = byIds(lb); if (n) return n; }
    const t = el.localName;
    if (t === 'input' || t === 'textarea' || t === 'select') {
      if (el.labels && el.labels.length) { const n = clean(Array.from(el.labels).map((l) => l.innerText).join(' '), 300); if (n) return n; }
      const ty = (el.type || '').toLowerCase();
      if (ty === 'submit' || ty === 'reset' || ty === 'button') return clean(el.value || (ty === 'submit' ? 'Submit' : ty === 'reset' ? 'Reset' : ''), 300);
      if (ty === 'image') return clean(el.alt || el.value || 'Submit', 300);
      const ph = el.getAttribute('placeholder');
      if (ph && ph.trim()) return clean(ph, 300);
    }
    if ((t === 'img' || t === 'area') && el.alt) return clean(el.alt, 300);
    if (t === 'svg') { const ti = el.querySelector(':scope > title'); if (ti) return clean(ti.textContent, 300); }
    if (t === 'figure') { const c = el.querySelector(':scope > figcaption'); if (c) return textOf(c); }
    if (t === 'table') { const c = el.querySelector(':scope > caption'); if (c) return textOf(c); }
    if (t === 'fieldset') { const c = el.querySelector(':scope > legend'); if (c) return textOf(c); }
    if (role && FROM_CONTENT.has(role)) { const n = textOf(el); if (n) return n; }
    const ti = el.getAttribute('title');
    if (ti && ti.trim()) return clean(ti, 300);
    if (t === 'iframe' || t === 'frame') return clean(el.getAttribute('src') || '', 150);
    return '';
  };
  const attrsOf = (el, role) => {
    const a = [];
    const t = el.localName;
    if (role === 'heading') { const m = /^h([1-6])$/.exec(t); a.push('level=' + (m ? m[1] : (el.getAttribute('aria-level') || 2))); }
    if (role === 'link' && el.href) a.push('href=' + q(clean(el.href, 200)));
    if (t === 'input' || t === 'textarea') {
      const ty = (el.type || '').toLowerCase();
      if (ty === 'checkbox' || ty === 'radio') { if (el.checked) a.push('checked'); }
      else if (ty === 'password') { if (el.value) a.push('value="••••"'); }
      else if (!['submit', 'reset', 'button', 'image', 'file', 'color'].includes(ty)) {
        if (el.value) a.push('value=' + q(clean(el.value, 200)));
        // The placeholder, where it isn't the name already.
        const ph = el.getAttribute('placeholder');
        const named = (el.labels && el.labels.length) || el.getAttribute('aria-label') || el.getAttribute('aria-labelledby');
        if (ph && ph.trim() && named) a.push('placeholder=' + q(clean(ph, 100)));
      }
      if (ty && ty !== 'text' && ty !== 'textarea' && role === 'textbox') a.push('type=' + ty);
    }
    if (t === 'select') {
      const s = Array.from(el.selectedOptions || []).map((o) => clean(o.text, 100));
      if (s.length) a.push('value=' + q(s.join(', ')));
    }
    if (t === 'option' && el.selected) a.push('selected');
    if (role === 'textbox' && el.isContentEditable && t !== 'input' && t !== 'textarea') { const v = textOf(el); if (v) a.push('value=' + q(clean(v, 200))); }
    const ac = el.getAttribute('aria-checked');
    if (ac === 'true') a.push('checked'); else if (ac === 'mixed') a.push('mixed');
    const ap = el.getAttribute('aria-pressed');
    if (ap === 'true') a.push('pressed');
    const as = el.getAttribute('aria-selected');
    if (as === 'true') a.push('selected');
    const ae = el.getAttribute('aria-expanded');
    if (ae === 'true') a.push('expanded'); else if (ae === 'false') a.push('collapsed');
    if (t === 'details') a.push(el.open ? 'expanded' : 'collapsed');
    const vn = el.getAttribute('aria-valuenow');
    if (vn !== null) a.push('value=' + q(clean(el.getAttribute('aria-valuetext') || vn, 50)));
    else if (t === 'progress' || t === 'meter' || (t === 'input' && el.type === 'range')) a.push('value=' + q(String(el.value)));
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') a.push('disabled');
    if (el.required || el.getAttribute('aria-required') === 'true') a.push('required');
    if (el.readOnly && (t === 'input' || t === 'textarea')) a.push('readonly');
    if (el.getAttribute('aria-invalid') === 'true') a.push('invalid');
    if (el === (document.activeElement && (document.activeElement.shadowRoot ? document.activeElement.shadowRoot.activeElement || document.activeElement : document.activeElement))) a.push('focused');
    return a;
  };
  const inView = (el) => {
    for (const r of el.getClientRects()) {
      if (r.width > 0 && r.height > 0 && r.right > 0 && r.bottom > 0 && r.left < W && r.top < H) return true;
    }
    return false;
  };
  const hasBox = (el) => { for (const r of el.getClientRects()) if (r.width > 0 && r.height > 0) return true; return false; };
  const childrenOf = (n) => {
    if (n.shadowRoot) return Array.from(n.shadowRoot.childNodes);
    if (n.localName === 'slot') { const a = n.assignedNodes({flatten: true}); return a.length ? a : Array.from(n.childNodes); }
    if (n.localName === 'iframe' || n.localName === 'frame' || n.localName === 'select' || n.localName === 'svg') return [];
    return Array.from(n.childNodes);
  };
  const all = o.filter === 'all' || (o.ref && !o.filter);
  const onlyInteractive = o.filter === 'interactive';
  const entries = [];
  // Each entry: {el, role, name, attrs, level, text}; text entries are loose words.
  const walk = (n, level, quiet, parentPointer) => {
    if (entries.length > 20000) return;
    if (n.nodeType === 3) {
      if (onlyInteractive || quiet || level >= o.depth) return;
      const s = clean(n.textContent, 300);
      if (!s) return;
      const p = n.parentElement;
      if (p && getComputedStyle(p).visibility !== 'visible') return;
      const range = document.createRange();
      range.selectNodeContents(n);
      const rs = Array.from(range.getClientRects()).filter((r) => r.width > 0 && r.height > 0);
      if (!rs.length) return;
      if (!all && !rs.some((r) => r.right > 0 && r.bottom > 0 && r.left < W && r.top < H)) return;
      entries.push({text: s, level});
      return;
    }
    if (n.nodeType !== 1 && n.nodeType !== 11) return;
    if (n.nodeType === 11) { for (const c of n.childNodes) walk(c, level, quiet, parentPointer); return; }
    const el = n;
    if (SKIP.has(el.tagName)) return;
    if (el.getAttribute('aria-hidden') === 'true' || el.inert) return;
    const cs = getComputedStyle(el);
    if (cs.display === 'none') return;
    if (el.localName === 'input' && (el.type || '').toLowerCase() === 'hidden') return;
    const shown = cs.visibility !== 'hidden' && cs.visibility !== 'collapse' && cs.display !== 'contents' && hasBox(el);
    let role = roleOf(el);
    const pointer = cs.cursor === 'pointer';
    if (!role && pointer && !parentPointer && el.localName !== 'label' && el.localName !== 'html' && el.localName !== 'body') role = 'clickable';
    if (!role && (el.hasAttribute('onclick') || (el.hasAttribute('tabindex') && el.tabIndex >= 0 && el.localName !== 'body'))) role = 'clickable';
    const interactive = !!role && (INTERACTIVE.has(role) || (pointer && !parentPointer));
    const emit = shown && role && (!onlyInteractive || interactive) && (all || inView(el)) && level < o.depth;
    let next = level;
    let nextQuiet = quiet;
    if (emit) {
      const name = nameOf(el, role);
      entries.push({el, role, name, attrs: attrsOf(el, role), level, interactive});
      next = level + 1;
      nextQuiet = !!name && FROM_CONTENT.has(role) && !el.getAttribute('aria-label') && !el.getAttribute('aria-labelledby');
    }
    if (next >= o.depth) return;
    for (const c of childrenOf(el)) walk(c, next, nextQuiet, pointer);
  };
  let root = document.body || document.documentElement;
  if (o.ref) { root = U.get(o.ref); if (!root) return {stale: true}; }
  walk(root, 0, false, false);
  const lineOf = (e, indent) => {
    if (e.text !== undefined) return indent + 'text ' + q(e.text);
    return indent + e.role + (e.name ? ' ' + q(e.name) : '') + ' [' + U.ref(e.el) + ']' + (e.attrs.length ? ' ' + e.attrs.join(' ') : '');
  };
  const se = document.scrollingElement || document.documentElement;
  const head = 'Viewport ' + W + '×' + H + ', scrolled to (' + Math.round(scrollX) + ', ' + Math.round(scrollY) + ') of a page ' + se.scrollWidth + '×' + se.scrollHeight + '.';
  if (o.query) {
    const STOP = new Set(['the', 'a', 'an', 'of', 'to', 'for', 'in', 'on', 'with', 'and', 'or', 'at', 'by', 'that', 'this', 'its', 'it', 'is', 'element', 'one']);
    const ROLE_WORDS = {
      button: ['button', 'clickable'], btn: ['button', 'clickable'], link: ['link'], links: ['link'],
      field: ['textbox', 'searchbox', 'combobox', 'spinbutton'], input: ['textbox', 'searchbox', 'combobox', 'spinbutton', 'checkbox', 'radio'],
      box: ['textbox', 'searchbox', 'combobox', 'checkbox'], textbox: ['textbox', 'searchbox'], search: ['searchbox'],
      checkbox: ['checkbox', 'switch'], check: ['checkbox'], toggle: ['switch', 'checkbox', 'button'], switch: ['switch'],
      dropdown: ['combobox', 'listbox', 'button'], select: ['combobox', 'listbox'], menu: ['menu', 'menuitem', 'combobox', 'button'],
      tab: ['tab'], tabs: ['tab'], heading: ['heading'], title: ['heading'], header: ['heading', 'banner'],
      image: ['img'], picture: ['img'], photo: ['img'], logo: ['img', 'link'], icon: ['img', 'button'],
      radio: ['radio'], option: ['option', 'radio'], slider: ['slider'], navigation: ['navigation'], nav: ['navigation'],
      table: ['table'], row: ['row'], list: ['list'], item: ['listitem', 'menuitem', 'option'], dialog: ['dialog'], form: ['form'],
      textarea: ['textbox'], paragraph: ['paragraph'], text: ['paragraph', 'textbox'],
    };
    const words = o.query.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter((w) => w.length > 1 && !STOP.has(w));
    const scored = [];
    for (const e of entries) {
      if (e.text !== undefined) continue;
      const name = (e.name || '').toLowerCase();
      const el = e.el;
      const hay = [el.id, el.getAttribute('name'), typeof el.className === 'string' ? el.className : '', el.getAttribute('placeholder'),
        el.getAttribute('title'), el.getAttribute('href'), el.getAttribute('data-testid'), el.getAttribute('type'), e.attrs.join(' ')].join(' ').toLowerCase();
      let score = 0, hits = 0;
      for (const w of words) {
        let hit = false;
        if (name.includes(w)) { score += name.split(/[^\p{L}\p{N}]+/u).includes(w) ? 4 : 2; hit = true; }
        else if (hay.includes(w)) { score += 1.5; hit = true; }
        const roles = ROLE_WORDS[w];
        if (roles && roles.includes(e.role)) { score += 2; hit = true; }
        if (hit) hits++;
      }
      if (!hits) continue;
      score += hits / Math.max(1, words.length) * 3;
      if (e.interactive) score += 1;
      if (inView(el)) score += 0.5;
      scored.push({e, score});
    }
    scored.sort((a, b) => b.score - a.score);
    const top = scored.slice(0, 20);
    if (!top.length) return {text: 'No element matched ' + q(o.query) + '. Read the page (read_page) to see what it holds, or try other words.'};
    return {text: top.map((s) => lineOf(s.e, '')).join('\n')};
  }
  let out = head + (onlyInteractive ? ' Interactive elements' : ' Elements') + (all ? (o.ref ? ' of ' + o.ref + ', in view or not:' : ' of the whole page, in view or not:') : ' in view:');
  let cut = false;
  for (const e of entries) {
    const line = lineOf(e, '  '.repeat(e.level));
    if (out.length + line.length + 1 > most - 200) { cut = true; break; }
    out += '\n' + line;
  }
  if (!entries.length) out += '\n(Nothing' + (onlyInteractive ? ' interactive' : '') + ' here' + (all ? '' : ' in view; try filter "all", or scroll') + '.)';
  if (cut) out += '\n(Cut at ' + most.toLocaleString('en-US') + ' characters: read a part with ref, a smaller depth, or filter "interactive".)';
  return {text: out};
}
