//! canvas: 生成自包含 HTML 画布（v0.4）。
//!
//! 两层定位，别混：
//!  - **输入层**：Pointer Events 采点（t / pressure / tilt / coalesced）→ Ink JSON，
//!    交 `inkforge sketch` 走零模型热路径；Ink 永不变、永远是种子真源。
//!  - **预览后端**：Canvas 2D 的完整能力（贝塞尔、压感变宽、渐变、图案、clip、
//!    composite、shadow、filter、Path2D、文字度量、离屏合成）用于即时预览与创作，
//!    但**每次绘制同步产出结构化 DisplayList IR 指令**，不把像素当交付物。
//!
//! 导出两份：ink.json（热路径）/ display-list.json（渲染后端同源 IR）。
//! 画布负责"画得多好看"，IR 负责"能被撤销、复核、重新执行、不漂移"。

pub const HTML: &str = r#"<!DOCTYPE html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no">
<title>inkforge 画布 v0.4</title>
<style>
*{box-sizing:border-box}body{margin:0;font:13px/1.5 -apple-system,system-ui,"PingFang SC",sans-serif;background:#f8fafc;color:#0f172a}
header{display:flex;flex-wrap:wrap;gap:6px;align-items:center;padding:9px 12px;background:#fff;border-bottom:1px solid #e2e8f0}
h1{font-size:14px;margin:0 10px 0 0;white-space:nowrap}button,select,input[type=range]{border:1px solid #cbd5e1;background:#fff;border-radius:7px;padding:6px 9px;font-size:12px;cursor:pointer}
button.primary{background:#1f2937;color:#fff;border-color:#1f2937}button:hover{border-color:#64748b}
button.on{background:#e0f2fe;border-color:#0284c7;color:#0369a1}
.sep{width:1px;height:22px;background:#e2e8f0;margin:0 3px}label{color:#64748b;font-size:11px;white-space:nowrap}
#status{margin-left:auto;color:#64748b;font-size:11px;white-space:nowrap}
#wrap{padding:12px}canvas{display:block;width:100%;height:68vh;background:#fff;border:1px solid #e2e8f0;border-radius:12px;touch-action:none;cursor:crosshair}
.tip{margin-top:8px;color:#94a3b8;font-size:11px}
</style></head><body>
<header><h1>inkforge · 画布 v0.4</h1>
<div id="tools"></div><div class="sep"></div>
<label>宽<input id="width" type="range" min="1" max="28" value="6" style="width:70px;vertical-align:middle"></label>
<select id="fill"><option value="solid">纯色</option><option value="linear">线性渐变</option><option value="radial">径向渐变</option><option value="pattern">图案</option></select>
<select id="comp"><option value="source-over">正常</option><option value="multiply">正片叠底</option><option value="screen">滤色</option><option value="overlay">叠加</option></select>
<select id="layer"><option value="seed">seed 种子</option><option value="bg">bg 背景</option><option value="main" selected>main 主体</option><option value="annot">annot 标注</option></select>
<div class="sep"></div>
<button id="undo">撤销</button><button id="clear">清空</button>
<button id="demo">能力演示</button>
<button id="exInk" class="primary">导出 Ink</button><button id="exIR" class="primary">导出 IR</button>
<span id="status">就绪</span></header>
<div id="wrap"><canvas id="c"></canvas>
<div class="tip">采点走 Ink 热路径（零模型规整）；预览用 Canvas 2D 全部能力（贝塞尔/压感/渐变/图案/裁剪/合成/阴影/文字）。每次绘制同步产出结构化 IR，像素永不作为交付物。</div></div>
<script>
const c=document.getElementById('c'),ctx=c.getContext('2d'),st=document.getElementById('status');
const ROLE={seed:'Seed',bg:'Background',main:'Foreground',annot:'Annotation'};
const TOOLS=[['pen','压感笔'],['bezier','贝塞尔'],['rect','矩形'],['ellipse','椭圆'],['poly','多边形'],['text','文字'],['region','区域']];
let tool='pen',strokes=[],items=[],cur=null,sid=0,iid=0;
// 单一逻辑视口：与 Rust render::skia::fit 同一套等比 letterbox 语义。
const VW=900,VH=560;
function fitParams(){const r=c.getBoundingClientRect();const s=Math.min(r.width/VW,r.height/VH);
 return [s,(r.width-VW*s)/2,(r.height-VH*s)/2]}
function logical(e){const r=c.getBoundingClientRect(),[s,tx,ty]=fitParams();
 return [(e.clientX-r.left-tx)/s,(e.clientY-r.top-ty)/s]}
// ---- 工具条 ----
const tb=document.getElementById('tools');
TOOLS.forEach(([k,n])=>{const b=document.createElement('button');b.textContent=n;b.dataset.k=k;if(k===tool)b.classList.add('on');
 b.onclick=()=>{tool=k;[...tb.children].forEach(x=>x.classList.toggle('on',x.dataset.k===k));st.textContent='工具：'+n};tb.appendChild(b)});
const W=()=>+document.getElementById('width').value, F=()=>document.getElementById('fill').value,
      COMP=()=>document.getElementById('comp').value, LAY=()=>document.getElementById('layer').value;
// ---- 离屏图案：斜纹 / 网点 ----
function makePattern(kind){
 const o=document.createElement('canvas');o.width=o.height=16;const q=o.getContext('2d');
 if(kind==='hatch'){q.strokeStyle='rgba(30,64,90,.22)';q.lineWidth=1.4;for(let i=-16;i<32;i+=5){q.beginPath();q.moveTo(i,0);q.lineTo(i+16,16);q.stroke()}}
 else{q.fillStyle='rgba(30,64,90,.20)';for(let i=2;i<16;i+=6)for(let j=2;j<16;j+=6){q.beginPath();q.arc(i,j,1.1,0,7);q.fill()}}
 return ctx.createPattern(o,'repeat');
}
// ---- Paint：把样式选择解析成 Canvas 与 IR 共用的 paint 描述 ----
function paintOf(x0,y0,x1,y1){
 const kind=F(),p={stroke:'#334155',width:W(),composite:COMP(),shadow:kind==='solid'?0:8,fill:null,gradient:null,pattern:null};
 if(kind==='linear'){p.gradient={type:'linear',from:[x0,y0],to:[x1,y1],stops:[[0,'#8a6a4a'],[.5,'#b98d63'],[1,'#5f4632']]}}
 else if(kind==='radial'){p.gradient={type:'radial',c:[(x0+x1)/2,(y0+y1)/2],r:Math.max(40,Math.hypot(x1-x0,y1-y0)/2),stops:[[0,'#fde68a'],[1,'#b45309']]}}
 else if(kind==='pattern'){p.pattern='hatch'};
 return p;
}
function applyPaint(p,x0,y0,x1,y1){
 ctx.globalCompositeOperation=p.composite;ctx.shadowBlur=p.shadow;ctx.shadowColor='rgba(15,23,42,.28)';
 ctx.lineWidth=p.width;ctx.lineJoin='round';ctx.lineCap='round';ctx.strokeStyle=p.stroke;
 if(p.gradient){const g=p.gradient.type==='linear'?ctx.createLinearGradient(...p.gradient.from,...p.gradient.to)
    :ctx.createRadialGradient(p.gradient.c[0],p.gradient.c[1],2,p.gradient.c[0],p.gradient.c[1],p.gradient.r);
   p.gradient.stops.forEach(([o,col])=>g.addColorStop(o,col));ctx.fillStyle=g;ctx.strokeStyle=g}
 else if(p.pattern)ctx.fillStyle=makePattern(p.pattern);
 else{ctx.fillStyle='rgba(51,65,85,.18)';ctx.strokeStyle=p.stroke}
}
function resetPaint(){ctx.globalCompositeOperation='source-over';ctx.shadowBlur=0;ctx.strokeStyle='#334155';ctx.lineWidth=1}
// ---- Catmull-Rom → Cubic（贝塞尔平滑） ----
function smooth(pts,tension=.5){
 if(pts.length<3)return null;const p=new Path2D();p.moveTo(pts[0].x,pts[0].y);
 for(let i=0;i<pts.length-1;i++){
  const p0=pts[Math.max(0,i-1)],p1=pts[i],p2=pts[i+1],p3=pts[Math.min(pts.length-1,i+2)];
  p.bezierCurveTo(p1.x+(p2.x-p0.x)*tension/3,p1.y+(p2.y-p0.y)*tension/3,
                  p2.x-(p3.x-p1.x)*tension/3,p2.y-(p3.y-p1.y)*tension/3,p2.x,p2.y);
 }return p;
}
function dOf(pts){const s=smooth(pts);return s?'smooth:'+pts.map(p=>p.x+','+p.y).join(' '):'poly:'+pts.map(p=>p.x+','+p.y).join(' ')}
// ---- IR ----
function push(o){o.id=++iid;o.layer=LAY();o.role=ROLE[o.layer];o.origin='user_specified';o.confidence=1;o.locked=true;items.push(o);st.textContent=o.layer+' / '+items.length+' 条 IR / '+strokes.length+' 笔 Ink'}
function bounds(pts){const xs=pts.map(p=>p.x),ys=pts.map(p=>p.y);return [Math.min(...xs),Math.min(...ys),Math.max(...xs),Math.max(...ys)]}
// ---- 绘制全部：Ink 笔迹 + IR 对象 ----
function redraw(){
 const r=c.getBoundingClientRect(),d=devicePixelRatio||1,[s,tx,ty]=fitParams();
 ctx.setTransform(d,0,0,d,0,0);ctx.fillStyle='#f1f5f9';ctx.fillRect(0,0,r.width,r.height);
 ctx.fillStyle='#ffffff';ctx.fillRect(tx,ty,VW*s,VH*s);
 ctx.setTransform(d*s,0,0,d*s,tx*d,ty*d);
 // 1) Ink 原始笔迹（逻辑坐标）：压感变宽 + 贝塞尔平滑预览
 for(const s of strokes.concat(cur?[cur]:[])){
  const p=s.points;if(!p.length)continue;
  if(p.length<2){ctx.beginPath();ctx.arc(p[0].x,p[0].y,1.8,0,7);ctx.fillStyle='#1f2937';ctx.fill();continue}
  const path=smooth(p);
  if(path&&p.some(q=>q.pressure)){ // 逐段压感变宽
   for(let i=1;i<p.length;i++){
    const a=p[i-1],b=p[i];ctx.beginPath();ctx.moveTo(a.x,a.y);ctx.quadraticCurveTo(a.x,a.y,(a.x+b.x)/2,(a.y+b.y)/2);
    ctx.lineWidth=1+((b.pressure||.5))*W()*1.6;ctx.strokeStyle='#1f2937';ctx.lineCap='round';ctx.stroke();
   }
  }else{ctx.beginPath();ctx.moveTo(p[0].x,p[0].y);for(let i=1;i<p.length;i++)ctx.lineTo(p[i].x,p[i].y);
   ctx.lineWidth=2.2;ctx.strokeStyle='#1f2937';ctx.lineJoin='round';ctx.lineCap='round';ctx.stroke()}
  if(path){ctx.strokeStyle='rgba(2,132,199,.45)';ctx.lineWidth=1;ctx.setLineDash([4,4]);ctx.stroke(path);ctx.setLineDash([])}
 }
 // 2) IR 对象（Canvas 2D 全能力）
 for(const o of items){
  ctx.save();
  if(o.clip){const [x0,y0,x1,y1]=o.clip;ctx.beginPath();ctx.rect(x0,y0,x1-x0,y1-y0);ctx.clip()}
  applyPaint(o.paint,...o.b);
  const sh=o.shape;
  if(sh.type==='path'){
   const pts=sh.d.replace(/^(smooth|poly):/,'').split(' ').map(q=>{const [x,y]=q.split(',').map(Number);return {x,y}});
   const P=sh.d.startsWith('smooth')?smooth(pts):new Path2D();
   if(!sh.d.startsWith('smooth')){P.moveTo(pts[0].x,pts[0].y);for(let i=1;i<pts.length;i++)P.lineTo(pts[i].x,pts[i].y)}
   if(sh.closed){P.closePath();ctx.fill(P)}ctx.stroke(P);
  }else if(sh.type==='rect'){const [x0,y0,x1,y1]=sh.b;const P=new Path2D();P.rect(x0,y0,x1-x0,y1-y0);ctx.fill(P);ctx.stroke(P)}
  else if(sh.type==='ellipse'){const [x0,y0,x1,y1]=sh.b;ctx.beginPath();ctx.ellipse((x0+x1)/2,(y0+y1)/2,Math.abs(x1-x0)/2,Math.abs(y1-y0)/2,0,0,7);ctx.fill();ctx.stroke()}
  else if(sh.type==='poly'){const P=new Path2D();P.moveTo(...sh.pts[0]);for(let i=1;i<sh.pts.length;i++)P.lineTo(...sh.pts[i]);P.closePath();ctx.fill(P);ctx.stroke(P)}
  else if(sh.type==='text'){
   resetPaint();ctx.globalCompositeOperation=o.paint.composite;ctx.fillStyle='#0f172a';
   ctx.font=sh.size+'px "PingFang SC","Microsoft YaHei",sans-serif';ctx.textBaseline='alphabetic';
   if(sh.shadow){ctx.shadowBlur=6;ctx.shadowColor='rgba(255,255,255,.9)'}
   ctx.fillText(sh.text,sh.x,sh.y);
   const m=ctx.measureText(sh.text);sh.measured_width=m.width;sh.measured_height=m.actualBoundingBoxAscent+m.actualBoundingBoxDescent||sh.size;
  }else if(sh.type==='region'){resetPaint();ctx.setLineDash([6,4]);ctx.strokeStyle='#0284c7';ctx.lineWidth=1.4;
   const [x0,y0,x1,y1]=sh.b;ctx.strokeRect(x0,y0,x1-x0,y1-y0);ctx.setLineDash([]);ctx.fillStyle='#0284c7';ctx.font='11px sans-serif';ctx.fillText(sh.name,x0+5,y0+14)}
  resetPaint();ctx.restore();
 }
 ctx.setTransform(d,0,0,d,0,0);
}
function resize(){const r=c.getBoundingClientRect(),d=devicePixelRatio||1;c.width=r.width*d;c.height=r.height*d;ctx.setTransform(d,0,0,d,0,0);redraw()}
function pt(e){const [x,y]=logical(e);return {x:+x.toFixed(2),y:+y.toFixed(2),
 t:Date.now(),pressure:+(e.pressure||.5).toFixed(3),tiltX:e.tiltX||0,tiltY:e.tiltY||0}}
function pos(e){return logical(e)}
// ---- 交互 ----
let drag=null;
c.addEventListener('pointerdown',e=>{c.setPointerCapture(e.pointerId);const [x,y]=pos(e);
 if(tool==='pen'||tool==='bezier'){cur={id:++sid,tool:'Pen',points:[pt(e)]};st.textContent='采集中…';redraw();return}
 if(tool==='text'){const s=prompt('文字内容：','标注');if(s)push({shape:{type:'text',text:s,x,y,size:Math.max(12,W()*3),shadow:true},paint:paintOf(x,y-30,x,y),b:[x,y-30,x+s.length*20,y+8]});redraw();return}
 drag={x0:x,y0:y,x1:x,y1:y};redraw()});
c.addEventListener('pointermove',e=>{const [x,y]=pos(e);
 if(cur){const evs=e.getCoalescedEvents?e.getCoalescedEvents():[e];for(const v of evs)cur.points.push(pt(v));redraw();return}
 if(drag){drag.x1=x;drag.y1=y;redraw();
  ctx.save();ctx.setLineDash([5,4]);ctx.strokeStyle='#0284c7';ctx.lineWidth=1.2;
  ctx.strokeRect(drag.x0,drag.y0,x-drag.x0,y-drag.y0);ctx.restore()}});
c.addEventListener('pointerup',e=>{
 if(cur){strokes.push(cur);cur=null;
  if(tool==='bezier'){const p=strokes[strokes.length-1].points;push({shape:{type:'path',d:dOf(p),closed:false},paint:paintOf(...bounds(p)),b:bounds(p)})}
  st.textContent=strokes.length+' 笔 / '+items.length+' 条 IR';redraw();return}
 if(!drag)return;const [x,y]=pos(e);const b=[Math.min(drag.x0,x),Math.min(drag.y0,y),Math.max(drag.x0,x),Math.max(drag.y0,y)];
 if(Math.abs(x-drag.x0)<3&&Math.abs(y-drag.y0)<3){drag=null;redraw();return}
 const p=paintOf(...b);
 if(tool==='rect')push({shape:{type:'rect',b},paint:p,b});
 else if(tool==='ellipse')push({shape:{type:'ellipse',b},paint:p,b});
 else if(tool==='poly'){const cx=(b[0]+b[2])/2,cy=(b[1]+b[3])/2,rx=(b[2]-b[0])/2,ry=(b[3]-b[1])/2;
  push({shape:{type:'poly',pts:[[cx,b[1]],[b[2],cy],[cx,b[3]],[b[0],cy]]},paint:p,b})}
 else if(tool==='region')push({shape:{type:'region',b,name:'region: 局部细化区'},paint:p,b});
 drag=null;redraw()});
c.addEventListener('pointercancel',()=>{cur=null;drag=null;redraw()});
document.getElementById('undo').onclick=()=>{if(items.length)items.pop();else strokes.pop();redraw();st.textContent='已撤销'};
document.getElementById('clear').onclick=()=>{items=[];strokes=[];sid=iid=0;redraw();st.textContent='已清空'};
// ---- 能力演示：真用渐变/图案/贝塞尔/裁剪/合成/阴影/文字画一头圆润毛驴 ----
document.getElementById('demo').onclick=()=>{
 items=[];strokes=[];iid=0;const W0=VW,H0=VH;
 const add=(o)=>{o.id=++iid;o.layer=o.layer||'main';o.role=ROLE[o.layer];o.origin='user_specified';o.confidence=1;o.locked=true;items.push(o)};
 const P=(extra)=>Object.assign({stroke:'#334155',width:1.6,composite:'source-over',shadow:0,fill:null,gradient:null,pattern:null},extra||{});
 // 天空渐变 + 图案网点地面
 add({layer:'bg',b:[0,0,W0,H0],paint:P({gradient:{type:'linear',from:[0,0],to:[0,H0],stops:[[0,'#dbeafe'],[.55,'#fef3c7'],[1,'#fde8c8']]},width:0}),
      shape:{type:'rect',b:[-1000,-1000,3000,3000]}});
 add({layer:'bg',b:[0,400,W0,H0],paint:P({pattern:'dots',gradient:{type:'radial',c:[450,480],r:520,stops:[[0,'#a3a37a'],[1,'#6b7f4a']]},width:0,composite:'multiply'}),
      shape:{type:'rect',b:[-1000,400,3000,3000]}});
 // 远山：图案斜纹 + 正片叠底
 add({layer:'bg',b:[0,140,900,420],paint:P({pattern:'hatch',gradient:{type:'linear',from:[0,140],to:[0,420],stops:[[0,'#7ba7c9'],[1,'#3f6f96']]},composite:'multiply',shadow:10,width:1}),
      shape:{type:'poly',pts:[[-1000,400],[-400,330],[160,210],[300,340],[470,170],[650,330],[900,230],[1200,300],[2000,400]]}});
 // 圆润毛驴：全部由贝塞尔节点构成（Catmull-Rom 平滑），渐变填充 + 阴影
 const body=[[250,300],[300,255],[430,250],[510,275],[540,320],[520,390],[430,410],[310,405],[255,370]];
 const dBody='smooth:'+body.map(p=>p.join(',')).join(' ');
 add({b:[240,240,560,420],paint:P({gradient:{type:'linear',from:[250,250],to:[540,420],stops:[[0,'#b98d63'],[.55,'#8a6a4a'],[1,'#5f4632']]},shadow:14,width:2,stroke:'#4a3626'}),
      shape:{type:'path',d:dBody,closed:true}});
 // 脖子 + 长脸（贝塞尔）
 add({b:[490,150,620,330],paint:P({gradient:{type:'linear',from:[500,170],to:[600,330],stops:[[0,'#c3966c'],[1,'#7a5940']]},shadow:10,width:2,stroke:'#4a3626'}),
      shape:{type:'path',d:'smooth:505,290 530,230 565,185 600,175 615,200 600,260 565,305',closed:true}});
 add({b:[580,150,700,260],paint:P({gradient:{type:'linear',from:[590,160],to:[690,240],stops:[[0,'#d1a97f'],[1,'#8a6a4a']]},shadow:8,width:2,stroke:'#4a3626'}),
      shape:{type:'path',d:'smooth:595,180 630,165 675,175 690,205 680,240 630,245 600,220',closed:true}});
 // 两只长耳（贝塞尔 + 径向渐变内耳）
 add({b:[590,60,640,190],paint:P({gradient:{type:'linear',from:[590,70],to:[630,190],stops:[[0,'#c3966c'],[1,'#6b4d36']]},shadow:8,width:2,stroke:'#4a3626'}),
      shape:{type:'path',d:'smooth:600,180 588,120 592,66 612,78 622,170',closed:true}});
 add({b:[630,55,685,190],paint:P({gradient:{type:'linear',from:[640,60],to:[680,190],stops:[[0,'#c3966c'],[1,'#6b4d36']]},shadow:8,width:2,stroke:'#4a3626'}),
      shape:{type:'path',d:'smooth:635,175 645,110 660,58 678,80 672,175',closed:true}});
 // 四条腿（贝塞尔，压感式粗细）
 [[300,400,285,500],[390,405,395,500],[480,395,495,500],[520,375,540,495]].forEach(([x0,y0,x1,y1])=>{
  add({b:[x0-20,y0,x1+20,y1+10],paint:P({gradient:{type:'linear',from:[x0,y0],to:[x1,y1],stops:[[0,'#8a6a4a'],[1,'#4a3626']]},width:11,stroke:'#5f4632',shadow:6}),
       shape:{type:'path',d:`smooth:${x0},${y0} ${(x0+x1)/2-6},${(y0+y1)/2} ${x1},${y1}`,closed:false}});
 });
 // 尾巴 + 鬃毛（贝塞尔）
 add({b:[210,270,270,400],paint:P({width:8,stroke:'#4a3626',shadow:5}),shape:{type:'path',d:'smooth:255,300 220,320 212,365 225,395',closed:false}});
 add({b:[500,220,580,290],paint:P({width:3,stroke:'#3d2c20'}),shape:{type:'path',d:'smooth:510,262 525,240 540,232 558,215 575,205',closed:false}});
 // 眼睛 / 鼻孔 / 嘴 + 高光（screen 合成）
 add({b:[635,190,655,210],paint:P({gradient:{type:'radial',c:[645,198],r:10,stops:[[0,'#1c1917'],[1,'#4a3626']]},width:0}),shape:{type:'ellipse',b:[637,190,653,206]}});
 add({b:[670,215,682,225],paint:P({gradient:{type:'radial',c:[676,220],r:6,stops:[[0,'#3d2c20'],[1,'#8a6a4a']]},width:0}),shape:{type:'ellipse',b:[670,215,682,225]}});
 add({b:[300,260,470,310],paint:P({gradient:{type:'linear',from:[320,260],to:[470,300],stops:[[0,'rgba(255,240,210,.55)'],[1,'rgba(255,240,210,0)']]},width:0,composite:'screen'}),
      shape:{type:'path',d:'smooth:310,285 360,265 420,268 470,285',closed:false}});
 // clip 蒙版示例：鞍具只在矩形区域内绘制
 add({b:[330,245,470,330],clip:[330,245,470,330],paint:P({gradient:{type:'linear',from:[330,245],to:[470,330],stops:[[0,'#b45309'],[1,'#7c2d12']]},shadow:6,width:1.6,stroke:'#5b2c0e'}),
      shape:{type:'poly',pts:[[340,255],[455,255],[465,315],[330,315]]}});
 // 文字（measureText 真度量）
 add({layer:'annot',b:[24,20,520,60],paint:P(),shape:{type:'text',text:'Canvas 2D 能力演示 · 贝塞尔 / 渐变 / 图案 / 裁剪 / 合成 / 阴影',x:24,y:44,size:20,shadow:true}});
 add({layer:'annot',b:[24,500,700,540],paint:P(),shape:{type:'text',text:'同一份 DisplayList IR 可导出 · 像素不是交付物',x:24,y:528,size:15,shadow:true}});
 add({layer:'annot',b:[700,60,880,100],paint:P(),shape:{type:'region',b:[690,70,880,120],name:'region: 局部细化区'}});
 st.textContent='演示板已生成：'+items.length+' 条 IR 指令（可导出）';redraw();
};
// ---- 导出 ----
function dl(name,obj){const b=new Blob([JSON.stringify(obj,null,1)],{type:'application/json'});
 const a=document.createElement('a');a.href=URL.createObjectURL(b);a.download=name;a.click()}
document.getElementById('exInk').onclick=()=>{if(!strokes.length){st.textContent='先画点什么（Ink 为空）';return}
 dl('ink.json',{viewport:[0,0,VW,VH],strokes});st.textContent='已导出 ink.json → inkforge sketch ink.json'};
document.getElementById('exIR').onclick=()=>{if(!items.length){st.textContent='先画点什么（IR 为空）';return}
 dl('display-list.json',{version:'0.4',source:'canvas-2d',viewport:[0,0,VW,VH],fit:'contain',
  items,ink_strokes:strokes});st.textContent='已导出 display-list.json（'+items.length+' 条 IR）'};
new ResizeObserver(resize).observe(c);resize();
</script></body></html>
"#;

pub fn write(path: &str) -> std::io::Result<()> { std::fs::write(path, HTML) }
