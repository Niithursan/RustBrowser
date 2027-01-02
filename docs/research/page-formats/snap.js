// The page as it is now, as HTML without its scripts, with what was typed and ticked written into it.
(scriptsOn) => {
  const copy = document.documentElement.cloneNode(true);
  const a = [document.documentElement, ...document.documentElement.querySelectorAll('*')], b = [copy, ...copy.querySelectorAll('*')];
  const info = { shadow: [], canvas: 0, dialogs: 0, adopted: document.adoptedStyleSheets.length, scheme: matchMedia('(prefers-color-scheme: dark)').matches };
  a.forEach((e, i) => { const c = b[i];
    if (e.shadowRoot) info.shadow.push(e.localName);
    if (e.localName === 'canvas') info.canvas++;
    if (e.localName === 'dialog' && e.open) info.dialogs++;
    if (e.localName === 'input') { if (/^(checkbox|radio)$/.test(e.type)) e.checked ? c.setAttribute('checked', '') : c.removeAttribute('checked'); else if (!/^(password|file|hidden|submit|button|reset|image)$/.test(e.type)) c.setAttribute('value', e.value); }
    if (e.localName === 'textarea') c.textContent = e.value;
    if (e.localName === 'option') e.selected ? c.setAttribute('selected', '') : c.removeAttribute('selected');
    if (e.localName === 'style' && e.sheet) { try { if (scriptsOn) c.textContent = [...e.sheet.cssRules].map(r => r.cssText).join('\n'); } catch {} }
  });
  a.forEach((e, i) => { if (e.localName === 'script' || (scriptsOn && e.localName === 'noscript')) b[i].remove(); });
  for (const s of document.adoptedStyleSheets) { const x = document.createElement('style'); x.textContent = [...s.cssRules].map(r => r.cssText).join('\n'); copy.append(x); }
  return { html: (document.compatMode === 'CSS1Compat' ? '<!DOCTYPE html>' : '') + copy.outerHTML, url: location.href, title: document.title, info };
}
