// node --expose-internals facts.cjs NAME...: what can be read from the recordings without a browser. The scripts
// of every page (files and inline), their syntax, Content-Security-Policy and the features named in them.
const fs = require('fs'), path = require('path'); const acorn = require('internal/deps/acorn/acorn/dist/acorn'); const REC = path.join(__dirname, 'rec');
const body = e => Buffer.from(e.body || '', e.b64 ? 'base64' : 'utf8').toString('utf8');
const head = (e, n) => Object.entries(e.headers || {}).find(([k]) => k.toLowerCase() === n)?.[1];
function walk(ast, src, mark) {
  const regex = (p, f) => { for (const x of f) mark('regex flag ' + x); if (/\(\?<[=!]/.test(p)) mark('regex lookbehind'); if (/\(\?<[A-Za-z]/.test(p)) mark('regex named groups'); if (/\\[pP]\{/.test(p)) mark('regex \\p{}'); };
  const stack = [[ast, null, false]];
  while (stack.length) { const [n, parent, inFn] = stack.pop(); let fn = inFn;
    switch (n.type) {
      case 'ArrowFunctionExpression': case 'FunctionExpression': case 'FunctionDeclaration': fn = true; if (n.type[0] === 'A') mark('arrow function'); if (n.async) mark(n.generator ? 'async generator' : 'async function'); else if (n.generator) mark('generator'); for (const q of n.params) { if (q.type === 'RestElement') mark('rest parameter'); if (q.type === 'AssignmentPattern') mark('default parameter'); } break;
      case 'ClassDeclaration': case 'ClassExpression': mark('class'); if (n.superClass) mark('class extends'); break;
      case 'PropertyDefinition': mark(n.static ? 'static field' : 'class field'); break; case 'PrivateIdentifier': mark('private name (#x)'); break; case 'StaticBlock': mark('static block'); break;
      case 'VariableDeclaration': mark(n.kind); break; case 'ForOfStatement': mark(n.await ? 'for await' : 'for...of'); break;
      case 'ObjectPattern': case 'ArrayPattern': mark('destructuring'); break; case 'RestElement': if (parent.type === 'ObjectPattern') mark('object rest'); break; case 'SpreadElement': mark(parent.type === 'ObjectExpression' ? 'object spread' : 'spread'); break;
      case 'TemplateLiteral': mark('template string'); break; case 'TaggedTemplateExpression': mark('tagged template'); break; case 'ChainExpression': mark('?.'); break;
      case 'AwaitExpression': if (!inFn) mark('top-level await'); break; case 'CatchClause': if (!n.param) mark('catch without a name'); break;
      case 'LogicalExpression': if (n.operator === '??') mark('??'); break; case 'AssignmentExpression': if (/^(\?\?|\|\||&&)=$/.test(n.operator)) mark('??= and its like'); if (n.operator === '**=') mark('**'); break; case 'BinaryExpression': if (n.operator === '**') mark('**'); if (n.operator === 'in' && n.left.type === 'PrivateIdentifier') mark('#x in'); break;
      case 'Literal': if (n.regex) regex(n.regex.pattern, n.regex.flags); else if (n.bigint) mark('BigInt literal'); else if (typeof n.value === 'number' && /_/.test(src.slice(n.start, n.end))) mark('numeric separator'); break;
      case 'Property': if (n.kind !== 'init') mark('getter or setter'); if (n.computed) mark('computed key'); break; case 'MethodDefinition': if (n.kind === 'get' || n.kind === 'set') mark('getter or setter'); break;
      case 'WithStatement': mark('with'); break; case 'LabeledStatement': mark('label'); break; case 'MetaProperty': mark(n.meta.name + '.' + n.property.name); break; case 'ImportExpression': mark('import()'); break; case 'ImportDeclaration': mark('import'); break;
      case 'ExportNamedDeclaration': case 'ExportDefaultDeclaration': case 'ExportAllDeclaration': mark('export'); break;
      case 'CallExpression': if (n.callee.type === 'Identifier' && n.callee.name === 'eval') mark('eval()'); if (n.callee.name === 'Function') mark('new Function'); if (n.callee.type === 'MemberExpression' && /^write(ln)?$/.test(n.callee.property.name) && n.callee.object.name === 'document') mark('document.write'); break;
      case 'NewExpression': if (n.callee.name === 'Function') mark('new Function'); break; case 'Identifier': if (n.name === 'WebAssembly') mark('names WebAssembly'); break;
      case 'MemberExpression': if (!n.computed && n.object.name === 'document' && n.property.name === 'cookie') mark('document.cookie'); if (!n.computed && n.property.name === '__proto__') mark('__proto__'); break;
    }
    for (const k in n) { const v = n[k]; if (v === null || typeof v !== 'object') continue; if (Array.isArray(v)) { for (const x of v) if (x && x.type) stack.push([x, n, fn]); } else if (v.type) stack.push([v, n, fn]); } } }
const res = {};
for (const name of process.argv.slice(2)) {
  const log = JSON.parse(fs.readFileSync(path.join(REC, name + '.json'))), out = { pages: [], scripts: [], syntax: Object.create(null), bad: [], csp: {}, hosts: [], noscript: 0 }, seen = new Set();
  const parse = (src, module, label) => { let ast, why; for (const sourceType of module ? ['module'] : ['script', 'module']) { try { ast = acorn.parse(src, { ecmaVersion: 'latest', sourceType, allowHashBang: true }); if (sourceType === 'module') out.syntax['modules'] = [...new Set([...(out.syntax['modules'] || []), label])]; break; } catch (e) { why = e.message; } } if (!ast) { out.bad.push([label, why]); return; } walk(ast, src, k => { const l = out.syntax[k] ||= []; if (!l.includes(label) && l.length < 4) l.push(label); }); };
  const modules = new Set();
  for (const e of log) if (e.type === 'Document' && e.status === 200) { const html = body(e), page = { url: e.url.slice(0, 140), files: [], inline: 0, inlineBytes: 0, modules: 0, handlers: (html.match(/<[^>]+\son[a-z]+=/gi) || []).length, noscript: (html.match(/<noscript/gi) || []).length };
    for (const m of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script/gi)) { const type = /\btype\s*=\s*["']?([^"'\s>]+)/i.exec(m[1])?.[1] || ''; if (type && !/javascript|module/i.test(type)) continue; const mod = /module/i.test(type), src = /\bsrc\s*=\s*["']?([^"'\s>]+)/i.exec(m[1])?.[1]; if (mod) page.modules++;
      if (src) { const u = new URL(src.replaceAll('&amp;', '&'), e.url).href; page.files.push(u.slice(0, 160)); if (mod) modules.add(u); } else { page.inline++; page.inlineBytes += m[2].length; if (!seen.has(m[2])) { seen.add(m[2]); parse(m[2], mod, 'inline on ' + new URL(e.url).pathname.slice(0, 50)); } } }
    const csp = head(e, 'content-security-policy'), ro = head(e, 'content-security-policy-report-only'); if (csp) out.csp[page.url] = csp.slice(0, 900); if (ro) out.csp['report only ' + page.url] = ro.slice(0, 300); out.pages.push(page); }
  for (const e of log) if (e.type === 'Script' && e.status === 200 || e.status === 200 && /javascript/.test(head(e, 'content-type') || '')) { const u = e.url; if (seen.has(u)) continue; seen.add(u); const src = body(e); out.scripts.push([u.slice(0, 200), src.length, e.size]); parse(src, modules.has(u), new URL(u).pathname.split('/').pop().slice(0, 50) + (/load\.php/.test(u) ? ' ' + (new URL(u).searchParams.get('modules') || '').slice(0, 40) : '')); }
  out.hosts = [...new Set(log.filter(e => /^http/.test(e.url)).map(e => new URL(e.url).host))]; out.kb = [(out.scripts.reduce((n, s) => n + (s[2] || 0), 0) / 1024) | 0, (out.scripts.reduce((n, s) => n + s[1], 0) / 1024) | 0];
  out.posts = log.filter(e => e.method === 'POST').map(e => e.type + ' ' + e.url.slice(0, 100)); res[name] = out;
  console.log(name, 'pages', out.pages.length, 'files', out.scripts.length, 'KB', out.kb.join('/'), 'inline', out.pages.map(p => p.inline).join(), 'csp', Object.keys(out.csp).length, 'bad', JSON.stringify(out.bad), 'hosts', out.hosts.join(' '));
}
fs.writeFileSync(path.join(__dirname, 'out', 'facts.json'), JSON.stringify(res, null, 1));
