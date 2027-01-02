(() => {
  const out = { decls: {}, sels: {}, ats: {}, states: {} }; const split = t => { const r = []; let d = 0, q = '', c = ''; for (const ch of t) { if (q) { if (ch === q) q = ''; } else if (ch === '"' || ch === "'") q = ch; else if (ch === '(') d++; else if (ch === ')') d--; if (ch === ';' && !d && !q) { r.push(c); c = ''; } else c += ch; } r.push(c); return r.map(x => x.trim()).filter(Boolean); };
  const cut = (s, ch = ',') => { const r = []; let d = 0, c = ''; for (const x of s) { if (/[(\[]/.test(x)) d++; if (/[)\]]/.test(x)) d--; if (x === ch && !d) { r.push(c); c = ''; } else c += x; } r.push(c); return r.map(x => x.trim()); };
  const STATE = /:(hover|active|visited|target|focus-visible|focus-within|focus)(?![\w-])/g, PSEUDO = /::?(before|after|placeholder|marker|selection|backdrop|first-line|first-letter|details-content|file-selector-button|-[\w-]+)(\([^)]*\))?/g;
  const shown = e => { const r = e.getBoundingClientRect(); return e.checkVisibility({ visibilityProperty: true }) && (r.width > 0 || r.height > 0); };
  const vars = (v, cs, n = 0) => { let i; while (n++ < 40 && (i = v.indexOf('var(')) >= 0) { let d = 0, j = i + 3; for (; j < v.length; j++) { if (v[j] === '(') d++; if (v[j] === ')' && !--d) break; } const [name, ...rest] = cut(v.slice(i + 4, j)); const got = cs.getPropertyValue(name).trim(); v = v.slice(0, i) + (got || rest.join(', ')) + v.slice(j + 1); } return v; };
  const add = (o, k, v) => { (o[k] ??= { n: 0, ex: v }).n++; };
  const walk = (rules, parent, way) => { for (const r of rules) { const T = r.constructor.name;
    if (r instanceof CSSStyleRule) { let used = false; const many = [];
      for (let s of cut(r.selectorText)) { const full = parent ? (s.includes('&') ? s.replaceAll('&', `:is(${parent})`) : `:is(${parent}) ${s}`) : s; many.push(full); const states = full.match(STATE) || []; const base = full.replace(PSEUDO, '').replace(STATE, '').replace(/:is\(\)|:not\(\)/g, '').replace(/([>+~\s])$/, '$1*').replace(/([>+~ ])(?=[>+~]|$)/g, '$1') || '*'; let hit = null; try { hit = [...document.querySelectorAll(base)].find(shown); } catch { add(out.ats, 'unreadable selector', full); }
        if (!hit) continue; const plain = !states.length; if (plain) { used = true; add(out.sels, full, 1); if (parent) add(out.ats, 'nesting', full); for (const w of way) add(out.ats, w, full); }
        const pe = (full.match(PSEUDO) || [''])[0]; const cs = getComputedStyle(hit, /before|after/.test(pe) ? pe : null);
        for (const d of split(r.style.cssText)) { const i = d.indexOf(':'), p = d.slice(0, i).trim(); if (p.startsWith('--')) continue; const v = p + ': ' + vars(d.slice(i + 1).trim(), cs); if (plain) add(out.decls, v, full); else add(out.states, states[0] + ' ' + v, full); } }
      if (r.cssRules?.length) walk(r.cssRules, many.join(','), way); }
    else if (r instanceof CSSMediaRule) { if (matchMedia(r.conditionText).matches) walk(r.cssRules, parent, way); }
    else if (r instanceof CSSSupportsRule) { if (CSS.supports(r.conditionText)) walk(r.cssRules, parent, way); }
    else if (T === 'CSSImportRule') { try { walk(r.styleSheet.cssRules, parent, r.layerName !== null ? [...way, '@layer'] : way); } catch {} }
    else if (T === 'CSSLayerBlockRule') walk(r.cssRules, parent, [...way, '@layer']);
    else if (T === 'CSSContainerRule') walk(r.cssRules, parent, [...way, '@container ' + r.conditionText]);
    else if (T === 'CSSNestedDeclarations') { }
    else { add(out.ats, T + (T === 'CSSFontFaceRule' ? ' ' + r.style.getPropertyValue('font-family') : T === 'CSSPropertyRule' ? '' : ''), 1); if (r.cssRules && !/Keyframes/.test(T)) walk(r.cssRules, parent, [...way, T]); } } };
  out.blocked = []; for (const s of document.styleSheets) { if (s.disabled || s.media.length && !matchMedia(s.media.mediaText).matches) { out.disabled = (out.disabled || 0) + 1; continue; } try { walk(s.cssRules, '', []); } catch (e) { out.blocked.push(String(s.href)); } }
  for (const e of document.querySelectorAll('[style]')) if (shown(e)) for (const d of split(e.getAttribute('style'))) if (!d.startsWith('--')) add(out.decls, vars(d, getComputedStyle(e)), 'style=');
  out.fonts = [...document.fonts].filter(f => f.status === 'loaded').map(f => f.family + ' ' + f.weight + ' ' + f.style);
  out.details = [...document.querySelectorAll('details')].map(d => [d.open, shown(d), (d.className || '').slice(0, 50), (d.querySelector('summary')?.innerText || '').slice(0, 40)]);
  out.elements = {}; for (const e of document.querySelectorAll('svg,canvas,video,audio,dialog,fieldset,iframe,progress,meter,ruby,math,template,slot,picture,object,embed,[popover]')) if (shown(e) && !e.closest('svg svg')) out.elements[e.localName] = (out.elements[e.localName] || 0) + 1;
  return out; })()
