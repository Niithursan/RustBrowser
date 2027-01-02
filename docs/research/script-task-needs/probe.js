// Runs in the page before any of its scripts: counts which page features and
// built-in methods are really called. `__without` names what to take away.
(() => {
  const R = Reflect, O = Object, desc = O.getOwnPropertyDescriptor, def = O.defineProperty,
    names = O.getOwnPropertyNames, P = Proxy, push = Array.prototype.push, apply = R.apply, construct = R.construct;
  const tell = window.__tell, here = location.href; delete window.__tell;
  const api = O.create(null), js = O.create(null), detail = O.create(null), fired = O.create(null);
  const hit = (t, k) => { t[k] = (t[k] || 0) + 1; };
  def(window, '__probe', { value: { api, js, detail, fired }, enumerable: false });
  const wrap = (f, t, k, look) => new P(f, {
    apply(g, self, args) { hit(t, k); if (look) { try { look(self, args); } catch {} } return apply(g, self, args); },
    construct(g, args, nt) { hit(t, 'new ' + k); if (look) { try { look(null, args); } catch {} } return construct(g, args, nt); },
  });
  const listen = EventTarget.prototype.addEventListener, seen = O.create(null);
  const noteEvent = (type) => {
    hit(detail, 'event:' + type);
    if (seen[type]) return; seen[type] = 1;
    apply(listen, window, [type, () => hit(fired, type), { capture: true, passive: true }]);
  };
  const looks = {
    'EventTarget.addEventListener': (s, a) => noteEvent(String(a[0])),
    'Document.createElement': (s, a) => hit(detail, 'element:' + a[0]),
    'HTMLCanvasElement.getContext': (s, a) => hit(detail, 'canvas:' + a[0]),
    'CSSStyleDeclaration.setProperty': (s, a) => hit(detail, 'style:' + (a[0][0] === '-' && a[0][1] === '-' ? '--*' : a[0])),
    'Event.preventDefault': (s) => hit(detail, 'prevented:' + s.type),
    'XMLHttpRequest.open': (s, a) => hit(detail, 'xhr:' + (a[2] === false ? 'synchronous' : 'asynchronous')),
    'matchMedia': (s, a) => hit(detail, 'media:' + a[0]),
    'Element.querySelector': (s, a) => hit(detail, 'sel:' + a[0]), 'Element.querySelectorAll': (s, a) => hit(detail, 'sel:' + a[0]),
    'Document.querySelector': (s, a) => hit(detail, 'sel:' + a[0]), 'Document.querySelectorAll': (s, a) => hit(detail, 'sel:' + a[0]),
    'Element.matches': (s, a) => hit(detail, 'sel:' + a[0]), 'Element.closest': (s, a) => hit(detail, 'sel:' + a[0]),
  };
  const done = new WeakSet();
  const ES = new Set(('Object Function Array Number parseFloat parseInt Infinity NaN undefined Boolean String Symbol Date Promise RegExp Error AggregateError EvalError RangeError ReferenceError SyntaxError TypeError URIError SuppressedError DisposableStack AsyncDisposableStack globalThis JSON Math Intl ArrayBuffer Atomics Uint8Array Int8Array Uint16Array Int16Array Uint32Array Int32Array Float16Array Float32Array Float64Array Uint8ClampedArray BigUint64Array BigInt64Array DataView Map BigInt Set Iterator WeakMap WeakSet WeakRef Proxy Reflect FinalizationRegistry decodeURI decodeURIComponent encodeURI encodeURIComponent escape unescape eval isFinite isNaN console SharedArrayBuffer Temporal').split(' '));
  const members = (o, label, t, skip) => {
    for (const k of names(o)) {
      if (skip && skip.has(k) || k === 'constructor' || k === 'prototype' || k === 'name' || k === 'length') continue;
      const d = desc(o, k); if (!d || !d.configurable) continue;
      const key = label + '.' + k;
      if (typeof d.value === 'function') { d.value = wrap(d.value, t, key, looks[key]); def(o, k, d); }
      else if (d.get || d.set) {
        const g = d.get, s = d.set, ev = k.startsWith('on') ? k.slice(2) : null;
        if (g) d.get = { get [k]() { hit(t, key); return apply(g, this, []); } }, d.get = desc(d.get, k).get;
        if (s) { const h = { set [k](v) { hit(t, key + '='); if (ev && v) noteEvent(ev); apply(s, this, [v]); } }; d.set = desc(h, k).set; }
        def(o, k, d);
      }
    }
  };
  const esSkip = new Set(['call', 'apply', 'bind', 'toString', 'valueOf', 'hasOwnProperty', 'caller', 'arguments', 'callee']);
  const globals = names(window).sort((a, b) => /^webkit/i.test(a) - /^webkit/i.test(b));
  for (const n of globals) {
    if (n === '__probe') continue;
    const d = desc(window, n); if (!d) continue;
    const v = d.value;
    if (ES.has(n)) {
      if (n === 'console' || n === 'eval' || n === 'globalThis' || v == null) continue;
      if (typeof v === 'object' || typeof v === 'function') {
        members(v, n, js, esSkip);
        if (v.prototype) members(v.prototype, n + '#', js, esSkip);
        if (n === 'Intl') for (const c of names(v)) { const q = v[c]; if (typeof q === 'function' && q.prototype) members(q.prototype, 'Intl.' + c + '#', js, esSkip); }
      }
      if (typeof v === 'function' && !v.prototype && d.configurable) { d.value = wrap(v, js, n); def(window, n, d); }
      continue;
    }
    if (typeof v === 'function' && v.prototype && /^[A-Z]/.test(n)) {
      if (!done.has(v.prototype)) { done.add(v.prototype); members(v.prototype, n, api); members(v, n + '(static)', api); }
      if (d.configurable || d.writable) { d.value = wrap(v, api, n); def(window, n, d); try { def(v.prototype, 'constructor', { value: d.value, writable: true, configurable: true }); } catch {} }
    } else if (typeof v === 'function') { if (d.configurable) { d.value = wrap(v, api, n, looks[n]); def(window, n, d); } }
    else if ((d.get || d.set) && d.configurable) {
      const g = d.get, s = d.set, ev = n.startsWith('on') ? n.slice(2) : null;
      if (g) d.get = function () { hit(api, 'window.' + n); return apply(g, this === undefined ? window : this, []); };
      if (s) d.set = function (x) { hit(api, 'window.' + n + '='); if (ev && x) noteEvent(ev); apply(s, this === undefined ? window : this, [x]); };
      def(window, n, d);
    }
  }
  for (const [o, l] of [[R.getPrototypeOf(function* () {}).prototype, 'Generator'], [R.getPrototypeOf([][Symbol.iterator]()), 'ArrayIterator'], [R.getPrototypeOf(Uint8Array).prototype, 'TypedArray#'], [R.getPrototypeOf(Uint8Array), 'TypedArray']]) members(o, l, js, esSkip);
  const F = window.Function; window.Function = new P(F, { apply(g, s, a) { hit(js, 'new Function'); return apply(g, s, a); }, construct(g, a) { hit(js, 'new Function'); return construct(g, a); } });
  for (const t of [js, api]) for (const k of names(t)) delete t[k];
  const say = JSON.stringify, when = EventTarget.prototype.addEventListener;
  def(window, '__sum', { value: () => say({ here, api, js, detail, fired }), enumerable: false });
  if (tell) apply(listen, window, ['pagehide', () => tell(say({ here, api, js, detail, fired })), { capture: true }]);
})();
