// 从照片创建模板、我的素材、单个实例的微调
const svgUrl=t=>URL.createObjectURL(new Blob([t],{type:'image/svg+xml'}));
function setSvg(img,t){if(img.src.startsWith('blob:'))URL.revokeObjectURL(img.src);if(t)img.src=svgUrl(t);else img.removeAttribute('src')}
function enc(u8){let s='';for(let i=0;i<u8.length;i+=32768)s+=String.fromCharCode.apply(null,u8.subarray(i,i+32768));return btoa(s)}
const dec=s=>Uint8Array.from(atob(s),ch=>ch.charCodeAt(0));
const THUMB={};
function thumb(n){return THUMB[n]||(THUMB[n]=api('/api/motif',{label:n}).then(r=>({...r,url:svgUrl(r.svg)})).catch(e=>{delete THUMB[n];throw e}))}

// ---- 我的素材 ----
let fresh='';
function shelf(){
 const mine=info.motifs.filter(m=>m.mine).map(m=>m.name);
 $('motifs').replaceChildren(...info.motifs.map(m=>el('option',{value:m.name,label:m.class})));
 $('quick').replaceChildren(...['阿里巴巴','毛驴','马','树','大山','云','太阳','宝箱'].filter(findMotif).map(n=>el('button',{textContent:n,onclick:()=>assign(n)})));
 let recent=[];try{recent=JSON.parse(localStorage.getItem(KEY+'-made')||'[]')}catch(e){}
 const rk=n=>{const i=recent.indexOf(n);return i<0?1e6:i};mine.sort((a,b)=>rk(a)-rk(b));
 $('count2').textContent=mine.length?mine.length+' 个':'';
 $('shelfH').textContent=mine.length?'点一个素材放进画面；先选中某处，就会替换那一处。':'拍一张照片，把身边的东西变成能反复使用的素材。';
 $('mine').replaceChildren(...mine.map(n=>{const im=el('img',{alt:''}),b=el('button',{title:n,onclick:()=>use(n)},im,el('span',{textContent:n}));if(n===fresh)b.className='new';
  const ops=el('div',{className:'ops'},el('button',{textContent:'改名',onclick:e=>{e.stopPropagation();renameMotif(n)}}),el('button',{textContent:'删除',onclick:e=>{e.stopPropagation();dropMotif(n)}}));
  thumb(n).then(t=>im.src=t.url).catch(()=>{});return el('div',{className:'card'},b,ops)}))}
async function renameMotif(n){
 if(busy)return;const to=prompt('新的素材名',n);if(!to||to===n)return;
 try{await api('/api/photo/rename',{name:n,to:to.trim()});info=await api('/api/info');fresh=to.trim();shelf()}catch(e){say(e.message,'err')}}
async function dropMotif(n){
 if(busy)return;if(!confirm('删除素材「'+n+'」？已经画进图里的还能重新生成，但架子上就没有了。'))return;
 try{await api('/api/photo/drop',{name:n});info=await api('/api/info');shelf()}catch(e){say(e.message,'err')}}
async function use(n){
 if(busy)return;
 if(sel){again(n);return}
 let m;try{m=await thumb(n)}catch(e){say(e.message,'err');return}
 const a=Math.max(.3,Math.min(3,m.aspect||1));let h=200,wd=h*a;if(wd>300){wd=300;h=wd/a}
 // 找一处不压着别的东西的位置
 const taken=[...S.strokes.map(s=>{const b=[1e9,1e9,-1e9,-1e9];for(const p of s.points){b[0]=Math.min(b[0],p.x);b[1]=Math.min(b[1],p.y);b[2]=Math.max(b[2],p.x);b[3]=Math.max(b[3],p.y)}return b})].filter(b=>!(b[2]-b[0]>600&&b[3]-b[1]<60));
 let best=null,cost=1e18;
 for(const row of [0,1])for(let i=0;i<=20;i++){const x=30+(VW-60-wd)*i/20,y=m.class==='floating'?60+row*240:Math.max(40,480-h-row*260);
  const hit=taken.reduce((s,b)=>s+Math.max(0,Math.min(x+wd+20,b[2])-Math.max(x-20,b[0]))*Math.max(0,Math.min(y+h+20,b[3])-Math.max(y-20,b[1])),0);
  const k=hit+Math.abs(i-6)*.5+row*400;if(k<cost){cost=k;best=[x,y]}}
 const [x,y]=best,t=Date.now()-t0,C=[[x,y],[x+wd,y],[x+wd,y+h],[x,y+h],[x,y]],points=[];
 for(let i=0;i<4;i++)for(let k=0;k<10;k++)points.push({x:+(C[i][0]+(C[i+1][0]-C[i][0])*k/10).toFixed(1),y:+(C[i][1]+(C[i+1][1]-C[i][1])*k/10).toFixed(1),t:t+points.length*15,pressure:.5});
 points.push({...points[0],t:t+600});
 snap();const id=nid++;S.strokes=[...S.strokes,{id,tool:'pen',points}];S.labels=[...S.labels,{strokes:[id],value:n}];
 view='ink';tool='pick';changed();choose([id])}

// ---- 实例微调 ----
const ROLE={primary:'主色',secondary:'副色',accent:'点缀色',skin:'肤色',hair:'发色',metal:'金属色',dark:'暗色'};
const ALIAS={'镜像':'mirror','翻转':'mirror','旋转':'rotate','缩放':'scale','胖瘦':'sx','高矮':'sy'};
function split(v){const i=v.search(/[(（]/);if(i<0)return [v.trim(),{}];const o={};
 for(const kv of v.slice(i+1).replace(/[)）]\s*$/,'').split(/[,，;]/)){if(!kv.trim())continue;const [k,...r]=kv.split(/[=:：]/),key=ALIAS[k.trim()]||k.trim();o[key]=r.length?r.join('=').trim():'1'}return [v.slice(0,i).trim(),o]}
function again(t){const s=sel;$('edI').value=t;assign(t);sel=s;ui()}
function friendly(v){const [n,P]=split(v),p=Object.keys(P);if(!p.length)return v;const t=p.map(k=>k==='mirror'?'翻转':k==='rotate'?P[k]+'°':k==='sx'?'宽窄':ROLE[k]?'换色':null);return t.every(Boolean)?n+' · '+[...new Set(t)].join(' '):v}
const GHOST={};
function ghosts(){for(const l of S.labels){if(l.strokes.length!==1)continue;const n=split(l.value)[0];if(!info.motifs.some(m=>m.mine&&m.name===n))continue;const s=S.strokes.find(q=>q.id===l.strokes[0]);if(!isBox(s))continue;
 let im=GHOST[l.value];if(!im){im=GHOST[l.value]=new Image();api('/api/motif',{label:l.value}).then(r=>{im.onload=draw;setSvg(im,r.svg)}).catch(()=>{})}
 if(!im.naturalWidth)continue;const b=box([s.id]),k=Math.max(b[2]-b[0],b[3]-b[1])*1.2;g.globalAlpha=.55;g.drawImage(im,(b[0]+b[2]-k)/2,(b[1]+b[3]-k)/2+k/60,k,k);g.globalAlpha=1}}
function join(n,o){const p=Object.entries(o).map(([k,v])=>k+'='+v);return p.length?n+'('+p.join(', ')+')':n}
let twSet=()=>{};
function tweaks(L,o){
 const v=L?(howOf(L.value)[0]==='place'?howOf(L.value)[1]:''):o&&o.motif||'';const [n,P]=split(v);
 $('tw').hidden=!n||!findMotif(n)||!!(sel&&sel.single)||adding;if($('tw').hidden){twKey='';return}if($('twC').dataset.n!==n){$('twC').replaceChildren();$('twC').dataset.n=n;if($('twI').src)setSvg($('twI'))}
 const solo=!!L&&L.strokes.length===1&&isBox(S.strokes.find(s=>s.id===L.strokes[0]));
 const key=v+'|'+solo+'|'+S.strokes.length;if(key===twKey)return;twKey=key;$('twE').textContent='';
 twSet=(k,val)=>{const Q={...P};if(val==null)delete Q[k];else Q[k]=String(val);again(join(n,Q))};const set=twSet;
 $('twM').classList.toggle('on',!!P.mirror&&P.mirror!=='0');$('twM').onclick=()=>set('mirror',P.mirror&&P.mirror!=='0'?null:1);
 const rot=d=>{const r=((+P.rotate||0)+d)%360;set('rotate',r||null)};$('twL').onclick=()=>rot(-15);$('twR').onclick=()=>rot(15);$('twA').textContent=(+P.rotate||0)+'°';
 $('twS').hidden=!solo;$('twW').value=P.sx||1;$('twO').value=Math.round((P.sx||1)*100)+'%';$('twW').onchange=()=>set('sx',+$('twW').value===1?null:+(+$('twW').value).toFixed(2));
 $('tw0').hidden=!Object.keys(P).length;$('tw0').onclick=()=>again(n);
 api('/api/motif',{label:v}).then(r=>{if(key!==twKey)return;setSvg($('twI'),r.svg);$('twE').textContent=r.warnings.join('\n');
  const own=info.motifs.find(m=>m.name===n)?.mine;
  $('twC').replaceChildren(...r.colors.slice(0,7).map((c,i)=>swatch(c.color,own?'颜色 '+(i+1):ROLE[c.role],x=>twSet(c.role,x))))}).catch(e=>{if(key===twKey)$('twE').textContent=e.message})}
const isBox=s=>{if(!s||s.points.length<5)return false;const b=box([s.id]);return b[2]>b[0]&&b[3]>b[1]&&s.points.every(p=>[p.x-b[0],b[2]-p.x,p.y-b[1],b[3]-p.y].some(d=>d<.5))};
function grow(k){
 const s=S.strokes.find(q=>q.id===sel.strokes[0]),b=box([s.id]),cx=(b[0]+b[2])/2;
 k=Math.min(k,(VW-8)/(b[2]-b[0]),(VH-8)/(b[3]-b[1]));k=Math.max(k,Math.min(1,30/Math.min(b[2]-b[0],b[3]-b[1])));
 const hw=(b[2]-b[0])*k/2,hh=(b[3]-b[1])*k,X=Math.max(hw+4,Math.min(VW-hw-4,cx)),Y=Math.max(hh+4,b[3]);
 snap();S.strokes=S.strokes.map(q=>q!==s?q:{...s,points:s.points.map(p=>({...p,x:+(X+(p.x-cx)*k).toFixed(1),y:+(Y+(p.y-b[3])*k).toFixed(1)}))});changed()}
$('twP').onclick=()=>grow(1.25);$('twN').onclick=()=>grow(.8);
// 单框素材可以直接拖动
let move=null;
c.addEventListener('pointerdown',e=>{
 if(busy||view!=='ink'||tool!=='pick'||!sel||adding||sel.single||e.button>0)return;const L=labelOf(sel.strokes);
 if(!L||L.strokes.length!==1||sel.strokes.length!==1||howOf(L.value)[0]!=='place')return;const s=S.strokes.find(q=>q.id===L.strokes[0]);if(!isBox(s))return;
 const b=box([s.id]),q=pt(e),o=near(q);if(q[0]<b[0]||q[0]>b[2]||q[1]<b[1]||q[1]>b[3]||o&&o!==s)return;
 e.stopImmediatePropagation();e.preventDefault();cap(e);move={s,b,q,done:false}},true);
c.addEventListener('pointermove',e=>{if(!move)return;e.stopImmediatePropagation();const {s,b,q}=move,p=pt(e);
 if(!move.done){if(Math.hypot(p[0]-q[0],p[1]-q[1])<3)return;snap();move.done=true}
 const dx=Math.max(-b[0],Math.min(VW-b[2],p[0]-q[0])),dy=Math.max(-b[1],Math.min(VH-b[3],p[1]-q[1]));
 S.strokes=S.strokes.map(t=>t.id!==s.id?t:{...s,points:s.points.map(o=>({...o,x:+(o.x+dx).toFixed(1),y:+(o.y+dy).toFixed(1)}))});draw()},true);
for(const n of ['pointerup','pointercancel'])c.addEventListener(n,e=>{if(!move)return;e.stopImmediatePropagation();const d=move.done;move=null;if(d)changed()},true);
function swatch(v,t,f){const i=el('input',{type:'color',value:v.slice(0,7),title:t});i.setAttribute('aria-label',t);i.onchange=()=>f(i.value);return i}

// ---- 从照片创建 ----
const D=$('dlg'),pc=$('phC'),pg=pc.getContext('2d');
let F=null,stream=null,job=0;
function note(t,k=''){$('phN').hidden=!t;$('phN').className='note '+k;$('phN').textContent=t||''}
function stage(s){for(const i of ['phPick','phCam','phWork'])$(i).hidden=i!==s;$('dlg').classList.toggle('wide',s==='phWork');if(s!=='phCam')stopCam()}
function stopCam(){if(stream){stream.getTracks().forEach(t=>t.stop());stream=null;$('phV').srcObject=null}}
function openPhoto(){if(busy)return;F=null;job++;stage('phPick');note('');D.showModal()}
$('newM').onclick=openPhoto;$('phX').onclick=()=>D.close();D.onclose=()=>{stopCam();F=null;job++};
$('phFile').onclick=$('phAgain').onclick=()=>$('phIn').click();
$('phIn').onchange=e=>{const f=e.target.files[0];e.target.value='';if(f)load(f)};
$('phPick').ondragover=e=>{e.preventDefault();$('phPick').classList.add('over')};$('phPick').ondragleave=()=>$('phPick').classList.remove('over');
$('phPick').ondrop=e=>{e.preventDefault();$('phPick').classList.remove('over');const f=e.dataTransfer.files[0];if(f)load(f)};
addEventListener('paste',e=>{if(!D.open)return;const f=[...e.clipboardData.files].find(f=>f.type.startsWith('image/'));if(f){e.preventDefault();load(f)}});
if(!navigator.mediaDevices?.getUserMedia)$('phShot').hidden=true;
$('phShot').onclick=async()=>{note('');try{const s=await navigator.mediaDevices.getUserMedia({video:{facingMode:'environment',width:{ideal:1280},height:{ideal:960}}});
 if(!D.open){s.getTracks().forEach(t=>t.stop());return}stream=s;$('phV').srcObject=s;stage('phCam')}catch(e){note('打不开摄像头。请在浏览器里允许使用摄像头，或改为选择照片。','err')}};
$('phBack').onclick=()=>stage('phPick');
$('phTake').onclick=()=>{const v=$('phV');if(!v.videoWidth)return;begin(v,v.videoWidth,v.videoHeight)};
async function load(f){note('');try{const b=await createImageBitmap(f);if(Math.min(b.width,b.height)<32){note('这张图太小了，换一张大些的。','err');return}begin(b,b.width,b.height)}catch(e){note('这个浏览器打不开这种图片，请换成 JPG 或 PNG。','err')}}
function sheet(src,r,max){const k=Math.min(1,max/Math.max(r[2],r[3])),o=el('canvas',{width:Math.max(16,Math.round(r[2]*k)),height:Math.max(16,Math.round(r[3]*k))}),x=o.getContext('2d',{willReadFrequently:true});x.imageSmoothingQuality='high';x.drawImage(src,...r,0,0,o.width,o.height);return o}
function begin(src,w,h){
 F={orig:sheet(src,[0,0,w,h],2048),crop:null,tool:'',recolor:{},draft:null};
 for(const i of ['phName','phAlias','phH'])$(i).value='';$('phMode').value='auto';$('phK').value=6;$('phSim').value=40;$('phLine').checked=$('phSh').checked=true;$('phCls').value='prop';$('phFace').value='front';$('phE').textContent='';
 stage('phWork');cutout()}
function lock(t){if(!F)return;F.wait=!!t;$('phW').hidden=!t;$('phWT').textContent=t||'';sync()}
function sync(){if(!F)return;$('phSave').disabled=!F.draft||F.wait||F.pending;$('phKO').value=$('phK').value;$('phSO').value=$('phSim').value+'%';
 for(const b of document.querySelectorAll('[data-brush]')){b.classList.toggle('on',b.dataset.brush===F.tool);b.disabled=F.wait}
 $('phUndo').disabled=!F.crop||F.wait;$('phReset').disabled=!F.edited||F.wait;$('phMode').disabled=F.wait;
 pc.style.cursor=F.tool?'crosshair':F.n>1?'pointer':'default';
 $('phTip').textContent={crop:'在照片上拖出一个框，只在框里找主体',erase:'涂掉不要的部分',add:'把缺的部分涂回来'}[F.tool]||(F.n>1?'找到 '+F.n+' 个主体，点击照片可增减':'')}
async function cutout(){
 const me=++job,f=F;f.draft=null;f.pending=false;clearTimeout(f.timer);note('');lock('正在找出主体…首次使用可能要几秒');
 const o=f.orig,cv2=sheet(o,f.crop||[0,0,o.width,o.height],640),data=cv2.getContext('2d').getImageData(0,0,cv2.width,cv2.height);
 f.w=pc.width=cv2.width;f.h=pc.height=cv2.height;f.img=data;f.mask=new Uint8Array(f.w*f.h).fill(255);f.n=0;f.edited=false;f.tool='';$('phSub').replaceChildren();$('phColors').replaceChildren();setSvg($('phI'));paintMask();
 try{const r=await api('/api/photo/cut',{w:f.w,h:f.h,mode:$('phMode').value,rgba:enc(new Uint8Array(data.data.buffer))});
  if(me!==job)return;f.id=r.id;f.lab=dec(r.mask);f.n=r.subjects.length;f.on=new Set(r.subjects.map((_,i)=>i+1));f.cutNote=r.note;lock('');subjects();applyOn()}
 catch(e){if(me!==job)return;f.n=0;f.id=null;lock('');note(e.message,'err')}}
function subjects(){$('phSub').replaceChildren(...(F.n>1?[[0,'全部'],...Array.from({length:F.n},(_,i)=>[i+1,'只留 '+(i+1)])].map(([i,t])=>el('button',{textContent:t,className:(i?F.on.size===1&&F.on.has(i):F.on.size===F.n)?'on':'',onclick:()=>{F.on=new Set(i?[i]:Array.from({length:F.n},(_,k)=>k+1));subjects();applyOn()}})):[]))}
function applyOn(){F.mask=F.lab.map(v=>F.on.has(v)?255:0);F.edited=false;note(F.cutNote,F.n?'warn':'err');if(!F.n&&!F.tool)F.tool='add';paintMask();soon()}
function paintMask(){const {img,mask,w}=F,d=pg.createImageData(w,F.h),a=img.data,b=d.data;
 for(let i=0;i<mask.length;i++){const j=i*4;if(mask[i]){b[j]=a[j];b[j+1]=a[j+1];b[j+2]=a[j+2]}else{const g=(a[j]+a[j+1]+a[j+2])/3*.35+160;b[j]=g;b[j+1]=g;b[j+2]=g}b[j+3]=mask[i]?255:Math.min(255,a[j+3]+90)}
 pg.putImageData(d,0,0);if(F.rect){const r=norm(F.rect);pg.strokeStyle='#c2410c';pg.lineWidth=3;pg.setLineDash([8,6]);pg.strokeRect(...r);pg.setLineDash([])}}
const norm=([a,b])=>[Math.min(a[0],b[0]),Math.min(a[1],b[1]),Math.abs(a[0]-b[0]),Math.abs(a[1]-b[1])];
function at(e){const r=pc.getBoundingClientRect();return [Math.max(0,Math.min(F.w-1,(e.clientX-r.left)/r.width*F.w)),Math.max(0,Math.min(F.h-1,(e.clientY-r.top)/r.height*F.h))]}
function dab(a,b){const R=Math.max(4,Math.max(F.w,F.h)/40),v=F.tool==='add'?255:0,n=Math.ceil(Math.hypot(b[0]-a[0],b[1]-a[1])/(R/2))+1;
 for(let k=0;k<=n;k++){const x=a[0]+(b[0]-a[0])*k/n,y=a[1]+(b[1]-a[1])*k/n;
  for(let j=Math.max(0,y-R|0);j<Math.min(F.h,y+R);j++)for(let i=Math.max(0,x-R|0);i<Math.min(F.w,x+R);i++)if((i-x)**2+(j-y)**2<=R*R)F.mask[j*F.w+i]=v}
 F.edited=true;paintMask()}
pc.onpointerdown=e=>{if(!F||F.wait||!F.id)return;e.preventDefault();const p=at(e);
 if(!F.tool){const v=F.lab[(p[1]|0)*F.w+(p[0]|0)];if(F.n>1&&v){if(F.on.has(v)&&F.on.size>1)F.on.delete(v);else F.on.add(v);subjects();applyOn()}return}
 try{pc.setPointerCapture(e.pointerId)}catch(_){}F.last=p;if(F.tool==='crop')F.rect=[p,p];else dab(p,p)};
pc.onpointermove=e=>{if(!F||!F.last)return;const p=at(e);if(F.rect){F.rect[1]=p;paintMask()}else{dab(F.last,p);F.last=p}};
pc.onpointerup=pc.onpointercancel=e=>{if(!F||!F.last)return;F.last=null;
 if(F.rect){const r=norm(F.rect);F.rect=null;if(r[2]<24||r[3]<24){paintMask();note('框太小了，拖大一些。','warn');return}
  const c0=F.crop||[0,0,F.orig.width,F.orig.height],kx=c0[2]/F.w,ky=c0[3]/F.h;F.crop=[c0[0]+r[0]*kx,c0[1]+r[1]*ky,r[2]*kx,r[3]*ky];cutout()}else soon()};
for(const b of document.querySelectorAll('[data-brush]'))b.onclick=()=>{F.tool=F.tool===b.dataset.brush?'':b.dataset.brush;sync()};
$('phUndo').onclick=()=>{F.crop=null;cutout()};$('phReset').onclick=applyOn;$('phMode').onchange=cutout;
for(const i of ['phK','phSim','phLine','phSh','phCls'])$(i).oninput=()=>{sync();soon()};
function soon(){if(!F)return;clearTimeout(F.timer);const me=++job,f=F;
 if(!f.mask.some(v=>v)){f.draft=null;f.pending=false;setSvg($('phI'));$('phColors').replaceChildren();if(f.n)note('主体被擦空了，用“补回”涂上，或点“还原”。','err');sync();return}
 f.pending=true;sync();$('phI').classList.add('dim');
 f.timer=setTimeout(async()=>{try{const r=await api('/api/photo/build',{id:f.id,mask:enc(f.mask),colors:+$('phK').value,simplify:$('phSim').value/100,outline:$('phLine').checked,shadow:$('phSh').checked,class:$('phCls').value});
  if(me!==job)return;f.draft=r;f.recolor={};show(f);note(f.edited||!f.cutNote?'':f.cutNote,'warn')}
 catch(e){if(me!==job)return;f.draft=null;setSvg($('phI'));$('phColors').replaceChildren();note(e.message,'err')}
 f.pending=false;$('phI').classList.remove('dim');sync()},150)}
function show(f){const map={};for(const c of f.draft.colors)if(f.recolor[c.role])map[c.color.toLowerCase()]=f.recolor[c.role];
 setSvg($('phI'),f.draft.svg.replace(/#[0-9a-fA-F]{6}\b/g,x=>map[x.toLowerCase()]||x));
 $('phColors').replaceChildren(...f.draft.colors.map((c,i)=>swatch(f.recolor[c.role]||c.color,'颜色 '+(i+1),x=>{f.recolor[c.role]=x;show(f)})))}
$('phSave').onclick=async()=>{const f=F,name=$('phName').value.trim();$('phE').textContent='';
 if(!name){$('phE').textContent='给素材起个名字。';$('phName').focus();return}
 $('phSave').disabled=true;
 try{const h=$('phH').value.trim();const r=await api('/api/photo/save',{draft:f.draft.draft,name,aliases:$('phAlias').value.split(/[,，、\s]+/).filter(Boolean),class:$('phCls').value,faces:$('phFace').value,height:h?+h:null,palette:f.recolor});
  let rec=[];try{rec=JSON.parse(localStorage.getItem(KEY+'-made')||'[]')}catch(e){}try{localStorage.setItem(KEY+'-made',JSON.stringify([name,...rec.filter(x=>x!==name)].slice(0,200)))}catch(e){}
  const pick=!!sel;info=await api('/api/info');fresh=name;D.close();shelf();
  if(pick){$('edI').value=name;assign(name);say('已保存“'+name+'”，并用在了选中的位置。')}else say('已保存“'+name+'”。点“我的素材”里的它就能放进画面，也可以在“想画成什么”里直接写这个名字。')}
 catch(e){$('phE').textContent=e.message;sync()}};
