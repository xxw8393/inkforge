'use strict';
const $ = id => document.getElementById(id);
const KIND = {hole:'孔', slot:'腰形槽', cut:'开口', boss:'凸台', groove:'环形槽', rib:'加强筋', cross:'横孔'};
const SIDE = {front:'前面', back:'后面', left:'左面', right:'右面'};
const lateral = () => !!(B && (B.faces.find(f => f.id === face) || {}).lateral);
const FAM = {plate:'板件', turned:'回转件', bracket:'支架'};
const clone = o => JSON.parse(JSON.stringify(o));
const fx = (v, d = 2) => String(+(+v).toFixed(d) + 0);
let INFO = {examples:[], templates:[], specs:[], model:{}};
let P = null, B = null, sel = 'body', hist = [], fut = [], src = null, pend = null, mode = '3', face = 'top', err = '', seq = 0, simple = false, note = '';
const opened = {};

function h(tag, a = {}, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(a)) {
    if (v == null || v === false) continue;
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v); else if (k === 'class') e.className = v; else if (k === 'checked' || k === 'value') e[k] = v; else e.setAttribute(k, v === true ? '' : v);
  }
  e.append(...kids.flat(9).filter(x => x != null && x !== false));
  return e;
}
const btn = (t, f, a = {}) => h('button', {type:'button', onclick:f, ...a}, t);
async function api(path, body) {
  let r;
  try { r = await fetch('/api/part/' + path, body ? {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(body)} : {}); }
  catch { throw new Error('连不上本地服务，请确认 inkforge studio 还在运行'); }
  const j = await r.json().catch(() => ({error:'服务返回异常'}));
  if (!r.ok) { const e = new Error(j.error || '出错了'); e.code = r.status; throw e; }
  return j;
}
let tt; function toast(t, ms = 2600) { const e = $('toast'); e.textContent = t; const d = document.querySelector('dialog[open]'); (d || document.body).append(e); e.hidden = false; clearTimeout(tt); tt = setTimeout(() => e.hidden = true, ms); }
function busy(t) { $('busy').hidden = !t; $('busy').lastElementChild.textContent = t || ''; }
const safe = f => async (...a) => { try { await f(...a); } catch (e) { busy(); toast(e.message, 4500); } };
function b64(u8) { let s = ''; for (let i = 0; i < u8.length; i += 32768) s += String.fromCharCode.apply(null, u8.subarray(i, i + 32768)); return btoa(s); }
const unb64 = t => Uint8Array.from(atob(t), c => c.charCodeAt(0));

// ---------- 状态 ----------
const list = p => p.body.segs || p.body.flanges || [];
function holder(id, p = P) { return id === 'body' ? p.body : (p.features || []).concat(list(p)).find(f => f.id === id); }
function getMeta(path) { return (P.meta || {})[path]; }
function commit(f, {render = true} = {}) {
  hist.push(JSON.stringify(P)); if (hist.length > 100) hist.shift(); fut = [];
  dropPend(); f(P);
  try { localStorage.setItem('inkforge.part', JSON.stringify(P)); } catch {}
  if (render) draw(); else top_();
  return rebuild();
}
function replace(q) { return commit(p => { for (const k in p) delete p[k]; Object.assign(p, q); }); }
function setVal(id, k, v, soft) {
  const path = id + '.' + k; v = String(v).trim();
  if (!soft) return commit(p => { writeVal(p, id, k, v, path); });
  // 就地更新，避免 Tab 到下一格时丢焦点
  const r = commit(p => { writeVal(p, id, k, v, path); }, {render:false}), row = $('f_' + k).closest('.f');
  row.classList.remove('guess'); row.children[2].replaceWith(tag(path)); row.querySelector('.why')?.remove(); drawTree();
  if (['n'].includes(k)) setTimeout(() => { const a = document.activeElement, i = a.id, s = [a.selectionStart, a.selectionEnd]; drawProps(); if (i && $(i)) { $(i).focus(); try { $(i).setSelectionRange(...s); } catch {} } });
  return r;
}
function writeVal(p, id, k, v, path = id + '.' + k) {
  const o = id === 'p' ? p.params.find(q => q.name === k) : holder(id, p), key = id === 'p' ? 'v' : k;
  const old = o[key] ?? '', m = (p.meta ||= {})[path];
  const keep = m && m.src !== 'user' ? {src:m.src, why:m.why || '', v:old} : m && m.was;
  if (v === '' && id !== 'p') delete o[key]; else o[key] = v;
  p.meta[path] = {src:'user', why:m && m.src === 'model' ? m.why : '', ...(keep ? {was:keep} : {})};
}
function travel(a, b) { if (!a.length) return; dropPend(); b.push(JSON.stringify(P)); P = JSON.parse(a.pop()); if (!holder(sel)) sel = 'body'; localStorage.setItem('inkforge.part', JSON.stringify(P)); draw(); rebuild(); }
$('undo').onclick = () => travel(hist, fut); $('redo').onclick = () => travel(fut, hist);
async function rebuild() {
  const my = ++seq, p = pend ? pend.part : P;
  try {
    const r = await api('build', {part:p}); if (my !== seq) return;
    B = r; err = '';
    if (!B.faces.some(f => f.id === face)) face = B.faces[0].id;
    loadMesh(); refresh();
  } catch (e) { if (my !== seq) return; err = e.message; refresh(); }
}
async function open(p, o = {}) {
  P = clone(p); P.features ||= []; P.params ||= []; P.meta ||= {}; P.printer ||= {};
  src = o.src || null; simple = !!o.simple; hist = []; fut = []; pend = null; sel = 'body'; B = null; face = 'top'; cal = null; note = '';
  $('cutAx').value = ''; $('ov').checked = !!src;
  document.body.classList.remove('home');
  resetCam(); setMode(o.mode || '3'); draw();
  localStorage.setItem('inkforge.part', JSON.stringify(P));
  if (src && src.img) keepSrc(src);
  await rebuild();
}
async function keepSrc(src) {
  try {
    if (src.id) await api('src', {id:src.id});
    else if (src.img) {
      const c = src.img, g = c.getContext('2d'), d = g.getImageData(0, 0, c.width, c.height).data, rgb = new Uint8Array(c.width * c.height * 3);
      for (let i = 0, j = 0; i < d.length; i += 4, j += 3) { rgb[j] = d[i]; rgb[j + 1] = d[i + 1]; rgb[j + 2] = d[i + 2]; }
      await api('src', {w:c.width, h:c.height, rgb:b64(rgb)});
    }
  } catch {}
}
async function loadSrc() {
  try {
    const r = await fetch('/api/part/src.png'); if (!r.ok) return null;
    const im = await createImageBitmap(await r.blob()), c = document.createElement('canvas');
    c.width = im.width; c.height = im.height; c.getContext('2d').drawImage(im, 0, 0); im.close();
    return c;
  } catch { return null; }
}
function refresh() { top_(); drawSide(); paint(); if (B && !pend) paintVals(); }
function top_() {
  if (document.activeElement !== $('name')) $('name').value = P.name || '';
  $('undo').disabled = !hist.length; $('redo').disabled = !fut.length;
  $('err').hidden = !err; $('err').textContent = err ? err + (B ? '（显示的是上一个有效模型）' : '') : '';
  const bl = blockers(); $('bOut').title = bl.join('；'); $('bOut').classList.toggle('primary', !bl.length);
  $('size').textContent = B ? `${B.size.map(v => fx(v, 1)).join(' × ')} 毫米 · ${fx(B.volume / 1000, 1)} cm³ · 实心 PLA 约 ${fx(B.volume * 0.00124, 0)} 克` : '';
  const used = B ? B.faces.filter(f => !f.lateral || f.id === face || B.insts.some(i => i.face === f.id)) : [];
  const fb = $('face'); fb.hidden = mode !== '2' || used.length < 2;
  if (!fb.hidden) { fb.replaceChildren(...used.map(f => h('option', {value:f.id}, f.name))); fb.value = face; }
  $('ovBox').hidden = !(mode === '2' && src && src.img && P.view && P.body.kind === 'plate' && !lateral());
}
const blockers = () => err ? [err] : !B ? ['正在生成'] : B.issues.filter(i => i.block).map(i => i.msg);
$('name').onchange = e => commit(p => p.name = e.target.value.trim() || '零件');
function pick(id, go) { sel = id; const o = holder(id); if (o && P.body.kind === 'bracket') { const f = o.kind ? o.on || list(P)[0].id : id; if (f !== 'body') face = f; }
  if (o && P.body.kind === 'plate') { if (o.kind === 'cross') face = o.on || 'front'; else if (o.kind) face = 'top'; } draw(); if (go) $('props').scrollIntoView({block:'nearest'}); }

// ---------- 面板 ----------
function draw() { if (!P) return; top_(); drawParams(); drawTree(); drawProps(); drawSide(); paint(); }
function field(id, k, label, ph = '') {
  const o = id === 'p' ? null : holder(id), path = id + '.' + k, m = getMeta(path), v = o[k] ?? '';
  const inp = h('input', {type:'text', id:'f_' + k, 'data-path':path, value:String(v), placeholder:ph, spellcheck:'false', onchange:e => setVal(id, k, e.target.value, true), onkeydown:e => { if (e.key === 'Enter') e.target.blur(); }});
  const ev = h('span', {class:'ev'});
  return h('div', {class:'f' + (m && m.src === 'model' ? ' guess' : '')}, h('label', {for:'f_' + k}, label), h('div', {class:'wrap'}, inp, ev), tag(path), m && m.why && m.src !== 'user' ? h('div', {class:'why'}, m.why) : null);
}
function paintVals() {
  for (const i of document.querySelectorAll('input[data-path]')) {
    const v = B.vals[i.dataset.path], e = i.nextElementSibling;
    if (e && e.classList.contains('ev')) e.textContent = v != null && i.value !== '' && isNaN(+i.value) ? '=' + fx(v) : '';
  }
}
function tag(path) {
  const m = getMeta(path); if (!m) return h('span');
  const [t, d] = {measured:['测', '从图上量得，点击确认'], default:['缺', '程序缺省值，点击确认'], model:['猜', '模型推测：' + (m.why || '') + '。点击确认'], user:['定', m.was ? '你定的值，点击恢复为 ' + (m.was.v || '空') : '你定的值，点击解锁']}[m.src] || ['?', ''];
  return btn(t, () => commit(p => {
    if (m.src !== 'user') return m.src === 'model' ? (p.meta[path] = {...m, src:'user'}) : (p.meta[path] = {...m, src:'user', lock:1, prev:m.src});
    const [a, k] = [path.slice(0, path.indexOf('.')), path.slice(path.indexOf('.') + 1)];
    if (!m.was) { if (m.prev) p.meta[path] = {src:m.prev, why:m.why || ''}; else delete p.meta[path]; return; }
    const o = a === 'p' ? p.params.find(q => q.name === k) : holder(a, p), key = a === 'p' ? 'v' : k;
    if (m.was.v === '' && a !== 'p') delete o[key]; else o[key] = m.was.v;
    p.meta[path] = {src:m.was.src, why:m.was.why};
  }), {class:'tag ' + m.src, title:d, 'aria-label':d});
}
function choose(id, k, label, opts, def = '', after) {
  const path = id + '.' + k, m = getMeta(path), cur = holder(id)[k] ?? def;
  const s = h('select', {id:'f_' + k, onchange:e => after ? commit(p => after(p, e.target.value)) : setVal(id, k, e.target.value)}, Object.entries(opts).map(([v, t]) => h('option', {value:v}, t)));
  s.value = cur;
  return h('div', {class:'f' + (m && m.src === 'model' ? ' guess' : '')}, h('label', {for:'f_' + k}, label), s, tag(path), m && m.why && m.src !== 'user' ? h('div', {class:'why'}, m.why) : null);
}
const more = (key, title, on, ...kids) => h('details', {open:opened[key] ?? on, ontoggle:e => { if (e.target.isConnected) opened[key] = e.target.open; }}, h('summary', {}, title), kids);
const num = (id, k, d = 0) => { const v = B && B.vals[id + '.' + k]; if (v != null) return v; const o = holder(id); const x = o && parseFloat(o[k]); return x == null || isNaN(x) ? d : x; };

function drawParams() {
  const ps = P.params || [], shown = ps.filter(q => !simple || q.show);
  const row = q => {
    const path = 'p.' + q.name, i = h('input', {type:'text', value:String(q.v), 'aria-label':q.name, onchange:e => setVal('p', q.name, e.target.value), onkeydown:e => e.key === 'Enter' && e.target.blur()});
    if (simple) return h('div', {class:'f'}, h('label', {}, q.name), i, h('span'));
    return h('div', {class:'prm'}, h('input', {type:'checkbox', checked:!!q.show, title:'在模板里显示', 'aria-label':'在模板里显示 ' + q.name, onchange:e => commit(p => p.params.find(x => x.name === q.name).show = e.target.checked, {render:false})}),
      h('input', {type:'text', value:q.name, 'aria-label':'参数名', onchange:e => renameParam(q.name, e.target.value.trim())}), i,
      btn('×', () => commit(p => { p.params = p.params.filter(x => x.name !== q.name); if (p.meta) delete p.meta[path]; }), {class:'ic', title:'删除参数'}));
  };
  const add = () => { let n = 1; while (ps.some(q => q.name === '尺寸' + n)) n++; commit(p => (p.params ||= []).push({name:'尺寸' + n, v:'10', show:true})); };
  $('params').replaceChildren(h('h2', {}, simple ? '常用参数' : '参数', simple ? null : btn('添加', add, {class:'sm'})), ...shown.map(row),
    ...(simple ? [btn('显示全部细节', () => { simple = false; draw(); }, {class:'gap'})] : ps.length ? [h('p', {class:'hint'}, '勾选的参数会在模板里显示。')] : []));
}
function renameParam(a, b) {
  if (!b || a === b) return drawParams();
  if (!/^[A-Za-z_\u4e00-\u9fa5][\w\u4e00-\u9fa5]*$/.test(b) || P.params.some(q => q.name === b)) { toast('参数名要文字开头、不能重复，只用文字数字和下划线'); return drawParams(); }
  const sub = s => typeof s === 'string' ? s.replace(/[A-Za-z_\u4e00-\u9fa5][\w\u4e00-\u9fa5]*/g, w => w === a ? b : w) : Array.isArray(s) ? s.map(sub) : s;
  commit(p => {
    p.params.forEach(q => { if (q.name === a) q.name = b; q.v = sub(q.v); });
    for (const o of [p.body, ...list(p), ...p.features]) for (const k in o) if (!['id', 'kind', 'shape', 'on', 'spec', 'head', 'side', 'mirror', 'corner'].includes(k)) o[k] = sub(o[k]);
    if (p.meta && p.meta['p.' + a]) { p.meta['p.' + b] = p.meta['p.' + a]; delete p.meta['p.' + a]; }
  });
}
function brief(f) {
  const spec = f.spec || (f.d ? 'Ø' + f.d : '');
  let t = {hole:spec, slot:f.l + '×' + (f.spec || f.w), groove:'高 ' + (f.at ?? 0), rib:'边长 ' + f.len, cross:SIDE[f.on || 'front'] + ' ' + (f.shape === 'rect' ? f.w + '×' + f.h : spec)}[f.kind];
  if (t == null) t = (f.shape || (f.kind === 'boss' ? 'circle' : 'rect')) === 'rect' ? f.w + '×' + f.h : f.shape === 'poly' ? '自定义' : 'Ø' + f.d;
  return t + ({bore:' 沉孔', sink:' 沉头', nut:' 螺母'}[f.head] || '') + (f.mirror ? ' 镜像' : '') + (+f.n > 1 || +f.nx > 1 || +f.ny > 1 ? ' 阵列' : '');
}
function item(id, t, s, ...ex) { return h('li', {class:(sel === id ? 'sel' : '') + ((holder(id) || {}).off ? ' off' : ''), 'data-id':id}, btn([t, h('small', {}, s)], () => pick(id, true), {class:'pick'}), ex, (getMeta(id + '.*') || {}).src === 'model' ? h('span', {class:'tag model', title:'模型推测'}, '猜') : null); }
function drawTree() {
  $('tree').hidden = $('srcBox').hidden = simple;
  const b = P.body, L = list(P), seg = b.kind === 'turned' ? '段' : '块翼板';
  const kinds = b.kind === 'turned' ? ['hole', 'slot', 'cut', 'groove'] : b.kind === 'bracket' ? ['hole', 'slot', 'cut', 'boss', 'rib'] : ['hole', 'slot', 'cut', 'boss', 'cross'];
  $('tree').replaceChildren(...[
    h('h2', {}, FAM[b.kind] || '主体'),
    h('ul', {class:'list'}, item('body', '主体', b.kind === 'plate' ? '厚 ' + b.t : b.kind === 'turned' ? L.length + ' 段' : '宽 ' + b.w),
      L.map((q, i) => item(q.id, '第 ' + (i + 1) + ' ' + seg, (b.kind === 'turned' ? 'Ø' + q.d + ' 长 ' : '长 ') + q.len))),
    L.length ? h('div', {class:'row gap'}, btn('加一' + seg, addSeg, {class:'sm'})) : null,
    h('h2', {style:'margin-top:16px'}, '特征', h('small', {}, String(P.features.length))),
    h('ul', {class:'list'}, P.features.map(f => item(f.id, KIND[f.kind] || f.kind, brief(f) + ' · ' + f.id,
      btn(f.off ? '开' : '关', () => commit(p => { const o = holder(f.id, p); if (o.off) delete o.off; else o.off = true; }), {class:'ic', title:f.off ? '启用' : '临时关闭', 'aria-label':(f.off ? '启用 ' : '关闭 ') + f.id})))),
    h('div', {class:'chips', style:'margin-top:8px'}, kinds.map(k => btn('＋' + KIND[k], () => addFeat(k), {class:'sm', 'data-add':k})))].filter(Boolean));
  if (src && src.views) return $('srcBox').replaceChildren(h('h2', {}, src.views.length + ' 张照片合成', btn('调整照片', openViews, {class:'sm', id:'reViews'})), ...(src.notes.map(t => h('div', {class:'issue'}, t))),
    h('div', {class:'chips'}, Object.entries(FAM).filter(([k]) => k !== b.kind).map(([k, t]) => btn('改成' + t, () => reroll(k), {class:'sm'}))), h('p', {class:'hint'}, '重新合成会丢掉之后的修改，可以撤销。'));
  $('srcBox').replaceChildren(...(src ? [h('h2', {}, '重新识别'), h('div', {class:'chips'}, Object.entries(FAM).filter(([k]) => k !== b.kind).map(([k, t]) => btn('改成' + t, () => reroll(k), {class:'sm'}))), h('p', {class:'hint'}, '用同一张图按另一类重新识别，可以撤销。')] : []));
}
const reroll = safe(async kind => {
  if (src.views) { const r = await api('fuse', {views:src.views, kind, printer:P.printer}); src.notes = r.notes; sel = 'body'; face = 'top'; resetCam(); return replace(r.part); }
  const v = P.view || {}, r = await api('recognize', {shapes:src.shapes, kind, k:v.k, calibrated:!!P.calibrated, printer:P.printer, ...(v.m ? {m:v.m} : {})});
  sel = 'body'; resetCam(); await replace(r.part);
});
function newId(c, all) { let i = 1; while (all.some(f => f.id === c + i)) i++; return c + i; }
function addSeg() {
  const L = list(P), last = L[L.length - 1], t = P.body.kind === 'turned', id = newId(t ? 's' : 'k', L);
  sel = id;
  commit(p => { const l = list(p); if (t) l.push({id, len:'10', d:last.d2 || last.d}); else { l[l.length - 1].bend ||= (l.length > 1 ? l[l.length - 2].bend : '90') || '90'; l.push({id, len:'20'}); } mark(p, id); });
}
function mark(p, id) { (p.meta ||= {})[id + '.*'] = {src:'user', why:''}; }
function faceInfo() {
  const o = holder(sel); let id = lateral() ? 'top' : face;
  if (P.body.kind === 'bracket' && o) id = o.kind ? o.on || list(P)[0].id : list(P).some(q => q.id === sel) ? sel : face;
  const f = B && (B.faces.find(f => f.id === id) || B.faces[0]); if (!f) return {id, x:10, y:10, s:20};
  const bx = box(f.ring); let x = (f.span[0] + f.span[1]) / 2, y = (bx[1] + bx[3]) / 2; const s = Math.min(f.span[1] - f.span[0], bx[3] - bx[1]);
  if (P.body.kind === 'turned') x = bx[2] * 0.75;
  const taken = (a, b) => B.insts.some(i => i.face === f.id && !i.add && inside(a, b, i.ring));
  if (P.body.kind !== 'turned' && (taken(x, y) || !inside(x, y, f.ring))) {
    outer: for (let r = 1; r < 6; r++) for (let a = 0; a < 8; a++) { const u = x + Math.cos(a * .785) * r * s * .15, v = y + Math.sin(a * .785) * r * s * .15; if (inside(u, v, f.ring) && !taken(u, v)) { x = u; y = v; break outer; } }
  }
  return {id:f.id, x, y, s};
}
function addFeat(k) {
  if (P.features.length >= 80) return toast('特征太多了');
  const g = faceInfo(), id = newId('f', P.features), r = v => fx(Math.max(1, Math.round(v * 2) / 2)), d = Math.min(8, Math.max(1.5, g.s * .15));
  const at = {x:fx(g.x, 1), y:fx(g.y, 1)};
  let f = {id, kind:k, ...({hole:{...at, d:r(d)}, slot:{...at, l:r(d * 2.5), w:r(d)}, cut:{...at, shape:'rect', w:r(d * 2), h:r(d * 1.5), depth:r(Math.max(1, num('body', 't', 4) / 2))}, boss:{...at, shape:'circle', d:r(d * 2), rise:'5'}}[k] || {})};
  if (k === 'groove') { const L = list(P), i = L.findIndex(q => q.id === sel) < 0 ? L.length - 1 : L.findIndex(q => q.id === sel); const z = L.slice(0, i).reduce((s, q) => s + num(q.id, 'len'), 0), l = num(L[i].id, 'len'); f = {id, kind:k, at:fx(z + l / 2 - 1), w:fx(Math.min(2, l / 2)), depth:fx(Math.min(1, num(L[i].id, 'd') / 10))}; }
  if (k === 'rib') { const L = list(P), i = Math.min(Math.max(0, L.findIndex(q => q.id === g.id)), L.length - 2); f = {id, kind:k, on:L[i].id, y:fx(num('body', 'w') / 2), w:'3', len:r(Math.min(num(L[i].id, 'len'), num(L[i + 1].id, 'len')) / 4)}; }
  else if (k === 'cross') { const on = lateral() ? face : 'front', q = B && B.faces.find(x => x.id === on), w = q ? q.span[1] : g.x * 2, t = num('body', 't', 10), d = Math.min(6, Math.max(1, Math.floor(t * .5 * 2) / 2));
    const taken = x => B && B.insts.some(i => i.face === on && Math.abs(i.c[0] - x) < d * 1.5); let x = w / 2; for (const r of [.3, .7, .15, .85]) if (taken(x)) x = w * r;
    f = {id, kind:k, on, x:fx(x, 1), z:fx(t / 2, 1), d:fx(d)}; }
  else if (P.body.kind === 'bracket') f.on = g.id;
  else if (lateral()) face = 'top';
  sel = id; if (f.on) face = f.on;
  commit(p => { p.features.push(f); mark(p, id); });
}
function remove(id) {
  const L = list(P), i = L.findIndex(q => q.id === id);
  if (i >= 0 && L.length <= (P.body.kind === 'turned' ? 1 : 2)) return toast('已经不能再少了');
  sel = 'body';
  commit(p => {
    if (i >= 0) { const l = list(p), key = p.body.kind === 'turned' ? 'segs' : 'flanges'; p.body[key] = l.filter(q => q.id !== id); const e = p.body[key][p.body[key].length - 1]; delete e.bend;
      p.features = p.features.filter(f => f.on !== id && !(f.kind === 'rib' && f.on === e.id)); }
    else p.features = p.features.filter(f => f.id !== id);
    for (const k in p.meta || {}) { const a = k.split('.')[0]; if (a !== 'p' && !holder(a, p)) delete p.meta[k]; }
  });
}
function drawnShape(id, dflt) {
  const o = holder(id), s = o.shape || dflt, F = (k, l, ph) => field(id, k, l, ph);
  const opts = {rect:'矩形', circle:'圆形', hex:'六边形', poly:'多边形'};
  const change = (p, v) => {
    const q = holder(id, p), w = num(id, 'w', num(id, 'd', 40)), hh = num(id, 'h', num(id, 'd', 30));
    let W = w, H = hh;
    if (s === 'poly') { const pts = ptsOf(id), b = box(pts.flat()); W = b[2] - b[0]; H = b[3] - b[1]; }
    const sh = Math.min(W, H);
    delete q.pts;
    if (v === 'rect') { q.w = fx(W); q.h = fx(H); delete q.d; }
    else if (v === 'poly') { const a = id === 'body' ? [0, 0] : [-W / 2, -H / 2]; q.pts = [[a[0], a[1]], [a[0] + W, a[1]], [a[0] + W, a[1] + H], [a[0], a[1] + H]].map(c => c.map(x => fx(x))); delete q.w; delete q.h; delete q.d; }
    else { q.d = fx(sh); delete q.w; delete q.h; }
    q.shape = v; (p.meta ||= {})[id + '.shape'] = {src:'user', why:''};
  };
  return [choose(id, 'shape', '形状', opts, dflt, change),
    s === 'rect' ? [F('w', '宽 X'), F('h', '高 Y')] : s === 'poly' ? null : F('d', s === 'hex' ? '对边距离' : '直径'),
    s === 'rect' || s === 'hex' || s === 'poly' ? [F('r', o.corner === 'chamfer' ? '转角倒角' : '转角圆角', '0'), +o.r || s === 'poly' || isNaN(+(o.r || 0)) ? choose(id, 'corner', '转角形式', {fillet:'圆角', chamfer:'倒角'}, 'fillet') : null] : null,
    s === 'poly' ? ptsTable(id) : null];
}
const ptsOf = id => (holder(id).pts || []).map((q, i) => q.slice(0, 2).map((v, j) => isNaN(+v) ? ((B && B.vals[id + '.pts'] || [])[i] || [0, 0])[j] : +v));
function ptsTable(id) {
  const pts = holder(id).pts || [];
  const ed = (i, j) => h('td', {}, h('input', {type:'text', value:String(pts[i][j] ?? ''), 'aria-label':`点${i + 1} ${'XYR'[j]}`, placeholder:j === 2 ? '同整体' : '', onchange:e => commit(p => { const q = holder(id, p).pts[i]; q[j] = e.target.value.trim(); if (j === 2 && !q[j]) q.length = 2; mark(p, id); }, {render:false})}));
  const ins = i => commit(p => { const c = ptsOf(id), a = c[i], b = c[(i + 1) % c.length]; holder(id, p).pts.splice(i + 1, 0, [fx((a[0] + b[0]) / 2), fx((a[1] + b[1]) / 2)]); mark(p, id); });
  return more('pts', `轮廓点（${pts.length}）`, pts.length <= 12, h('p', {class:'hint', style:'margin:0 0 4px'}, '可在二维图里直接拖动。'), h('table', {class:'pts'}, h('tr', {}, ['X', 'Y', '圆角', ''].map(t => h('th', {}, t))),
    pts.slice(0, 160).map((_, i) => h('tr', {}, ed(i, 0), ed(i, 1), ed(i, 2), h('td', {style:'white-space:nowrap'}, btn('＋', () => ins(i), {class:'ic', title:'在后面插入一点'}), pts.length > 3 ? btn('×', () => commit(p => { holder(id, p).pts.splice(i, 1); mark(p, id); }), {class:'ic', title:'删除'}) : null)))));
}
function drawProps() {
  const el = $('props'); el.hidden = simple; if (!holder(sel)) sel = 'body';
  const o = holder(sel), id = sel, F = (k, l, ph) => field(id, k, l, ph), b = P.body, L = list(P), act = document.activeElement && document.activeElement.id;
  let t, c;
  if (id === 'body') {
    t = '主体';
    c = b.kind === 'plate' ? [drawnShape(id, 'rect'), F('t', '厚度'), F('edge', '上缘倒角', '0')] : b.kind === 'turned' ? [F('bore', '贯通内孔', '0（实心）'), h('p', {class:'hint'}, '各段从下往上排列。端面特征以轴心为原点。')] : [F('w', '宽度'), F('t', '厚度'), F('gusset', '转角加强', '0')];
  } else if (!o.kind) {
    const i = L.indexOf(o), last = i === L.length - 1;
    if (b.kind === 'turned') { t = `第 ${i + 1} 段`; c = [F('len', '长度'), F('d', o.shape === 'hex' ? '对边距离' : '直径'), o.shape === 'hex' ? null : F('d2', '末端直径', '同直径'), choose(id, 'shape', '截面', {'':'圆形', hex:'六角'})]; }
    else { t = `第 ${i + 1} 块翼板`; c = [F('len', '外边长'), last ? null : F('bend', '折弯角', '90'), h('p', {class:'hint'}, '长度量到转角外侧。折弯角左转为正，右转为负。')]; }
  } else {
    t = (KIND[o.kind] || '') + ' ' + id; const k = o.kind, on = Object.fromEntries(L.map((q, i) => [q.id, `第 ${i + 1} 块`]));
    const specs = Object.fromEntries([['', '自定义'], ...INFO.specs.map(s => [s.name, `${s.name}（Ø${s.d}）`])]);
    const dk = k === 'slot' ? 'w' : 'd';
    const setSpec = (p, v) => { const q = holder(id, p); writeVal(p, id, 'spec', v); if (v) delete q[dk]; else { q[dk] ||= fx((INFO.specs.find(s => s.name === o.spec) || {d:5}).d); delete q.head; if (p.meta[id + '.head']) delete p.meta[id + '.head']; } };
    if (k === 'cross') c = [choose(id, 'on', '所在面', SIDE, 'front', (p, v) => { writeVal(p, id, 'on', v); face = v; }), F('x', '距左边 X'), F('z', '离底高度 Z'),
      choose(id, 'shape', '形状', {circle:'圆形', rect:'矩形'}, 'circle', (p, v) => { const q = holder(id, p); writeVal(p, id, 'shape', v); if (v === 'rect') { const d = num(id, 'd', (INFO.specs.find(s => s.name === q.spec) || {d:5}).d); q.w = q.h = fx(d); delete q.d; delete q.spec; } else { q.d = fx(Math.min(num(id, 'w', 5), num(id, 'h', 5))); delete q.w; delete q.h; } }),
      o.shape === 'rect' ? [F('w', '宽'), F('h', '高')] : [choose(id, 'spec', '螺丝规格', specs, '', setSpec), o.spec ? null : F('d', '直径')],
      F('depth', '深度', '通孔'), more('pat', '阵列', !!o.nx, F('nx', '数量', '1'), F('dx', '间距', '0')), h('p', {class:'hint'}, '位置按正对这个面看的方向量。圆形横孔用细台阶近似。')];
    else if (k === 'groove') c = [F('at', '起始高度', '0'), F('w', '槽宽'), F('depth', '槽深')];
    else if (k === 'rib') c = [choose(id, 'on', '所在转角', Object.fromEntries(Object.entries(on).slice(0, -1)), L[0].id), F('y', '位置 Y'), F('w', '筋厚', '3'), F('len', '边长'), F('len2', '另一边长', '同边长')];
    else c = [b.kind === 'bracket' ? choose(id, 'on', '所在翼板', on, L[0].id, (p, v) => { writeVal(p, id, 'on', v); face = v; }) : null, F('x', '位置 X', '0'), F('y', '位置 Y', '0'),
      k === 'slot' ? F('l', '总长') : null,
      k === 'hole' || k === 'slot' ? [choose(id, 'spec', '螺丝规格', specs, '', setSpec), o.spec ? null : F(dk, k === 'slot' ? '槽宽' : '直径')] : drawnShape(id, k === 'boss' ? 'circle' : 'rect'),
      k === 'boss' ? F('rise', '凸起高度') : F('depth', '深度', '通孔'),
      k === 'hole' && o.spec ? choose(id, 'head', '头部形式', {'':'无', bore:'柱形沉孔', sink:'锥形沉头', nut:'螺母槽'}) : null,
      k === 'hole' && (!o.head || o.head === 'none') ? F('chamfer', '孔口倒角', '0') : null,
      k !== 'hole' ? F('angle', '旋转角', '0') : null,
      k !== 'boss' ? choose(id, 'side', '加工面', {top:'上面', bottom:'底面'}, 'top') : null,
      more('pat', '阵列与镜像', ['nx', 'ny', 'n', 'mirror'].some(q => o[q]), F('nx', 'X 向数量', '1'), F('dx', 'X 间距', '0'), F('ny', 'Y 向数量', '1'), F('dy', 'Y 间距', '0'), F('n', '环形数量', '1'),
        (o.n && o.n !== '1') ? [F('cx', '环形中心 X', '面中心'), F('cy', '环形中心 Y', '面中心')] : null, choose(id, 'mirror', '镜像', {'':'无', x:'左右', y:'上下', xy:'四向'}))];
  }
  const m = getMeta(id + '.*');
  el.replaceChildren(h('h2', {}, t, id === 'body' ? null : h('span', {class:'chips'}, o.kind ? btn('复制', () => { const n = newId('f', P.features); sel = n; commit(p => { const c = clone(o); c.id = n; if (c.x != null) { const m = c.kind === 'cross' ? 'x' : 'y'; c[m] = isNaN(+c[m]) ? `(${c[m]})+5` : fx(+c[m] + 5); } p.features.push(c); mark(p, n); }); }, {class:'sm'}) : null, btn('删除', () => remove(id), {class:'sm', id:'del'}))),
    ...[m && m.src === 'model' ? h('div', {class:'card hot', style:'margin-bottom:8px'}, '模型建议' + (m.why ? '：' + m.why : ''), h('div', {class:'row gap'}, btn('确认', () => confirmM(id + '.*'), {class:'sm'}))) : null, ...[c].flat(3)].filter(Boolean));
  if (act && act.startsWith('f_') && $(act)) $(act).focus();
  if (B) paintVals();
}
const confirmM = path => commit(p => { for (const [k, m] of Object.entries(p.meta || {})) if (m.src === 'model' && (!path || k === path)) m.src = 'user'; });

// 标定
let cal = null;
function drawSide() {
  if (!P) return;
  const keep = document.activeElement && document.activeElement.id, kept = keep && /^(c|n)_/.test(keep) ? [keep, document.activeElement.value] : null;
  drawCal(); drawAssist(); drawPrev();
  const I = B ? B.issues.filter(i => i.on !== 'scale') : [];
  $('issues').replaceChildren(...[h('h2', {}, '检查'), ...(B && !B.issues.length && !err ? [h('div', {class:'good'}, '可以导出，没有发现问题')] : []),
    ...I.slice(0, 12).map(i => btn((i.block ? '' : (i.on === 'body' ? '主体：' : i.on + '：')) + i.msg, () => holder(i.on) && (simple = false, pick(i.on, true)), {class:'issue' + (i.block ? ' block' : '')})),
    I.some(i => i.on === 'confirm') ? btn('全部确认', () => confirmM(''), {class:'sm', id:'okAll'}) : null].filter(Boolean));
  const T = B && !err && !pend && !simple ? B.tips : [];
  $('tips').replaceChildren(...(T.length ? [h('h2', {}, '规整建议', T.length > 1 ? btn('全部采纳', () => apply(mergeTips(T), 'tidy'), {class:'sm'}) : null), ...T.map(t => h('div', {class:'tip'}, h('span', {}, t.title, h('small', {}, `最多改动 ${t.delta} 毫米`)), btn('采纳', () => apply(t.ops, 'tidy'), {class:'sm'})))] : []));
  if (kept && $(kept[0])) { $(kept[0]).value = kept[1]; $(kept[0]).focus(); }
  drawPrinter();
}
function mergeTips(T) {
  // 套规格属于猜测，留给用户单独采纳；同一字段只改一次
  const seen = new Set(), out = [], merge = T.filter(t => t.ops.some(o => o.op === 'del'));
  const all = T.filter(t => !t.ops.some(o => /\.spec$/.test(o.path || '')) && !merge.includes(t));
  for (const t of [...merge, ...all]) { const o = t.ops.filter(o => !seen.has(o.path)); o.forEach(o => o.path && seen.add(o.path)); out.push(...o); }
  return out;
}
const apply = safe(async (ops, who) => { const r = await api('apply', {part:P, ops, who}); if (!r.done) return toast(r.dropped[0] || '没有可改的内容'); if (!holder(sel, r.part)) sel = 'body'; await replace(r.part); });
function measures() {
  const b = P.body, out = [], m = (t, v) => v > 0 && out.push([t, v]);
  if (b.kind === 'plate') { if (b.shape === 'rect' || !b.shape) { m('总宽 X', num('body', 'w')); m('总高 Y', num('body', 'h')); } else if (b.d) m('外径', num('body', 'd')); else if (B) { const x = box(B.faces[0].ring); m('总宽 X', x[2] - x[0]); m('总高 Y', x[3] - x[1]); } }
  if (b.kind === 'turned') { m('总长', list(P).reduce((s, q) => s + num(q.id, 'len'), 0)); m('最大直径', Math.max(...list(P).map(q => Math.max(num(q.id, 'd'), num(q.id, 'd2'))))); }
  if (b.kind === 'bracket') list(P).forEach((q, i) => m(`第 ${i + 1} 块长`, num(q.id, 'len')));
  const o = holder(sel); if (o && o.kind === 'hole' && !o.spec) out.unshift([o.id + ' 的孔径', num(sel, 'd')]);
  if (cal && cal.len) out.unshift(['图上量的两点', cal.len]);
  return out;
}
let calPick = '';
function drawCal() {
  const el = $('calib'), open_ = !P.calibrated || cal;
  if (!open_) return el.replaceChildren(...(P.view || src && src.views ? [btn('重新标定尺寸', () => { cal = {}; drawCal(); }, {class:'sm'})] : []));
  const M = measures(); if (!M.length) return el.replaceChildren();
  const s = h('select', {id:'c_s', style:'width:100%', onchange:e => { calPick = e.target.value; $('c_v').value = fx(M[s.selectedIndex][1], 1); }}, M.map(([t, v]) => h('option', {value:t}, `${t}（现在 ${fx(v, 1)}）`)));
  if (M.some(m => m[0] === calPick)) s.value = calPick;
  const v = h('input', {type:'number', id:'c_v', step:'any', min:'0', value:fx(M[s.selectedIndex][1], 1), 'aria-label':'实际长度', onfocus:e => e.target.select()});
  const go = safe(async e => { e.preventDefault(); const r = await api('scale', {part:P, from:M[s.selectedIndex][1], to:+v.value}); cal = null; calPick = ''; v.blur(); await replace(r.part); toast('尺寸已标定'); });
  el.replaceChildren(h('form', {class:'card' + (P.calibrated ? '' : ' hot'), onsubmit:go}, h('h2', {}, '标定真实尺寸'), s,
    h('div', {class:'row gap', style:'flex-wrap:nowrap'}, v, h('span', {style:'white-space:nowrap'}, '毫米'), h('button', {class:'primary', id:'c_ok'}, '确定')),
    h('div', {class:'row'}, btn(cal && cal.on ? '取消量取' : '在图上量两点', () => { const on = !(cal && cal.on); cal = on ? {on, p:[]} : (P.calibrated ? {} : null); if (on) setMode('2'); refresh(); }, {class:'sm', id:'c_m'}), P.calibrated ? btn('收起', () => { cal = null; refresh(); }, {class:'sm'}) : null),
    h('p', {class:'hint'}, cal && cal.on ? '在二维图上依次点两个点，会吸附到孔心和角点。' : '量到的尺寸会一起等比缩放。')));
}
let waiting = false;
function drawAssist() {
  const el = $('assist'); if (simple) return el.replaceChildren();
  const i = h('input', {type:'text', id:'n_v', value:note, placeholder:'补充说明（可选），如：固定电机用', 'aria-label':'给模型的补充说明', oninput:e => note = e.target.value});
  el.replaceChildren(h('h2', {}, '智能补全', h('small', {title:INFO.model.name}, INFO.model.ready ? '本地模型已连接' : '未连接模型')), i,
    h('div', {class:'row gap'}, btn(INFO.model.ready ? '让模型补全' : '按规则补全', () => assist(''), {id:'fill', disabled:waiting})), h('p', {class:'hint'}, INFO.model.ready ? '模型会估计厚度、深度、规格等，你改过的值不会被动。' : '没有本地模型时只能用少量内置规则。'));
}
const assist = safe(async ask => {
  if (waiting) return; if (err) return toast('先修正当前的错误');
  dropPend(); waiting = true; busy(ask ? '正在理解修改…' : INFO.model.ready ? '本地模型正在分析零件…' : '补全中…');
  const base = P;
  try {
    const body = {part:P, ask, note}; if (!ask && INFO.model.ready && src && src.img && P.body.kind === 'plate' && P.view) body.image = labeled();
    if (!ask && INFO.model.ready && src && src.views) { body.image = sheet(); body.multi = true; }
    const r = await api('assist', body); busy();
    pend = {...r, base, who:r.source === 'rules' ? 'rule' : ask ? 'edit' : 'model', use:r.done.map(() => true)};
    if (ask && r.done.length) $('ask').value = '';
    await rebuild(); $('right').scrollTop = 0;
  } finally { waiting = false; busy(); drawAssist(); }
});
$('askbar').onsubmit = e => { e.preventDefault(); const t = $('ask').value.trim(); if (t) assist(t); };
function dropPend() { pend = null; }
const previewOps = safe(async () => {
  const ops = pend.done.filter((_, i) => pend.use[i]); const r = await api('apply', {part:pend.base, ops, who:pend.who});
  if (pend.part.name !== pend.base.name || pend.nm) { pend.nm ||= pend.part.name; r.part.name = pend.nm; } pend.part = r.part; await rebuild();
});
function drawPrev() {
  const el = $('preview'); if (!pend) return el.replaceChildren();
  const n = pend.use.filter(Boolean).length, q = pend;
  el.replaceChildren(h('div', {class:'card hot'}, h('h2', {}, (q.source === 'rules' ? '规则补全' : '修改预览'), q.vision ? h('small', {}, '已参考原图') : null),
    q.summary ? h('p', {style:'margin:0 0 6px'}, q.summary) : null,
    q.kind && src ? h('p', {class:'msg'}, `模型觉得这更像${FAM[q.kind]}。 `, btn('改成' + FAM[q.kind], () => reroll(q.kind), {class:'sm'})) : null,
    q.done.length ? q.done.map((o, i) => h('label', {class:'tip'}, h('input', {type:'checkbox', checked:q.use[i], onchange:e => { q.use[i] = e.target.checked; previewOps(); }}), h('span', {class:'grow'}, o.text.replace(/\b(front|back|left|right|bore|sink|nut|bottom|top|xy|rect|circle|hex|chamfer)\b/g, w => ({...SIDE, bore:'柱形沉孔', sink:'锥形沉头', nut:'螺母槽', bottom:'底面', top:'上面', xy:'四向', rect:'矩形', circle:'圆形', hex:'六角', chamfer:'倒角'})[w]), o.why ? h('small', {}, o.why) : null))) : h('p', {class:'hint'}, '没有可应用的修改。'),
    q.dropped.length ? h('details', {}, h('summary', {}, `略过 ${q.dropped.length} 条`), q.dropped.map(d => h('div', {}, d))) : null,
    h('div', {class:'row gap'}, q.done.length ? btn('应用', () => { const r = q.part; pend = null; if (!holder(sel, r)) sel = 'body'; replace(r); }, {class:'primary', id:'yes', disabled:!n}) : null, btn(q.done.length ? '放弃' : '关闭', () => { pend = null; rebuild(); }, {id:'no'}))));
}
function drawPrinter() {
  if ($('printer').contains(document.activeElement) && document.activeElement.tagName === 'INPUT') return;
  const pr = P.printer || {}, bed = pr.bed || [220, 220, 250];
  const N = (t, v, f, st = 0.1) => h('div', {class:'f'}, h('label', {}, t), h('input', {type:'number', step:st, value:v, 'aria-label':t, onchange:e => { e.target.blur(); const x = parseFloat(e.target.value); if (!isNaN(x)) commit(p => f(p.printer ||= {}, x)); }}));
  const o = h('select', {id:'orient', 'aria-label':'摆放方向', onchange:e => commit(p => (p.printer ||= {}).orient = e.target.value)}, Object.entries({auto:'自动', base:'原样', flip:'翻面', front:'向前倒', back:'向后倒', left:'向左倒', right:'向右倒'}).map(([v, t]) => h('option', {value:v}, t))); o.value = pr.orient || 'auto';
  $('printer').replaceChildren(more('pr', '打印设置', false, h('div', {class:'f'}, h('label', {for:'orient'}, '摆放方向'), o), N('喷嘴直径', pr.nozzle ?? 0.4, (q, x) => q.nozzle = x), N('配合间隙', pr.fit ?? 0.2, (q, x) => q.fit = x, 0.05),
    ['X', 'Y', 'Z'].map((a, i) => N('成型 ' + a, bed[i], (q, x) => { q.bed = [...bed]; q.bed[i] = x; }, 5)), h('p', {class:'hint'}, '配合间隙只加在选了螺丝规格的孔上。')));
}

// ---------- 三维 ----------
const cv = $('gl'), gl = cv.getContext('webgl', {antialias:true, preserveDrawingBuffer:false});
let cam, M = null, prog;
function resetCam() { cam = {az:P && P.body.kind === 'bracket' ? -0.7 : 0.5, el:0.65, z:1, c:null}; }
function init() {
  if (!gl) { $('v3').disabled = true; return; }
  const sh = (t, s) => { const o = gl.createShader(t); gl.shaderSource(o, s); gl.compileShader(o); return o; };
  prog = gl.createProgram();
  gl.attachShader(prog, sh(gl.VERTEX_SHADER, `attribute vec3 p,n;attribute float g;uniform mat4 m;uniform vec3 eye;varying vec3 v,nn;varying float t;void main(){v=p;nn=n;t=g;gl_Position=m*vec4(p,1.);}`));
  gl.attachShader(prog, sh(gl.FRAGMENT_SHADER, `precision highp float;varying vec3 v,nn;varying float t;uniform vec4 cut;uniform float sel,pk;uniform vec3 eye;
  void main(){if(dot(v,cut.xyz)>cut.w)discard;if(pk>.5){float i=floor(t+.5)+1.;gl_FragColor=vec4(mod(i,256.)/255.,floor(i/256.)/255.,0.,1.);return;}
  vec3 n=normalize(nn);bool s=sel>.5&&abs(t-sel)<.5;
  if(!gl_FrontFacing){gl_FragColor=vec4(s?vec3(.85,.45,.25):vec3(.86,.62,.5),.0+1.);return;}
  vec3 b=s?vec3(.95,.6,.35):(t>.5?vec3(.52,.63,.74):vec3(.6,.71,.82));
  float d=max(dot(n,normalize(vec3(.4,-.5,.8))),0.)*.5+max(dot(n,normalize(vec3(-.7,.3,.3))),0.)*.2+max(dot(n,eye),0.)*.15;
  gl_FragColor=vec4(b*(.45+d),1.);}`));
  gl.linkProgram(prog); gl.useProgram(prog); gl.enable(gl.DEPTH_TEST);
}
function loadMesh() {
  const pos = new Float32Array(unb64(B.pos).buffer), tri = new Uint32Array(unb64(B.tri).buffer), tg = new Uint16Array(unb64(B.tag).buffer);
  const d = new Float32Array(tri.length * 7);
  for (let i = 0; i < tg.length; i++) {
    const a = tri[3 * i] * 3, b = tri[3 * i + 1] * 3, c = tri[3 * i + 2] * 3;
    const ux = pos[b] - pos[a], uy = pos[b + 1] - pos[a + 1], uz = pos[b + 2] - pos[a + 2], vx = pos[c] - pos[a], vy = pos[c + 1] - pos[a + 1], vz = pos[c + 2] - pos[a + 2];
    const n = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
    [a, b, c].forEach((q, j) => d.set([pos[q], pos[q + 1], pos[q + 2], ...n, tg[i]], (i * 3 + j) * 7));
  }
  if (!gl) return;
  if (M) gl.deleteBuffer(M.buf);
  const buf = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, buf); gl.bufferData(gl.ARRAY_BUFFER, d, gl.STATIC_DRAW);
  M = {buf, n:tri.length};
  ['p', 'n', 'g'].forEach((k, i) => { const l = gl.getAttribLocation(prog, k); gl.enableVertexAttribArray(l); gl.vertexAttribPointer(l, i < 2 ? 3 : 1, gl.FLOAT, false, 28, i * 12); });
  const r = Math.hypot(...B.size); if (!cam.r || Math.abs(r / cam.r - 1) > 0.5) { cam.r = r; cam.h = B.size[2]; }
}
function size(c) { const k = window.devicePixelRatio || 1, w = Math.round(c.clientWidth * k), hh = Math.round(c.clientHeight * k); if (c.width !== w || c.height !== hh) { c.width = w; c.height = hh; } return k; }
function draw3(pk) {
  if (!gl || !M || !B) return; size(cv); gl.viewport(0, 0, cv.width, cv.height);
  const {az, el, z, r} = cam, e = [Math.cos(el) * Math.sin(az), -Math.cos(el) * Math.cos(az), Math.sin(el)], R = [Math.cos(az), Math.sin(az), 0], U = [-Math.sin(el) * Math.sin(az), Math.sin(el) * Math.cos(az), Math.cos(el)];
  const c = [0, 0, cam.h / 2], dist = r * (1.9 / Math.min(1, cv.clientWidth / cv.clientHeight + .05)) * z, o = e.map((v, i) => c[i] + v * dist), dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  const f = 3.0, asp = cv.width / cv.height, ne = r * .1, fa = r * 30, A = (fa + ne) / (ne - fa), C = 2 * fa * ne / (ne - fa), sx = f / asp, sy = f;
  const row = (a, s) => [a[0] * s, a[1] * s, a[2] * s, -dot(a, o) * s];
  const m = [row(R, sx), row(U, sy), [...row(e, A).slice(0, 3), -dot(e, o) * A + C], row(e, -1)];
  const u = k => gl.getUniformLocation(prog, k);
  gl.uniformMatrix4fv(u('m'), false, [0, 1, 2, 3].flatMap(i => m.map(q => q[i])));
  gl.uniform3fv(u('eye'), e); gl.uniform1f(u('pk'), pk ? 1 : 0); gl.uniform1f(u('sel'), pend ? 0 : B.parts.indexOf(sel) + 1);
  const ax = $('cutAx').value, at = +$('cutAt').value, [X, Y, Z] = B.size;
  gl.uniform4fv(u('cut'), ax === '' ? [0, 0, 1, 1e9] : [['1', '0', '0'].map((v, i) => +(i === +ax) * (ax === '1' ? -1 : 1)), [X * (at - .5), Y * (at - .5), Z * (1 - at)][ax]].flat());
  gl.clearColor(...(pk ? [0, 0, 0, 1] : [.957, .953, .945, 1])); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT); gl.drawArrays(gl.TRIANGLES, 0, M.n);
}
let dr = null;
cv.onpointerdown = e => { dr = {x:e.clientX, y:e.clientY, az:cam.az, el:cam.el, mv:0}; cv.setPointerCapture(e.pointerId); cv.classList.add('drag'); };
cv.onpointermove = e => { if (!dr) return; const dx = e.clientX - dr.x, dy = e.clientY - dr.y; dr.mv = Math.max(dr.mv, Math.hypot(dx, dy)); if (dr.mv < 4) return; cam.az = dr.az - dx * .01; cam.el = Math.max(-1.55, Math.min(1.55, dr.el + dy * .01)); draw3(); };
cv.onpointerup = e => {
  const d = dr; dr = null; cv.classList.remove('drag'); if (!d || d.mv >= 4 || !B || pend) return;
  const r = cv.getBoundingClientRect(), k = size(cv), cx = Math.round((e.clientX - r.left) * k), cy = Math.round(cv.height - 1 - (e.clientY - r.top) * k); draw3(true);
  // 点进通孔中间时，找左右两侧同一个孔壁
  const W = cv.width, H = cv.height, row = new Uint8Array(W * 4), col = new Uint8Array(H * 4);
  gl.readPixels(0, cy, W, 1, gl.RGBA, gl.UNSIGNED_BYTE, row); gl.readPixels(cx, 0, 1, H, gl.RGBA, gl.UNSIGNED_BYTE, col); draw3();
  const get = (a, n) => a[n * 4] + a[n * 4 + 1] * 256 - 1, seek = (a, n, s, len) => { for (n += s; n >= 0 && n < len; n += s) { const v = get(a, n); if (v >= 0) return v; } return -1; };
  let i = get(row, cx);
  if (i < 0) for (const [a, n, len] of [[row, cx, W], [col, cy, H]]) { const l = seek(a, n, -1, len); if (l > 0 && l === seek(a, n, 1, len)) { i = l; break; } } simple = i > 0 ? false : simple; pick(i > 0 ? B.parts[i - 1] : 'body');
};
cv.onwheel = e => { e.preventDefault(); cam.z = Math.max(.3, Math.min(4, cam.z * Math.exp(e.deltaY * .002))); draw3(); };
$('cutAx').onchange = $('cutAt').oninput = () => { $('cutAt').hidden = $('cutAx').value === ''; draw3(); };
$('v3').onclick = () => setMode('3'); $('v2').onclick = () => setMode('2'); $('fitV').onclick = () => { resetCam(); loadMesh(); paint(); };
$('face').onchange = e => { face = e.target.value; top_(); paint(); }; $('ov').onchange = () => paint();
function setMode(m) { if (!gl) m = '2'; mode = m; cv.hidden = m !== '3'; $('flat').hidden = m !== '2'; $('cutBox').hidden = m !== '3'; $('fitV').hidden = m !== '3'; $('cutAt').hidden = $('cutAx').value === ''; $('v3').classList.toggle('on', m === '3'); $('v2').classList.toggle('on', m === '2'); if (P) { top_(); paint(); } }
function paint() { if (!P) return; if (mode === '3') draw3(); else draw2(); }
new ResizeObserver(() => paint()).observe($('stage'));

// ---------- 二维 ----------
const fc = $('flat'), g2 = fc.getContext('2d'); let V = null, drag = null;
function box(r) { const b = [1e9, 1e9, -1e9, -1e9]; for (let i = 0; i < r.length; i += 2) { b[0] = Math.min(b[0], r[i]); b[1] = Math.min(b[1], r[i + 1]); b[2] = Math.max(b[2], r[i]); b[3] = Math.max(b[3], r[i + 1]); } return b; }
function inside(x, y, r) { let c = false; for (let i = 0, j = r.length - 2; i < r.length; j = i, i += 2) if ((r[i + 1] > y) !== (r[j + 1] > y) && x < (r[j] - r[i]) * (y - r[i + 1]) / (r[j + 1] - r[i + 1]) + r[i]) c = !c; return c; }
const S = (x, y) => [V.ox + x * V.k, V.oy - y * V.k];
const inv = (x, y) => [(x - V.ox) / V.k, (V.oy - y) / V.k];
function path(g, r, f) { g.beginPath(); for (let i = 0; i < r.length; i += 2) g.lineTo(...f(r[i], r[i + 1])); g.closePath(); }
function toView(v, x, y) { if (v.m) { const m = v.m, w = m[6] * x + m[7] * y + 1; [x, y] = [(m[0] * x + m[1] * y + m[2]) / w, (m[3] * x + m[4] * y + m[5]) / w]; } const c = Math.cos(-v.t), s = Math.sin(-v.t); return [(x * c - y * s - v.x) * v.k, (x * s + y * c - v.y) * v.k]; }
function overlay(g, f, p) {

  const {img} = src, at = (x, y) => f(...toView(p.view, x, img.height - y)), N = p.view.m ? 12 : 1, W = img.width / N, H = img.height / N;
  for (let i = 0; i < N; i++) for (let j = 0; j < N; j++) { const a = at(i * W, j * H), b = at((i + 1) * W, j * H), c = at(i * W, (j + 1) * H); g.save(); g.transform((b[0] - a[0]) / W, (b[1] - a[1]) / W, (c[0] - a[0]) / H, (c[1] - a[1]) / H, a[0], a[1]); const e = N > 1 ? W * .02 : 0; g.drawImage(img, i * W, j * H, W + e, H + e, 0, 0, W + e, H + e); g.restore(); }
}
function handles() {
  const o = holder(sel); if (!o || o.shape !== 'poly' || pend || lateral()) return [];
  let c = [0, 0], t = 0; if (sel !== 'body') { if ((o.on || (P.body.kind === 'bracket' ? list(P)[0].id : 'top')) !== face) return []; const i = B.insts.find(i => i.id === sel && i.first); if (!i) return []; c = i.c; t = num(sel, 'angle') * Math.PI / 180; }
  return ptsOf(sel).map(([x, y], i) => ({i, c, t, x:c[0] + x * Math.cos(t) - y * Math.sin(t), y:c[1] + x * Math.sin(t) + y * Math.cos(t)}));
}
function dim(a, b, off, t, vert) {
  g2.strokeStyle = g2.fillStyle = '#57534e'; g2.lineWidth = 1; g2.beginPath(); const d = vert ? [off, 0] : [0, off];
  g2.moveTo(...a); g2.lineTo(a[0] + d[0] * 1.2, a[1] + d[1] * 1.2); g2.moveTo(...b); g2.lineTo(b[0] + d[0] * 1.2, b[1] + d[1] * 1.2); g2.moveTo(a[0] + d[0], a[1] + d[1]); g2.lineTo(b[0] + d[0], b[1] + d[1]); g2.stroke();
  g2.save(); g2.translate((a[0] + b[0]) / 2 + d[0], (a[1] + b[1]) / 2 + d[1]); if (vert) g2.rotate(-Math.PI / 2); const w = g2.measureText(t).width + 8; g2.fillStyle = '#f4f3f1'; g2.fillRect(-w / 2, -8, w, 16); g2.fillStyle = '#44403c'; g2.fillText(t, 0, 0); g2.restore();
}
function draw2() {
  const k = size(fc), W = fc.clientWidth, H = fc.clientHeight; g2.setTransform(k, 0, 0, k, 0, 0); g2.fillStyle = '#f4f3f1'; g2.fillRect(0, 0, W, H);
  if (!B) return; const f = B.faces.find(f => f.id === face) || B.faces[0], I = B.insts.filter(i => i.face === f.id), b = box(f.ring);
  if (!drag || !V) { const a = box(f.ring.concat(...I.filter(i => i.add).map(i => i.ring))); const s = Math.min((W - 140) / (a[2] - a[0]), (H - 220) / (a[3] - a[1])); V = {k:s, ox:W / 2 + 10 - (a[0] + a[2]) / 2 * s, oy:H / 2 - 10 + (a[1] + a[3]) / 2 * s}; }
  const p = pend ? pend.part : P, ov = !$('ovBox').hidden && $('ov').checked && p.view;
  if (ov) overlay(g2, S, p);
  path(g2, f.ring, S); g2.fillStyle = ov ? '#99b5d133' : '#b9cfe3'; g2.fill(); g2.lineWidth = 1.5; g2.strokeStyle = ov ? '#ef4444' : '#3b5b7a'; g2.stroke();
  if (f.span[0] > b[0] + .01 || f.span[1] < b[2] - .01) { g2.fillStyle = '#00000018'; for (const [x0, x1] of [[b[0], f.span[0]], [f.span[1], b[2]]]) { const [u, v] = S(x0, b[3]); g2.fillRect(u, v, (x1 - x0) * V.k, (b[3] - b[1]) * V.k); } }
  g2.font = '12px -apple-system,sans-serif'; g2.textAlign = 'center'; g2.textBaseline = 'middle';
  for (const i of [...I].sort((a, c) => c.add - a.add)) {
    const on = i.id === sel && !pend, dd = drag && drag.id === i.id && drag.moved ? [drag.dx, drag.dy] : [0, 0], T = (x, y) => S(x + dd[0], y + dd[1]);
    path(g2, i.ring, T); g2.fillStyle = on ? (ov ? '#fb923c55' : '#fdba74') : ov ? '#00000000' : i.add ? '#8fb0cf' : '#fff'; g2.fill();
    g2.strokeStyle = on ? '#c2410c' : ov ? '#ef4444' : '#3b5b7a'; g2.lineWidth = on ? 2 : 1.2; g2.setLineDash(i.first ? [] : [4, 3]); g2.stroke(); g2.setLineDash([]);
    if (i.first) { g2.fillStyle = ov ? '#fff' : '#292524'; if (ov) { g2.strokeStyle = '#000a'; g2.lineWidth = 3; g2.strokeText(i.id, ...T(...i.c)); } g2.fillText(i.id, ...T(...i.c)); }
  }
  dim(S(b[0], b[1]), S(b[2], b[1]), 22, fx(b[2] - b[0], 1)); dim(S(b[0], b[1]), S(b[0], b[3]), -24, fx(b[3] - b[1], 1), true);
  const cur = I.find(i => i.id === sel && i.first);
  if (cur && !pend) { const dd = drag && drag.id === sel && drag.moved ? [drag.dx, drag.dy] : [0, 0], c = [cur.c[0] + dd[0], cur.c[1] + dd[1]];
    g2.strokeStyle = '#c2410c'; g2.lineWidth = 1; g2.setLineDash([3, 3]); g2.beginPath(); g2.moveTo(...S(b[0], c[1])); g2.lineTo(...S(...c)); g2.lineTo(...S(c[0], b[1])); g2.stroke(); g2.setLineDash([]);
    const t = `X ${fx(c[0], 1)}  ${f.lateral ? 'Z' : 'Y'} ${fx(c[1], 1)}`; g2.fillStyle = '#9a3412'; g2.fillText(t, S((b[0] + b[2]) / 2, 0)[0], S(0, b[3])[1] - 18); }
  const hs = handles();
  if (drag && drag.pt) { g2.beginPath(); hs.forEach(q => g2.lineTo(...S(q.x + (q.i === drag.pt.i ? drag.dx : 0), q.y + (q.i === drag.pt.i ? drag.dy : 0)))); g2.closePath(); g2.strokeStyle = '#c2410c'; g2.stroke(); }
  for (const q of hs) { const m = drag && drag.pt && drag.pt.i === q.i, r = hs.length > 30 ? 5 : 9; const [u, v] = S(q.x + (m ? drag.dx : 0), q.y + (m ? drag.dy : 0)); g2.fillStyle = '#fff'; g2.strokeStyle = '#c2410c'; g2.lineWidth = 1.5; g2.fillRect(u - r / 2, v - r / 2, r, r); g2.strokeRect(u - r / 2, v - r / 2, r, r); }
  if (cal && cal.p) { g2.strokeStyle = g2.fillStyle = '#db2777'; g2.lineWidth = 2; g2.beginPath(); cal.p.forEach(q => g2.lineTo(...S(...q))); g2.stroke(); for (const q of cal.p) { g2.beginPath(); g2.arc(...S(...q), 4, 0, 7); g2.fill(); } }
}
const loc = e => { const r = fc.getBoundingClientRect(); return inv(e.clientX - r.left, e.clientY - r.top); };
const hit = ([x, y]) => { const I = B.insts.filter(i => i.face === face && inside(x, y, i.ring)); const ar = i => { const b = box(i.ring); return (b[2] - b[0]) * (b[3] - b[1]); }; return I.sort((a, b) => ar(a) - ar(b))[0]; };
function snapP(q) {
  const f = B.faces.find(f => f.id === face), c = []; for (const i of B.insts) if (i.face === face) c.push(i.c);
  const b = box(f.ring); c.push([b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]); if (f.ring.length <= 48) for (let i = 0; i < f.ring.length; i += 2) c.push([f.ring[i], f.ring[i + 1]]);
  let best = q, d = 12 / V.k; for (const s of c) { const e = Math.hypot(s[0] - q[0], s[1] - q[1]); if (e < d) { d = e; best = s; } }
  return best;
}
fc.onpointerdown = e => {
  if (!B || !V || pend) return; const q = loc(e);
  if (cal && cal.on) { cal.p.push(snapP(q)); if (cal.p.length === 2) { const l = Math.hypot(cal.p[0][0] - cal.p[1][0], cal.p[0][1] - cal.p[1][1]); if (l > 0) { cal = {p:cal.p, len:l}; calPick = ''; } else cal.p.pop(); } refresh(); return; }
  const hd = handles().find(a => Math.hypot(a.x - q[0], a.y - q[1]) * V.k < 8);
  fc.setPointerCapture(e.pointerId);
  if (hd) { drag = {pt:hd, q, dx:0, dy:0}; return; }
  const i = hit(q); simple = false; pick(i ? i.id : P.body.kind === 'bracket' ? face : 'body');
  if (i) { const first = B.insts.find(a => a.id === i.id && a.first); drag = {id:i.id, q, c:first.c, dx:0, dy:0}; }
};
fc.onpointermove = e => {
  if (!B || !V) return; const q = loc(e);
  if (!drag) { fc.style.cursor = cal && cal.on ? 'crosshair' : hit(q) || handles().some(a => Math.hypot(a.x - q[0], a.y - q[1]) * V.k < 8) ? 'move' : 'default'; return; }
  let dx = q[0] - drag.q[0], dy = q[1] - drag.q[1]; if (!drag.moved && Math.hypot(dx, dy) * V.k < 3) return; drag.moved = true;
  const c = drag.c || [drag.pt.x, drag.pt.y], st = e.shiftKey ? .1 : .5; drag.dx = Math.round((c[0] + dx) / st) * st - c[0]; drag.dy = Math.round((c[1] + dy) / st) * st - c[1]; draw2();
};
const shift = (v, d) => d === 0 && v != null ? null : v != null && v !== '' && isNaN(+v) ? (Math.abs(d) < 1e-6 ? null : `${v}${d < 0 ? '-' : '+'}${fx(Math.abs(d))}`) : 1;
fc.onpointerup = fc.onpointercancel = () => {
  const d = drag; drag = null; if (!d || !d.moved) return;
  commit(p => {
    if (d.pt) { const o = holder(sel, p), q = o.pts[d.pt.i], s = ptsOf(sel)[d.pt.i], c = Math.cos(-d.pt.t), n = Math.sin(-d.pt.t), nx = s[0] + d.dx * c - d.dy * n, ny = s[1] + d.dx * n + d.dy * c;
      [[nx, nx - s[0]], [ny, ny - s[1]]].forEach(([v, dd], j) => { const r = shift(q[j], dd); if (r) q[j] = r === 1 ? fx(v) : r; }); mark(p, sel); }
    else [['x', 0, d.dx], [holder(d.id, p).kind === 'cross' ? 'z' : 'y', 1, d.dy]].forEach(([k, j, dd]) => { if (Math.abs(dd) < 1e-6) return; const r = shift(holder(d.id, p)[k], dd); writeVal(p, d.id, k, r === 1 ? fx(d.c[j] + dd) : r); });
  });
};
function labeled() {
  if (!B) return undefined; const b = box(B.faces[0].ring.concat(...src.shapes.outer.reduce((a, v, i, s) => i % 2 ? a : a.concat(toView(P.view, v, s[i + 1])), [])));
  const pad = Math.max(b[2] - b[0], b[3] - b[1]) * .08, k = 768 / (Math.max(b[2] - b[0], b[3] - b[1]) + 2 * pad), c = document.createElement('canvas'); c.width = (b[2] - b[0] + 2 * pad) * k; c.height = (b[3] - b[1] + 2 * pad) * k;
  const g = c.getContext('2d'), T = (x, y) => [(x - b[0] + pad) * k, (b[3] + pad - y) * k]; g.fillStyle = '#fff'; g.fillRect(0, 0, c.width, c.height); overlay(g, T, P);
  g.font = 'bold 18px sans-serif'; g.textAlign = 'center';
  for (const i of B.insts.filter(i => i.first && i.face === B.faces[0].id).slice(0, 30)) { const r = box(i.ring), [u, v] = T(i.c[0], r[3]); path(g, i.ring, T); g.strokeStyle = '#f00'; g.lineWidth = 1.5; g.stroke(); g.strokeStyle = '#fff'; g.lineWidth = 4; g.strokeText(i.id, u, v - 5); g.fillStyle = '#e00'; g.fillText(i.id, u, v - 5); }
  return c.toDataURL('image/jpeg', .85);
}

// ---------- 导出与模板 ----------
function dialog(t, ...kids) { $('iT').textContent = t; $('iB').replaceChildren(...kids.filter(Boolean)); if (!$('dInfo').open) $('dInfo').showModal(); }
for (const b of document.querySelectorAll('[data-x]')) b.onclick = () => b.closest('dialog').close();
function save_(data, name, type) { const a = h('a', {href:URL.createObjectURL(new Blob([data], {type})), download:name}); a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 5000); }
$('bOut').onclick = safe(async () => {
  if (pend) return toast('先应用或放弃正在预览的修改');
  const bl = blockers(); if (bl.length) return dialog('还不能导出', ...bl.map(m => h('div', {class:'issue block'}, m)), h('div', {class:'row gap'}, B && !err && B.issues.some(i => i.on === 'confirm') ? btn('全部确认并继续', async () => { $('dInfo').close(); await confirmM(''); $('bOut').onclick(); }) : btn('知道了', () => $('dInfo').close())));
  busy('正在导出…'); const r = await api('export', {part:P}); busy();
  const nm = (P.name || 'part').replace(/[\\/:*?"<>|]/g, '_'), dl = () => save_(unb64(r.stl), nm + '.stl', 'model/stl'); dl();
  dialog('已导出', h('p', {class:'good'}, `${nm}.stl 已开始下载`), h('p', {class:'hint', style:'overflow-wrap:anywhere'}, '模型、预览图和检查报告保存在 ' + r.dir),
    h('details', {style:'margin-top:10px'}, h('summary', {}, '查看检查报告'), h('pre', {style:'white-space:pre-wrap;max-height:260px;overflow:auto'}, r.report)),
    h('div', {class:'row gap'}, btn('再次下载 STL', dl), btn('下载 part.json', () => save_(r.json, nm + '.json', 'application/json'))));
});
$('bSave').onclick = () => {
  if (pend) return toast('先应用或放弃正在预览的修改');
  const bl = blockers(); if (bl.length) return dialog('还不能存为模板', ...bl.map(m => h('div', {class:'issue block'}, m)));
  const cands = P.body.kind === 'plate' ? [['w', '宽'], ['h', '高'], ['d', '直径'], ['t', '厚度']] : P.body.kind === 'bracket' ? [['w', '宽度'], ['t', '厚度']] : [['bore', '内孔']];
  const c = cands.filter(([k]) => !P.params.some(q => q.show) && P.body[k] != null && !isNaN(+P.body[k]) && !P.params.some(q => q.name === cands.find(x => x[0] === k)[1]));
  const cs = c.map(([k, l]) => [k, l, h('input', {type:'checkbox', checked:true})]), nm = h('input', {type:'text', id:'tName', value:P.name || '', maxlength:30, 'aria-label':'模板名'}), msg = h('p', {class:'msg err', hidden:true});
  let over = false; nm.oninput = () => { over = false; ok.textContent = '保存'; };
  const ok = h('button', {class:'primary'}, '保存');
  dialog('存为模板', h('form', {onsubmit:async e => { e.preventDefault();
    const q = clone(P); for (const [k, l, i] of cs) if (i.checked) { q.params.push({name:l, v:q.body[k], show:true}); q.body[k] = l; }
    try { INFO.templates = (await api('save', {part:q, name:nm.value, overwrite:over})).templates; home(); $('dInfo').close(); toast('模板已保存，可在“新建”里找到'); }
    catch (x) { msg.hidden = false; msg.textContent = x.message; over = x.code === 409; ok.textContent = over ? '覆盖' : '保存'; } }},
    nm, c.length ? h('div', {style:'margin-top:10px'}, '把这些尺寸作为常用参数：', h('div', {class:'row'}, cs.map(([, l, i]) => h('label', {}, i, l)))) : h('p', {class:'hint'}, '模板打开时只显示勾选的参数。'), msg, h('div', {class:'row gap'}, ok)));
};
$('bNew').onclick = () => { dropPend(); document.body.classList.add('home'); home(); };
function home() {
  const mk = (t, sm) => btn(t.name, () => open(t.part, {simple:sm && (t.part.params || []).some(q => q.show)}));
  $('exs').replaceChildren(...INFO.examples.map(t => mk(t, false)), ...(P ? [btn('回到刚才的零件', () => { document.body.classList.remove('home'); refresh(); }, {id:'cont'})] : []));
  $('mineBox').hidden = !INFO.templates.length; $('mine').replaceChildren(...INFO.templates.map(t => h('span', {class:'chips'}, mk(t, true), btn('改名', () => renameTpl(t.name), {class:'sm'}), btn('删除', () => dropTpl(t.name), {class:'sm'}))));
}
async function renameTpl(n) {
  const to = prompt('新的模板名', n); if (!to || to === n) return;
  try { INFO.templates = (await api('rename', {name:n, to:to.trim()})).templates; home(); toast('模板已改名'); } catch (e) { toast(e.message, 4500); }
}
async function dropTpl(n) {
  if (!confirm('删除模板「' + n + '」？')) return;
  try { INFO.templates = (await api('drop', {name:n})).templates; home(); toast('模板已删除'); } catch (e) { toast(e.message, 4500); }
}
$('sOpen').onclick = () => $('file').click();
$('file').onchange = safe(async e => {
  const f = e.target.files[0]; e.target.value = ''; if (!f) return; let j; try { j = JSON.parse(await f.text()); } catch { throw new Error('这不是有效的 JSON 文件'); }
  if (j.strokes) { const r = await api('recognize', {ink:j}); return open(r.part, {src:{shapes:r.shapes}}); }
  await api('build', {part:j}); open(j);
});
for (const s of document.querySelectorAll('.kinds')) s.replaceChildren(...Object.entries({auto:'自动判断', ...FAM}).map(([v, t]) => h('option', {value:v}, t)));
document.addEventListener('keydown', e => {
  if (!P || document.body.classList.contains('home') || document.querySelector('dialog[open]') || /INPUT|SELECT|TEXTAREA/.test(e.target.tagName)) return;
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'z') { e.preventDefault(); e.shiftKey ? $('redo').click() : $('undo').click(); }
  else if ((e.key === 'Delete' || e.key === 'Backspace') && sel !== 'body' && !pend) { e.preventDefault(); remove(sel); }
});

// ---------- 草图 ----------
const sk = $('sk'), sg = sk.getContext('2d'); let strokes = [], tool = 'free', curS = null;
const flatUp = (pts, H) => pts.flatMap(([x, y]) => [+(x).toFixed(1), +(H - y).toFixed(1)]);
const at_ = (c, e) => { const r = c.getBoundingClientRect(); return [(e.clientX - r.left) / r.width * c.width, (e.clientY - r.top) / r.height * c.height]; };
function setTool(t) { endLine(); tool = t; for (const b of $('tools').children) b.classList.toggle('on', b.dataset.t === t); }
for (const b of $('tools').children) b.onclick = () => setTool(b.dataset.t);
const KO = {auto:'单条折线当支架，其余多数当板件。', plate:'画出外圈和里面的孔。', turned:'只画侧面外形轮廓。', bracket:'画一条折线表示侧面走向。'};
$('skKind').onchange = () => { $('skHint').textContent = KO[$('skKind').value]; if ($('skKind').value === 'bracket' && !strokes.length) setTool('line'); };
$('sDraw').onclick = () => { setTool(tool); $('skHint').textContent = KO[$('skKind').value]; $('skMsg').hidden = true; $('dDraw').showModal(); drawSk(); };
const cpts = (c, r, a = 0, b = Math.PI * 2, n = 48) => Array.from({length:n + (b - a < 6.28 ? 1 : 0)}, (_, i) => { const t = a + (b - a) * i / n; return [c[0] + r * Math.cos(t), c[1] + r * Math.sin(t)]; });
function shapeOf(t, a, b) {
  const dx = b[0] - a[0], dy = b[1] - a[1];
  if (t === 'rect') return [[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]];
  if (t === 'circle') return cpts(a, Math.hypot(dx, dy), 0, Math.PI * 2, 64);
  const l = Math.max(Math.abs(dx), Math.abs(dy)), w = Math.min(Math.abs(dx), Math.abs(dy)) || 1, c = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2], o = (l - w) / 2;
  const s = [...cpts([o, 0], w / 2, -Math.PI / 2, Math.PI / 2, 16), ...cpts([-o, 0], w / 2, Math.PI / 2, Math.PI * 1.5, 16)];
  return s.map(([x, y]) => Math.abs(dx) >= Math.abs(dy) ? [c[0] + x, c[1] + y] : [c[0] + y, c[1] + x]);
}
function drawSk(grid = true) {
  sg.fillStyle = '#fff'; sg.fillRect(0, 0, sk.width, sk.height);
  if (grid) { sg.strokeStyle = '#eeeae6'; sg.lineWidth = 1; sg.beginPath(); for (let x = 50; x < 1000; x += 50) { sg.moveTo(x, 0); sg.lineTo(x, 700); } for (let y = 50; y < 700; y += 50) { sg.moveTo(0, y); sg.lineTo(1000, y); } sg.stroke(); }
  sg.strokeStyle = '#292524'; sg.lineWidth = 3; sg.lineJoin = sg.lineCap = 'round';
  for (const s of [...strokes, ...(grid && curS ? [curS] : [])]) { sg.beginPath(); (s.hover ? [...s.p, s.hover] : s.p).forEach(q => sg.lineTo(...q)); if (s.closed) sg.closePath(); sg.stroke(); if (s === curS && s.t === 'line') { sg.beginPath(); sg.arc(...s.p[0], 7, 0, 7); sg.stroke(); } }
  if (grid && !strokes.length && !curS) { sg.fillStyle = '#a8a29e'; sg.font = '22px sans-serif'; sg.textAlign = 'center'; sg.fillText('在这里画出零件', 500, 350); }
  $('endLine').hidden = !(curS && curS.t === 'line'); $('sUndo').disabled = $('sClear').disabled = !strokes.length && !curS; $('skGo').disabled = !strokes.length && !(curS && curS.p.length > 1);
}
function endLine() { if (curS && curS.t === 'line') { const p = curS.p.filter((q, i, a) => !i || Math.hypot(q[0] - a[i - 1][0], q[1] - a[i - 1][1]) > 4); if (p.length > 1) strokes.push({t:'line', p, closed:false}); curS = null; drawSk(); } }
function snapL(q) { const a = curS.p[curS.p.length - 1], dx = q[0] - a[0], dy = q[1] - a[1]; return Math.abs(dy) < Math.abs(dx) * .12 ? [q[0], a[1]] : Math.abs(dx) < Math.abs(dy) * .12 ? [a[0], q[1]] : q; }
sk.onpointerdown = e => {
  const q = at_(sk, e); $('skMsg').hidden = true;
  if (tool === 'line') {
    if (!curS) curS = {t:'line', p:[q]};
    else if (curS.p.length >= 3 && Math.hypot(q[0] - curS.p[0][0], q[1] - curS.p[0][1]) < 16) { strokes.push({t:'line', p:curS.p, closed:true}); curS = null; }
    else curS.p.push(snapL(q));
    return drawSk();
  }
  sk.setPointerCapture(e.pointerId); curS = {t:tool, a:q, p:[q], closed:tool !== 'free'};
};
sk.onpointermove = e => {
  if (!curS) return; const q = at_(sk, e);
  if (curS.t === 'line') curS.hover = snapL(q); else if (curS.t === 'free') { const l = curS.p[curS.p.length - 1]; if (Math.hypot(q[0] - l[0], q[1] - l[1]) > 2) curS.p.push(q); } else { curS.b = q; curS.p = shapeOf(curS.t, curS.a, q); }
  drawSk();
};
sk.onpointerup = sk.onpointercancel = () => { if (!curS || curS.t === 'line') return; const b = box(curS.p.flat()); if (curS.p.length > 1 && Math.hypot(b[2] - b[0], b[3] - b[1]) > 10 && (curS.t === 'free' || (b[2] - b[0] > 4 && b[3] - b[1] > 4))) strokes.push(curS); curS = null; drawSk(); };
sk.ondblclick = endLine; $('endLine').onclick = endLine; $('dDraw').addEventListener('keydown', e => { if (e.key === 'Enter' && curS) { e.preventDefault(); endLine(); } });
$('sUndo').onclick = () => { if (curS && curS.t === 'line') { curS.p.pop(); if (!curS.p.length) curS = null; } else strokes.pop(); drawSk(); };
$('sClear').onclick = () => { strokes = []; curS = null; drawSk(); };
$('skGo').onclick = async () => {
  endLine(); const body = {kind:$('skKind').value, free:strokes.filter(s => s.t === 'free').map(s => flatUp(s.p, 700)), exact:strokes.filter(s => s.t !== 'free').map(s => ({pts:flatUp(s.p, 700), closed:s.closed}))};
  try { const r = await api('recognize', body); drawSk(false); const img = copy(sk); $('dDraw').close(); strokes = []; await open(r.part, {src:{shapes:r.shapes, img}}); }
  catch (e) { $('skMsg').textContent = e.message; $('skMsg').hidden = false; }
};
function copy(c) { const o = document.createElement('canvas'); o.width = c.width; o.height = c.height; o.getContext('2d').drawImage(c, 0, 0); return o; }

// ---------- 照片 ----------
const pc = $('ph'), pg = pc.getContext('2d'); let ph = null;
const wait = t => { $('phWait').hidden = !t; $('phWait').lastElementChild.textContent = t || ''; };
const pmsg = (t, bad) => { $('phMsg').hidden = !t; $('phMsg').textContent = t || ''; $('phMsg').classList.toggle('err', !!bad); };
$('sPhoto').onclick = () => $('dPhoto').showModal();
$('pick').onclick = $('again').onclick = () => $('pic').click();
$('pic').onchange = e => { const f = e.target.files[0]; e.target.value = ''; if (f) loadPic(f); };
$('drop').ondragover = e => { e.preventDefault(); $('drop').classList.add('over'); }; $('drop').ondragleave = () => $('drop').classList.remove('over');
$('drop').ondrop = e => { e.preventDefault(); $('drop').classList.remove('over'); const f = e.dataTransfer.files[0]; if (f) loadPic(f); };
document.addEventListener('paste', e => { if (!$('dPhoto').open) return; const f = [...e.clipboardData.files].find(f => f.type.startsWith('image')); if (f) loadPic(f); });
async function loadPic(f) {
  let im; try { im = await createImageBitmap(f); } catch { return toast('读不了这张图片，请换成 JPG 或 PNG'); }
  const k = Math.min(1, 1600 / Math.max(im.width, im.height)), c = document.createElement('canvas'); c.width = pc.width = Math.round(im.width * k); c.height = pc.height = Math.round(im.height * k);
  const g = c.getContext('2d'); g.fillStyle = '#fff'; g.fillRect(0, 0, c.width, c.height); g.drawImage(im, 0, 0, c.width, c.height);
  const d = g.getImageData(0, 0, c.width, c.height).data, rgb = new Uint8Array(c.width * c.height * 3); for (let i = 0, j = 0; i < d.length; i += 4, j += 3) { rgb[j] = d[i]; rgb[j + 1] = d[i + 1]; rgb[j + 2] = d[i + 2]; }
  ph = {img:c, rgb:b64(rgb), w:c.width, h:c.height, q:[], t:'look'}; $('phKind').value = 'auto'; $('drop').hidden = true; $('phWork').hidden = false; ptool('look');
  pc.width = c.width; drawPh(); await cut();
}
async function cut() {
  const me = ph; wait('正在找出零件…'); pmsg(''); $('phGo').disabled = true;
  try {
    const r = await api('cut', {w:me.w, h:me.h, rgb:me.rgb, mode:$('cutMode').value}); if (me !== ph) return;
    Object.assign(me, {id:r.id, lab:unb64(r.mask), note:r.note + (r.subjects > 1 ? '找到多个物体，在“查看”下点击要做的那个。' : '')}); choose_(1); await retrace();
  } catch (e) { pmsg(e.message, true); } finally { wait(); }
}
$('cutMode').onchange = () => ph && cut();
function choose_(n) { ph.mask = ph.lab.map(v => v === n ? 1 : 0); }
async function retrace() {
  const me = ph, my = me.seq = (me.seq || 0) + 1; tint(); drawPh(); $('phGo').disabled = true;
  try { const r = await api('trace', {id:me.id, mask:b64(me.mask), sens:+$('sens').value}); if (me !== ph || my !== me.seq) return; me.sh = r.shapes; $('phKind').options[0].textContent = `自动判断（像${FAM[r.guess]}）`; pmsg(me.note); $('phGo').disabled = false; }
  catch (e) { me.sh = null; pmsg(e.message, true); }
  drawPh();
}
$('sens').onchange = () => ph && ph.id && retrace();
function tint() {
  const c = ph.ov || (ph.ov = document.createElement('canvas')); c.width = ph.w; c.height = ph.h; const g = c.getContext('2d'), d = g.createImageData(ph.w, ph.h), u = new Uint32Array(d.data.buffer);
  const v = new Uint32Array(new Uint8Array([20, 20, 30, 150]).buffer)[0]; for (let i = 0; i < u.length; i++) u[i] = ph.mask[i] ? 0 : v; g.putImageData(d, 0, 0);
}
function ptool(t) { if (!ph) return; ph.t = t; for (const b of $('ptools').children) b.classList.toggle('on', b.dataset.t === t); $('quadBox').hidden = t !== 'quad' && !ph.q.length; qhint(); drawPh(); }
for (const b of $('ptools').children) b.onclick = () => ptool(b.dataset.t);
function qhint() { $('qHint').textContent = ph.q.length < 4 ? `依次点参照物的四个角（${ph.q.length}/4），参照物要和零件在同一平面。` : '可以拖动角点微调。校正只对和参照物同一平面的部分准确。'; }
$('ref').onchange = () => { const v = $('ref').value; if (v) [$('qw').value, $('qh').value] = v.split(','); };
$('qw').oninput = $('qh').oninput = () => $('ref').value = ''; $('qClear').onclick = () => { ph.q = []; ptool('look'); };
function drawPh() {
  if (!ph) return; const s = Math.max(ph.w, ph.h) / 600; pg.drawImage(ph.img, 0, 0); if (!ph.mask) return;
  if (ph.t !== 'quad') pg.drawImage(ph.ov, 0, 0);
  if (ph.sh && !ph.painting) { pg.lineWidth = 1.6 * s; pg.strokeStyle = '#22d3ee'; path(pg, ph.sh.outer, (x, y) => [x, ph.h - y]); pg.stroke(); pg.strokeStyle = '#facc15'; for (const r of ph.sh.holes) { path(pg, r, (x, y) => [x, ph.h - y]); pg.stroke(); } }
  if (ph.q.length) { const c = ph.q.reduce((a, q) => [a[0] + q[0] / ph.q.length, a[1] + q[1] / ph.q.length], [0, 0]), o = [...ph.q].sort((a, b) => Math.atan2(a[1] - c[1], a[0] - c[0]) - Math.atan2(b[1] - c[1], b[0] - c[0]));
    pg.lineWidth = 2 * s; pg.strokeStyle = '#ec4899'; path(pg, o.flat(), (x, y) => [x, y]); pg.stroke(); pg.strokeStyle = '#fff'; for (const q of ph.q) { pg.beginPath(); pg.arc(...q, 6 * s, 0, 7); pg.stroke(); } }
}
function dab(a, b, v) {
  const r = +$('brush').value / 2 * Math.max(ph.w, ph.h) / 1000, n = Math.ceil(Math.hypot(b[0] - a[0], b[1] - a[1]) / (r / 2)) || 1;
  for (let i = 0; i <= n; i++) { const x = a[0] + (b[0] - a[0]) * i / n, y = a[1] + (b[1] - a[1]) * i / n;
    for (let j = Math.max(0, Math.floor(y - r)); j < Math.min(ph.h, y + r); j++) for (let k = Math.max(0, Math.floor(x - r)); k < Math.min(ph.w, x + r); k++) if ((k - x) ** 2 + (j - y) ** 2 <= r * r) ph.mask[j * ph.w + k] = v; }
  tint(); drawPh();
}
pc.onpointerdown = e => {
  if (!ph || !ph.mask) return; const q = at_(pc, e); pc.setPointerCapture(e.pointerId);
  if (ph.t === 'look') { const l = ph.lab[Math.floor(q[1]) * ph.w + Math.floor(q[0])]; if (l && !ph.mask[Math.floor(q[1]) * ph.w + Math.floor(q[0])]) { choose_(l); retrace(); } }
  else if (ph.t === 'quad') { const s = Math.max(ph.w, ph.h) / 600; let i = ph.q.findIndex(a => Math.hypot(a[0] - q[0], a[1] - q[1]) < 14 * s); if (i < 0 && ph.q.length < 4) i = ph.q.push(q) - 1; ph.qi = i; qhint(); drawPh(); }
  else { ph.painting = q; dab(q, q, ph.t === 'keep' ? 1 : 0); }
};
pc.onpointermove = e => { if (!ph) return; const q = at_(pc, e); if (ph.painting) { dab(ph.painting, q, ph.t === 'keep' ? 1 : 0); ph.painting = q; } else if (ph.qi >= 0 && ph.t === 'quad') { ph.q[ph.qi] = q; drawPh(); } };
pc.onpointerup = pc.onpointercancel = () => { if (!ph) return; ph.qi = -1; if (ph.painting) { ph.painting = null; retrace(); } };
$('phGo').onclick = async () => {
  const body = {shapes:ph.sh, kind:$('phKind').value};
  if (ph.q.length) { if (ph.q.length < 4) return pmsg('参照物还没点满四个角', true); Object.assign(body, {quad:flatUp(ph.q, ph.h), qw:+$('qw').value, qh:+$('qh').value}); }
  try { const r = await api('recognize', body); $('dPhoto').close(); await open(r.part, {src:{shapes:r.shapes, img:ph.img, id:ph.id}}); } catch (e) { pmsg(e.message, true); }
};

init(); resetCam();
(async () => {
  try { INFO = await api('info'); } catch (e) { toast(e.message); }
  if (!INFO.model.ready) { $('ask').placeholder = '连上本地模型后，可以在这里一句话修改'; $('ask').disabled = $('askGo').disabled = true; }
  if (STANDALONE) return bootViews();
  home(); let last; try { last = JSON.parse(localStorage.getItem('inkforge.part')); } catch {}
  if (last && last.body) { await open(last); if (err) { P = null; document.body.classList.add('home'); home(); } else { const img = await loadSrc(); if (img && P && P.view) { src = {img}; $('ov').checked = true; refresh(); } } }
})();
