// node --expose-internals syntax.cjs NAME...: which syntax the scripts of a visit contain, and which of it ran.
const fs = require('fs'), path = require('path'); const acorn = require('internal/deps/acorn/acorn/dist/acorn');
const OUT = path.join(__dirname, 'out');
function counts(s) { const n = s.src.length, c = new Int32Array(n).fill(0); const rs = []; for (const f of s.functions) f.ranges.forEach((r, i) => rs.push(r)); rs.sort((a, b) => (b.endOffset - b.startOffset) - (a.endOffset - a.startOffset)); for (const r of rs) c.fill(r.count, r.startOffset, Math.min(n, r.endOffset)); return c; }
function look(ast, src, c, all, ran, strictTop) {
  const mark = (k, p) => { all[k] = (all[k] || 0) + 1; if (c[p] > 0) ran[k] = (ran[k] || 0) + 1; };
  const body = n => n.body.type === 'BlockStatement' ? n.body.start + 1 : n.body.start;
  const regex = (p, f, at) => { mark('regex', at); for (const x of f) mark('regex flag ' + x, at); if (/\(\?<[=!]/.test(p)) mark('regex lookbehind', at); if (/\(\?[=!]/.test(p)) mark('regex lookahead', at); if (/\(\?<[A-Za-z]/.test(p)) mark('regex named groups', at); if (/\\[pP]\{/.test(p)) mark('regex \\p{}', at); if (/\\[1-9]/.test(p)) mark('regex back reference', at); };
  const stack = [[ast, null, null]];
  while (stack.length) { const [n, parent, slot] = stack.pop(); const p = n.start;
    switch (n.type) {
      case 'ArrowFunctionExpression': case 'FunctionExpression': case 'FunctionDeclaration': { const k = n.type[0] === 'A' ? 'arrow function' : 'function', b = body(n); mark(k, b); if (n.async) mark(n.generator ? 'async generator' : 'async function', b); else if (n.generator) mark('generator', b); for (const q of n.params) { if (q.type === 'RestElement') mark('rest parameter', b); if (q.type === 'AssignmentPattern') mark('default parameter', b); } break; }
      case 'ClassDeclaration': case 'ClassExpression': mark('class', p); if (n.superClass) mark('class extends', p); break;
      case 'PropertyDefinition': mark(n.static ? 'static field' : 'class field', parent ? c[parent.start] > 0 ? parent.start : p : p); break;
      case 'PrivateIdentifier': mark('private name (#x)', p); break; case 'StaticBlock': mark('static block', p); break;
      case 'VariableDeclaration': mark(n.kind, p); break;
      case 'ForOfStatement': mark(n.await ? 'for await' : 'for...of', p); break; case 'ForInStatement': mark('for...in', p); break;
      case 'ObjectPattern': case 'ArrayPattern': mark('destructuring', p); break; case 'SpreadElement': mark(parent.type === 'ObjectExpression' ? 'object spread' : 'spread', p); break;
      case 'TemplateLiteral': mark('template string', p); break; case 'TaggedTemplateExpression': mark('tagged template', p); break;
      case 'ChainExpression': mark('optional chaining', p); break; case 'AwaitExpression': mark('await', p); break; case 'YieldExpression': mark('yield', p); break;
      case 'LogicalExpression': if (n.operator === '??') mark('??', p); break;
      case 'AssignmentExpression': if (/^(\?\?|\|\||&&)=$/.test(n.operator)) mark('logical assignment', p); break;
      case 'BinaryExpression': if (n.operator === '**') mark('**', p); break;
      case 'Literal': if (n.regex) regex(n.regex.pattern, n.regex.flags, p); else if (n.bigint) mark('BigInt literal', p); break;
      case 'Property': if (n.kind !== 'init') mark('getter or setter', p); if (n.computed && parent.type === 'ObjectExpression') mark('computed key', p); break;
      case 'MethodDefinition': if (n.kind === 'get' || n.kind === 'set') mark('getter or setter', p); break;
      case 'LabeledStatement': mark('label', p); break; case 'WithStatement': mark('with', p); break; case 'TryStatement': mark('try', p); break; case 'SwitchStatement': mark('switch', p); break;
      case 'ThrowStatement': mark('throw', p); break; case 'SequenceExpression': break;
      case 'MetaProperty': mark(n.meta.name + '.' + n.property.name, p); break; case 'ImportExpression': mark('import()', p); break; case 'ImportDeclaration': mark('import', 0); break;
      case 'ExportNamedDeclaration': case 'ExportDefaultDeclaration': case 'ExportAllDeclaration': mark('export', 0); break;
      case 'Identifier': if (n.name === 'arguments') mark('arguments', p); break;
      case 'CallExpression': if (n.callee.type === 'Identifier' && n.callee.name === 'eval') mark('eval()', p); if (n.callee.type === 'Identifier' && n.callee.name === 'Function') mark('new Function', p); if (n.callee.type === 'MemberExpression' && n.callee.property.name === 'write' && n.callee.object.name === 'document') mark('document.write', p); break;
      case 'NewExpression': if (n.callee.type === 'Identifier' && /^[A-Z]\w{2,}$/.test(n.callee.name)) { if (n.callee.name === 'RegExp') { mark('new RegExp', p); } mark('new ' + n.callee.name, p); } break;
      case 'MemberExpression': if (!n.computed) { const o = n.object, k = n.property.name; if (o.type === 'MemberExpression' && !o.computed && o.property.name === 'style' && k !== 'setProperty') mark('style.' + k, p); if (o.type === 'Identifier' && o.name === 'location' || o.type === 'MemberExpression' && !o.computed && o.property.name === 'location') mark('location.' + k, p); if (o.type === 'Identifier' && /^(Symbol|WebAssembly|Atomics|Intl)$/.test(o.name)) mark(o.name + '.' + k, p); if (k === '__proto__') mark('__proto__', p); } break;
    }
    for (const k in n) { const v = n[k]; if (k === 'parent' || v === null || typeof v !== 'object') continue; if (Array.isArray(v)) { for (const x of v) if (x && x.type) stack.push([x, n, k]); } else if (v.type) stack.push([v, n, k]); }
  }
}
for (const name of process.argv.slice(2)) {
  const scripts = JSON.parse(fs.readFileSync(path.join(OUT, name + '.cover.json'))); const all = {}, ran = {}; let bytes = 0, run = 0, bad = []; let fns = 0, fnsRan = 0, evald = 0, modules = 0, inline = 0;
  for (const s of scripts) { if (/^(extension|chrome)/.test(s.url)) continue; const c = counts(s); bytes += s.src.length; for (let i = 0; i < c.length; i++) if (c[i] > 0) run++; for (const f of s.functions.slice(1)) { fns++; if (f.ranges[0].count) fnsRan++; }
    if (s.module) modules++; if (!s.url && s.stack) evald++; if (s.line || s.col) inline++;
    let ast; for (const sourceType of s.module ? ['module'] : ['script', 'module']) { try { ast = acorn.parse(s.src, { ecmaVersion: 'latest', sourceType, allowReturnOutsideFunction: true, allowHashBang: true }); break; } catch (e) { ast = null; if (sourceType === 'module') bad.push([s.url.slice(0, 90), e.message, s.src.length]); } } if (ast) look(ast, s.src, c, all, ran); }
  fs.writeFileSync(path.join(OUT, name + '.syntax.json'), JSON.stringify({ name, scripts: scripts.length, bytes, run, fns, fnsRan, evald, modules, inline, bad, all, ran }));
  console.log(name, 'scripts', scripts.length, 'KB', (bytes / 1024) | 0, 'ran', (100 * run / bytes) | 0, '% functions', fnsRan + '/' + fns, 'eval', evald, 'modules', modules, 'inline', inline, 'bad', JSON.stringify(bad));
}
