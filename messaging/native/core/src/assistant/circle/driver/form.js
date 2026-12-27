(ref, value) => {
  const el = U.get(ref);
  if (!el) return {error: 'stale'};
  const fire = () => { el.dispatchEvent(new Event('input', {bubbles: true})); el.dispatchEvent(new Event('change', {bubbles: true})); };
  const t = el.localName;
  const truth = (v) => typeof v === 'boolean' ? v : !/^(false|0|no|off|unchecked)?$/i.test(String(v).trim());
  if (t === 'select') {
    const want = String(value).trim(), low = want.toLowerCase();
    const opts = Array.from(el.options);
    const o = opts.find((o) => o.value === want) || opts.find((o) => o.text.trim() === want)
      || opts.find((o) => o.text.trim().toLowerCase() === low) || opts.find((o) => low && o.text.toLowerCase().includes(low));
    if (!o) return {error: ref + ' has no option ' + JSON.stringify(want) + '. Its options: ' + opts.slice(0, 30).map((o) => JSON.stringify(o.text.trim())).join(', ') + '.'};
    if (el.multiple) o.selected = true; else el.value = o.value;
    fire();
    return {ok: 'Selected ' + JSON.stringify(o.text.trim()) + ' in ' + ref + '.'};
  }
  if (t === 'input' && (el.type === 'checkbox' || el.type === 'radio')) {
    const want = truth(value);
    if (el.checked !== want) { el.click(); if (el.checked !== want) { el.checked = want; fire(); } }
    return {ok: (want ? 'Checked ' : 'Unchecked ') + ref + '.'};
  }
  if (t === 'input' && el.type === 'file') return {error: ref + ' is a file field, which form_input can\'t fill.'};
  if (t === 'input' || t === 'textarea') {
    if (el.disabled) return {error: ref + ' is disabled.'};
    const set = Object.getOwnPropertyDescriptor(t === 'input' ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype, 'value').set;
    el.focus();
    set.call(el, String(value));
    fire();
    return {ok: 'Set ' + ref + ' to ' + JSON.stringify(String(el.value).slice(0, 200)) + '.'};
  }
  const role = (el.getAttribute('role') || '').toLowerCase();
  if (role === 'checkbox' || role === 'switch' || role === 'radio') {
    const want = truth(value);
    if ((el.getAttribute('aria-checked') === 'true') !== want) el.click();
    return {ok: (want ? 'Checked ' : 'Unchecked ') + ref + '.'};
  }
  if (el.isContentEditable) {
    el.focus();
    el.textContent = String(value);
    el.dispatchEvent(new InputEvent('input', {bubbles: true, inputType: 'insertText', data: String(value)}));
    return {ok: 'Set ' + ref + ' to ' + JSON.stringify(String(value).slice(0, 200)) + '.'};
  }
  return {error: ref + ' is not a form field (it is a ' + t + '); click it, or type into it, instead.'};
}
