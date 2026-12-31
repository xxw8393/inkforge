
// ---------- 六面照片 ----------
const STANDALONE = location.pathname === '/views';
const VIEWS = {front:'前面', back:'后面', left:'左面', right:'右面', top:'上面', bottom:'底面'};
const VHINT = {front:'正对你定下的前面', back:'绕到零件背后正对着拍', left:'面对前面时，走到零件左侧拍', right:'面对前面时，走到零件右侧拍', top:'从正上方往下拍，前面朝下', bottom:'零件左右翻过来拍，前面仍朝下'};
// 正对这一面拍时，照片上、右、下、左挨着哪一面
const VEDGE = {front:['上', '右', '底', '左'], back:['上', '左', '底', '右'], left:['上', '前', '底', '后'], right:['上', '后', '底', '前'], top:['后', '右', '前', '左'], bottom:['后', '左', '前', '右']};
const VAX = {top:2, bottom:2, front:1, back:1, left:0, right:0};
const VH = {look:'点一下黄圈（通孔）或紫圈（盲孔）可以去掉或恢复。', coin:'点在硬币中间，程序会找出它的边。', ring:'从硬币一边拖到对面一边，画出它的直径。', part:'点一下要当成零件的物体。'};
let VS = {}, vCur = null, vTool = 'look', vTarget = null, vDrag = null, vQueue = Promise.resolve(), vSaveT = 0;
function vState() {
  const faces = {};
  for (const [k, v] of Object.entries(VS)) if (v.id) faces[k] = {id:v.id, name:v.name, w:v.w, h:v.h, sens:v.sens, mode:v.mode, pin:v.pin, off:[...v.off], turn:v.turn, auto:v.auto, coin:v.coin, coins:v.coins, sh:v.sh, marks:v.marks, held:!!v.held};
  return {mm:vMm(), kind:$('vKind').value, marks:$('vMarks').checked, faces};
}
function vSaveSoon() { clearTimeout(vSaveT); vSaveT = setTimeout(() => api('views', {op:'save', state:vState()}).catch(() => {}), 200); }
async function canvasOf(id) {
  const r = await fetch('/api/part/shot.png?id=' + encodeURIComponent(id)); if (!r.ok) throw new Error('照片已过期，请重新选择');
  const im = await createImageBitmap(await r.blob()), c = document.createElement('canvas');
  c.width = im.width; c.height = im.height; c.getContext('2d').drawImage(im, 0, 0); im.close(); return c;
}
async function vRestore() {
  try {
    const r = await api('views', {op:'load'}); const st = r.state; if (!st || !st.faces) return;
    if (st.mm) $('vMm').value = st.mm; if (st.kind) $('vKind').value = st.kind; if (st.marks === false) $('vMarks').checked = false;
    for (const [k, f] of Object.entries(st.faces)) {
      try {
        const img = await canvasOf(f.id);
        VS[k] = {name:f.name || k, busy:false, off:new Set(f.off || []), turn:f.turn || null, auto:f.auto || null, sens:f.sens ?? 0.6, mode:f.mode || 'auto', pin:f.pin || {}, id:f.id, img, w:img.width, h:img.height, sh:f.sh, marks:f.marks || [], coin:f.coin, coins:f.coins || [], held:!!f.held};
        if (!VS[k].sh) await vLook(VS[k]);
      } catch (e) { delete VS[k]; }
    }
  } catch {}
}
const vc = $('vc'), vg = vc.getContext('2d');
const vMsg = (t, bad) => { $('vMsg').hidden = !t; $('vMsg').textContent = t || ''; $('vMsg').classList.toggle('err', !!bad); };
const vName = v => Object.keys(VS).find(k => VS[k] === v);
const vMm = () => +$('vMm').value > 0 ? +$('vMm').value : 25;
function openViews() { vCur = null; vPaint(); $('dViews').showModal(); }
const vChoose = to => { vTarget = to; $('vPic').click(); };
$('vPic').onchange = e => { const fs = [...e.target.files]; e.target.value = ''; if (fs.length) vLoad(fs, vTarget); };
function vDrop(el, to) {
  el.ondragover = e => { e.preventDefault(); e.stopPropagation(); el.classList.add('over'); };
  el.ondragleave = () => el.classList.remove('over');
  el.ondrop = e => { e.preventDefault(); e.stopPropagation(); el.classList.remove('over'); vLoad([...e.dataTransfer.files], to); };
}
$('dViews').ondragover = $('dViews').ondrop = e => e.preventDefault();
$('dViews').addEventListener('cancel', e => { if (!STANDALONE) return; e.preventDefault(); if (vCur) $('vBack').click(); });
document.addEventListener('paste', e => { if (!$('dViews').open) return; const fs = [...e.clipboardData.files].filter(f => f.type.startsWith('image')), k = vCur ? vName(vCur) : vNext(); if (fs.length && k) vLoad(fs, k); });
const vNext = () => Object.keys(VIEWS).find(k => !VS[k]);
function vLoad(fs, to) {
  if (!fs.length || !to) return; vMsg(fs.length > 1 ? `每个格子只放一张，多出的 ${fs.length - 1} 张没有用上` : '');
  vTake(fs[0], to); if (vCur) vCur = VS[to]; vTarget = null; vPaint();
}
// 示意图：零件摆法固定，从一侧斜看，被拍的那一面涂色
function vGuide(k) {
  const back = k === 'back', under = k === 'bottom', lft = k === 'left';
  // 斜二测：正面矩形 (40,60)-(130,120)，纵深朝右上或左上
  const dx = lft ? -34 : 34, dy = under ? 28 : -28, x0 = lft ? 74 : 50, y0 = under ? 22 : 48, w = 96, hh = 62;
  const A = [[x0, y0], [x0 + w, y0], [x0 + w, y0 + hh], [x0, y0 + hh]], Z = A.map(([x, y]) => [x + dx, y + dy]);
  const faces = [[(under ? 'bottom' : 'top'), under ? [A[3], A[2], Z[2], Z[3]] : [A[0], A[1], Z[1], Z[0]]], [lft ? 'left' : 'right', lft ? [A[0], A[3], Z[3], Z[0]] : [A[1], A[2], Z[2], Z[1]]], ['front', A]];
  const pts = q => q.map(p => p.join(',')).join(' '), mid = q => [q.reduce((s, p) => s + p[0], 0) / 4, q.reduce((s, p) => s + p[1], 0) / 4];
  let o = '';
  if (back) { o += `<polygon points="${pts([A[0], Z[0], Z[1], Z[2], A[2], A[3]])}" fill="#e7e5e4" stroke="#a8a29e"/><polygon points="${pts(Z)}" fill="#fdba74" stroke="#c2410c" stroke-width="2" stroke-dasharray="6 4"/><polygon points="${pts(A)}" fill="#ffffff66" stroke="#a8a29e"/><text x="${x0 + w / 2 + dx}" y="${y0 + hh / 2 + dy - 8}" fill="#9a3412" font-weight="700">后</text><text x="${x0 + 18}" y="${y0 + hh - 10}" fill="#78716c" font-size="12">前</text>`; }
  else for (const [n, q] of faces) { const on = n === k, [cx, cy] = mid(q); o += `<polygon points="${pts(q)}" fill="${on ? '#fb923c' : n === 'front' ? '#fff' : n === 'top' || n === 'bottom' ? '#f5f5f4' : '#e7e5e4'}" stroke="${on ? '#c2410c' : '#a8a29e'}" stroke-width="${on ? 2 : 1.2}" stroke-linejoin="round"/><text x="${cx}" y="${cy + 5}" fill="${on ? '#7c2d12' : '#8a837d'}" font-weight="${on ? 700 : 400}">${VIEWS[n][0]}</text>`; }
  const e = document.createElement('div'); e.innerHTML = `<svg viewBox="0 0 220 132" font-size="15" text-anchor="middle" aria-hidden="true">${o}</svg>`; return e.firstChild;
}
function vTake(f, k) {
  const v = {name:f.name, busy:true, off:new Set(), turn:null, auto:null, sens:0.6, mode:'auto', pin:{}};
  VS[k] = v;
  vQueue = vQueue.then(async () => {
    try {
      let im; try { im = await createImageBitmap(f); } catch { throw new Error('读不了图片，换成 JPG 或 PNG'); }
      const s = Math.min(1, 1200 / Math.max(im.width, im.height)), c = document.createElement('canvas'); c.width = Math.round(im.width * s); c.height = Math.round(im.height * s);
      const g = c.getContext('2d', {willReadFrequently:true}); g.fillStyle = '#fff'; g.fillRect(0, 0, c.width, c.height); g.drawImage(im, 0, 0, c.width, c.height); im.close();
      Object.assign(v, {img:c, w:c.width, h:c.height}); await vCut(v); await vLook(v);
    } catch (e) { v.error = e.message; }
    v.busy = false; vPaint();
  });
}
async function vCut(v) {
  const d = v.img.getContext('2d').getImageData(0, 0, v.w, v.h).data, rgb = new Uint8Array(v.w * v.h * 3); for (let i = 0, j = 0; i < d.length; i += 4, j += 3) { rgb[j] = d[i]; rgb[j + 1] = d[i + 1]; rgb[j + 2] = d[i + 2]; }
  v.id = (await api('cut', {w:v.w, h:v.h, rgb:b64(rgb), mode:v.mode, views:true})).id;
}
async function vLook(v, more = {}) {
  const body = () => ({id:v.id, sens:v.sens, ...v.pin, ...more}); let r;
  try { r = await api('look', body()); } catch (e) { if (e.code !== 410) throw e; await vCut(v); r = await api('look', body()); }
  if (r.shapes && (!v.sh || v.sh.outer.length !== r.shapes.outer.length || v.sh.holes.length !== r.shapes.holes.length || v.marks.length !== r.marks.length)) v.off.clear();
  Object.assign(v, {sh:r.shapes, marks:r.marks, coin:r.coin, coins:r.coins, error:null});
  delete v.pin.at; Object.assign(v.pin, more); delete v.pin.at; v.pin.coin = r.coin || 'off';
}
async function vAgain(v, more, recut) {
  v.busy = true; vMsg(''); vPaint();
  try { if (recut) await vCut(v); await vLook(v, more); return true; } catch (e) { if (!v.sh) v.error = e.message; vMsg(e.message, true); return false; } finally { v.busy = false; vPaint(); }
}
function vPayload() {
  return Object.entries(VS).filter(([, v]) => v.sh).map(([name, v]) => ({name, shapes:{outer:v.sh.outer, holes:v.sh.holes.filter((_, i) => !v.off.has('h' + i))},
    marks:$('vMarks').checked ? v.marks.filter((_, i) => !v.off.has('m' + i)) : [], ...(v.coin ? {k:vMm() / v.coin[2]} : {}), ...(v.turn || {})}));
}
let vTry = 0;
async function vCheck() {
  const my = ++vTry, views = vPayload(); $('vGo').disabled = true; $('vKind').options[0].textContent = '自动判断';
  if (Object.values(VS).some(v => v.busy)) return;
  $('vGo').textContent = views.length === 6 || views.length < 2 ? '合成零件' : `只用这 ${views.length} 张合成`;
  if (new Set(views.map(v => VAX[v.name])).size < 2) { if (Object.keys(VS).length) vMsg('再传一个方向的照片。例如前面加左面或上面。'); return; }
  try {
    const r = await api('fuse', {views, kind:$('vKind').value}); if (my !== vTry) return;
    if ($('vKind').value === 'auto') $('vKind').options[0].textContent = `自动判断（像${FAM[r.part.body.kind]}）`;
    let moved = false; for (const [k, t] of Object.entries(r.turns)) { const v = VS[k]; if (v && !v.turn && JSON.stringify(v.auto) !== JSON.stringify(t)) { v.auto = t; moved = true; } }
    const miss = Object.keys(VIEWS).filter(k => !r.turns[k]).map(k => VIEWS[k]);
    vMsg([miss.length ? `还没传${miss.join('、')}，现在合成会估算看不到的部分。` : '', ...r.notes].filter(Boolean).join('\n')); $('vGo').disabled = false; if (moved) vPaint(true);
  } catch (e) { if (my === vTry) { $('vGo').disabled = true; vMsg(e.message, true); } }
}
const vTurn = v => v.turn || v.auto || {q:0, flip:false};
// 在画布上按摆正后的方向画
function vXform(g, v, W, H) {
  const {q, flip} = vTurn(v), sw = q % 2 ? v.h : v.w, sh = q % 2 ? v.w : v.h, k = Math.min(W / sw, H / sh);
  g.translate(W / 2, H / 2); g.scale(k, k); g.rotate(-q * Math.PI / 2); if (flip) g.scale(-1, 1); g.translate(-v.w / 2, -v.h / 2); return k;
}
function vDraw(c, v, full) {
  const {q} = vTurn(v); if (full) { vc.width = q % 2 ? v.h : v.w; vc.height = q % 2 ? v.w : v.h; }
  const g = c.getContext('2d'); g.setTransform(1, 0, 0, 1, 0, 0); g.clearRect(0, 0, c.width, c.height); if (!v.img) return;
  vXform(g, v, c.width, c.height); g.drawImage(v.img, 0, 0);
  const s = Math.max(v.w, v.h) / (full ? 600 : 220), F = (x, y) => [x, v.h - y], ring = (x, y, r, col) => { g.beginPath(); g.arc(x, y, r, 0, 7); g.strokeStyle = col; g.stroke(); };
  g.lineWidth = (full ? 1.8 : 2.2) * s;
  if (v.sh) {
    path(g, v.sh.outer, F); g.strokeStyle = '#22d3ee'; g.stroke();
    if (full) for (const [key, r, col] of vHoles(v)) { const off = v.off.has(key); path(g, r, F); g.setLineDash(off ? [4 * s, 4 * s] : []); g.strokeStyle = off ? '#fff9' : col; g.stroke(); }
    g.setLineDash([]);
  }
  if (full && !v.coin) { g.setLineDash([5 * s, 4 * s]); for (const d of v.coins || []) ring(d[0], d[1], d[2] / 2, '#f9a8d4'); g.setLineDash([]); }
  const d = vDrag && vDrag.c || v.coin; if (d) ring(d[0], d[1], d[2] / 2, '#ec4899');
}
const vHoles = v => [...v.sh.holes.map((r, i) => ['h' + i, r, '#facc15']), ...($('vMarks').checked ? v.marks.map((m, i) => ['m' + i, m.ring, '#c084fc']) : [])];
function vSize(v) { const b = box(v.sh.outer), k = vMm() / v.coin[2], d = [(b[2] - b[0]) * k, (b[3] - b[1]) * k]; if (vTurn(v).q % 2) d.reverse(); return d.map(x => fx(x, 1)).join('×') + ' mm'; }
function vPaint(quiet) {
  const cnt = Object.keys(VS).length; $('vCount').textContent = `已上传 ${cnt}/6`; $('vReset').disabled = !cnt; $('vIntro').hidden = !!vCur;
  if (vCur && !vName(vCur)) vCur = null;
  $('vGrid').hidden = !!vCur; $('vOne').hidden = $('vEdit').hidden = !vCur;
  if (vCur) {
    const v = vCur; [...$('vOne').querySelectorAll('.edge')].forEach((e, i) => e.textContent = '接' + VEDGE[vName(v)][i] + '面'); $('vMove').value = vName(v); $('vDia').value = v.coin ? fx(v.coin[2], 1) : ''; $('vDia').disabled = $('vNoCoin').disabled = !v.coin || v.busy; $('vSens').value = v.sens;
    $('vAuto').hidden = !v.turn; $('vSens').disabled = $('vCut').disabled = v.busy || !v.img; $('vCut').textContent = v.mode === 'auto' ? '改按背景色抠' : '改用智能抠图';
    for (const b of $('vTools').children) { b.classList.toggle('on', b.dataset.t === vTool); b.disabled = !v.sh || v.busy; }
    $('vHint').textContent = v.busy ? '正在识别…' : v.error || VH[vTool] + (v.sh && v.coin ? ' 量得 ' + vSize(v) + '。' : v.sh ? ' 这张没有参照，比例会从其他照片推算。' : '');
    vDraw(vc, v, true);
  } else $('vGrid').replaceChildren(...Object.entries(VIEWS).map(([k, t], i) => {
    const v = VS[k], a = {class:'slot' + (v ? ' full' : k === vNext() ? ' next' : ''), 'data-v':k};
    let e;
    if (!v) e = btn([h('strong', {}, `${i + 1}. ${t}`), vGuide(k), h('small', {}, VHINT[k]), h('em', {}, '上传' + t + '照片')], () => vChoose(k), a);
    else { const cv_ = h('canvas', {width:360, height:270}); vDraw(cv_, v);
      const [st, warn] = v.busy ? ['识别中…'] : !v.sh ? [v.error, 1] : v.coin ? [vSize(v)] : ['没找到硬币', 1];
      e = btn([cv_, h('b', {}, t + ' · 点击调整'), h('i', {class:warn ? 'warn' : ''}, st)], () => { vCur = v; vTool = v.sh && !v.coin ? 'coin' : 'look'; vPaint(true); }, {...a, title:v.name, 'aria-label':t + ' ' + st}); }
    vDrop(e, k); return e;
  }));
  if (!quiet) vCheck();
  vSaveSoon();
}
$('vMove').append(...Object.entries(VIEWS).map(([k, t]) => h('option', {value:k}, t)));
$('vMove').onchange = e => { const a = vName(vCur), b = e.target.value, o = VS[b]; VS[b] = vCur; if (o) VS[a] = o; else delete VS[a]; for (const v of [vCur, o]) if (v) v.turn = v.auto = null; vPaint(); };
$('vBack').onclick = () => { vCur = null; vPaint(true); };
for (const b of $('vTools').children) b.onclick = () => { vTool = b.dataset.t; vPaint(true); };
const vSet = f => { const t = {...vTurn(vCur)}; f(t); vCur.turn = {q:(t.q + 4) % 4, flip:t.flip}; vPaint(); };
$('vRot').onclick = () => vSet(t => t.q++);
// 镜像发生在旋转之前，换算成屏幕上的左右翻转
$('vFlip').onclick = () => vSet(t => { t.flip = !t.flip; t.q = 4 - t.q; });
$('vAuto').onclick = () => { vCur.turn = vCur.auto = null; vPaint(); };
$('vNoCoin').onclick = () => vAgain(vCur, {coin:'off'});
$('vDia').onchange = e => { const d = +e.target.value; if (d > 3) { vCur.coin = [vCur.coin[0], vCur.coin[1], d]; vCur.pin.coin = vCur.coin; } vPaint(); };
$('vSens').onchange = e => { vCur.sens = +e.target.value; vAgain(vCur); };
$('vCut').onclick = () => { vCur.mode = vCur.mode === 'auto' ? 'plain' : 'auto'; delete vCur.pin.pick; if (!vCur.held) vCur.pin = {}; vAgain(vCur, {}, true); };
$('vSwap').onclick = () => vChoose(vName(vCur));
$('vDel').onclick = () => { delete VS[vName(vCur)]; vCur = null; vMsg(''); vPaint(); };
$('vReset').onclick = () => { VS = {}; vCur = null; vMsg(''); api('views', {op:'clear'}).catch(() => {}); vPaint(); };
$('vRef').onchange = () => { if ($('vRef').value) $('vMm').value = $('vRef').value; else $('vMm').focus(); vPaint(); };
$('vMm').onchange = () => { $('vRef').value = [...$('vRef').options].some(o => o.value === $('vMm').value) ? $('vMm').value : ''; vPaint(); };
$('vKind').onchange = $('vMarks').onchange = () => vPaint();
function vAt(e) { const m = vg.getTransform().inverse(), q = m.transformPoint(new DOMPoint(...at_(vc, e))); return [q.x, q.y]; }
vc.onpointerdown = async e => {
  const v = vCur; if (!v || !v.sh || v.busy) return; const q = vAt(e);
  if (vTool === 'ring') { vc.setPointerCapture(e.pointerId); vDrag = {a:q}; }
  else if (vTool === 'coin') { if (await vAgain(v, {at:q, coin:null})) { v.held = true; vTool = 'look'; vPaint(true); } }
  else if (vTool === 'part') { if (await vAgain(v, {pick:q})) { vTool = 'look'; vPaint(true); } }
  else {
    const area = r => { const b = box(r); return (b[2] - b[0]) * (b[3] - b[1]); };
    const hit_ = vHoles(v).filter(([, r]) => { const b = box(r), p = Math.max(v.w, v.h) / 120, x = q[0], y = v.h - q[1]; return x > b[0] - p && x < b[2] + p && y > b[1] - p && y < b[3] + p; }).sort((a, b) => area(a[1]) - area(b[1]))[0];
    if (hit_) { v.off.has(hit_[0]) ? v.off.delete(hit_[0]) : v.off.add(hit_[0]); vPaint(); }
  }
};
vc.onpointermove = e => { if (!vDrag) return; const q = vAt(e), a = vDrag.a; vDrag.c = [(a[0] + q[0]) / 2, (a[1] + q[1]) / 2, Math.hypot(a[0] - q[0], a[1] - q[1])]; vDraw(vc, vCur, true); };
vc.onpointerup = vc.onpointercancel = async () => {
  const d = vDrag && vDrag.c; vDrag = null; if (!vCur) return;
  if (d && d[2] > 8) { vTool = 'look'; vCur.held = true; await vAgain(vCur, {coin:d}); } else vPaint(true);
};
$('vGo').onclick = async () => {
  const views = vPayload(); $('vGo').disabled = true;
  try {
    const r = await api('fuse', {views, kind:$('vKind').value});
    for (const [k, t] of Object.entries(r.turns)) if (!VS[k].turn) VS[k].auto = t;
    $('dViews').close(); $('vGo').disabled = false;
    await open(r.part, {src:{views:views.map(v => ({...v, ...r.turns[v.name]})), notes:r.notes, shots:Object.entries(VS).filter(([, v]) => v.sh).map(([k, v]) => [k, {...v}])}});
  } catch (e) { vMsg(e.message, true); $('vGo').disabled = false; }
};
// 给模型看的拼图
function sheet() {
  const L = src.shots, n = L.length > 4 ? 3 : 2, T = 340, c = h('canvas', {width:T * n, height:T * Math.ceil(L.length / n)}), g = c.getContext('2d');
  g.fillStyle = '#fff'; g.fillRect(0, 0, c.width, c.height); g.font = 'bold 20px sans-serif'; g.textAlign = 'center';
  L.forEach(([k, v], i) => {
    const b = box(v.sh.outer), pad = Math.max(b[2] - b[0], b[3] - b[1]) * .1, cr = h('canvas', {width:b[2] - b[0] + 2 * pad, height:b[3] - b[1] + 2 * pad});
    cr.getContext('2d').drawImage(v.img, pad - b[0], pad - (v.h - b[3]));
    const x = (i % n) * T, y = Math.floor(i / n) * T; g.save(); g.translate(x + 6, y + 34); vXform(g, {...v, w:cr.width, h:cr.height}, T - 12, T - 40); g.drawImage(cr, 0, 0); g.restore();
    g.fillStyle = '#000'; g.fillText(`${VIEWS[k]} ${k}`, x + T / 2, y + 24);
  });
  return c.toDataURL('image/jpeg', .85);
}
if (STANDALONE) { document.body.classList.add('views'); document.title = '六面照片建模 · InkForge'; document.querySelector('h1').textContent = '六面建模'; $('dViews').addEventListener('close', () => { if (!P) openViews(); }); $('bNew').textContent = '照片'; $('bNew').onclick = () => { dropPend(); openViews(); }; }
async function bootViews() { await vRestore(); openViews(); }
