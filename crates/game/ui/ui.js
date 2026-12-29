// The game's page UI (the approved Documents/game-ui-preview.html). The game calls lnTake every frame for the commands
// made here, lnView every frame with the camera, lnState a few times a second with the numbers, and lnMap with the
// pixels of the corner map (see src/ui/bridge.rs).
(()=>{'use strict';
/* ---- icons: 12 x 12, # solid, + soft ---- */
const G={
satiety:'............|......####..|.....######.|....#######.|....#######.|....#######.|....######..|...######...|..++........|.++.........|+++.........|.+..........',
energy:'......###...|.....###....|....###.....|...###......|..########..|.....####...|....###.....|...###......|..###.......|.##.........|.#..........|............',
safety:'.#####+++++.|.#####+++++.|.#####+++++.|.#####+++++.|.#####+++++.|.#####+++++.|.#####+++++.|..####++++..|..####++++..|...###+++...|....##++....|............',
comfort:'.....##.....|....####....|...######...|..########..|.##########.|############|..########..|..###++###..|..###++###..|..###++###..|..###++###..|............',
social:'............|..##....++..|.####..++++.|.####..++++.|..##....++..|............|.####..++++.|#####..+++++|#####..+++++|#####..+++++|............|............',
toilet:'.....#......|....##......|....###.....|...#####....|..#######...|..+++++++...|.#########..|.##########.|.++++++++++.|############|############|.##########.',
walk:'............|............|......##....|......###...|.......###..|.##########.|.##########.|.......###..|......###...|......##....|............|............',
run:'............|.....##.....|.....###....|.++...####..|.......####.|+++.########|+++.########|.......####.|.++...####..|.....###....|.....##.....|............',
path:'............|.......####.|......######|......##..##|......##..##|......######|.......####.|.++.....##..|.++.........|....++......|.......++...|.......++...',
eat:'....####....|..########..|.########...|.#######....|#######..++.|######...++.|#######.....|.#######....|.########...|..########..|....####....|............',
attack:'.........###|........####|.......####.|......####..|.....####...|.+..####....|.++.###.....|..+++.......|...++++.....|.##..++.....|###.........|##..........',
sleep:'............|.....######.|........##..|.......##...|......##....|.....######.|.++++.......|...++.......|..++........|.++++.......|............|............',
mate:'.##.##......|#######.....|#######.....|.#####......|..###.++.++.|...#.+++++++|.....+++++++|......+++++.|.......+++..|........+...|............|............',
idle:'............|............|............|............|.##..##..##.|.##..##..##.|............|............|............|............|............|............',
male:'......######|........####|.......#####|......###.##|..#####...##|.##...##....|##.....##...|##.....##...|##.....##...|.##...##....|..#####.....|............',
female:'....####....|..##....##..|.##......##.|.##......##.|.##......##.|..##....##..|....####....|.....##.....|...######...|.....##.....|.....##.....|............',
eggs:'............|...##.......|..####..##..|..####.####.|...##..####.|........##..|..++........|.++++..##...|.++++.####..|..++..####..|.......##...|............',
play:'............|...##.......|...####.....|...######...|...########.|...########.|...######...|...####.....|...##.......|............|............|............',
pause:'............|..###..###..|..###..###..|..###..###..|..###..###..|..###..###..|..###..###..|..###..###..|..###..###..|............|............|............',
slower:'............|............|....##...##.|...##...##..|..##...##...|.##...##....|.##...##....|..##...##...|...##...##..|....##...##.|............|............',
faster:'............|............|.##...##....|..##...##...|...##...##..|....##...##.|....##...##.|...##...##..|..##...##...|.##...##....|............|............',
minus:'............|............|............|............|............|..########..|..########..|............|............|............|............|............',
plus:'............|............|.....##.....|.....##.....|.....##.....|..########..|..########..|.....##.....|.....##.....|.....##.....|............|............',
down:'............|............|............|.##......##.|..##....##..|...##..##...|....####....|.....##.....|............|............|............|............',
up:'............|............|............|.....##.....|....####....|...##..##...|..##....##..|.##......##.|............|............|............|............',
menu:'............|.##########.|.##########.|............|............|.##########.|.##########.|............|............|.##########.|.##########.|............',
world:'....####....|..##++++##..|.#++##++++#.|.#+####+++#.|#++####++++#|#+++##+++++#|#+++++###++#|#++++#####+#|.#+++####+#.|.#++++##++#.|..##++++##..|....####....',
find:'.....##.....|.....##.....|...######...|..##....##..|..#......#..|###..##..###|###..##..###|..#......#..|..##....##..|...######...|.....##.....|.....##.....',
list:'............|.##.+++++++.|.##.+++++++.|............|............|.##.+++++++.|.##.+++++++.|............|............|.##.+++++++.|.##.+++++++.|............',
bars:'............|.#########+.|.#########+.|............|............|.#####+++++.|.#####+++++.|............|............|.#######+++.|.#######+++.|............'};
(function(){const H='.###....###.|#####..#####|############|############|############|############|.##########.|..########..|...######...|....####....|.....##.....|............'.split('|'),C=[6,5,6,7,6,5,4,5,6,5,6,6];
 [0,0,4,99].forEach((lv,s)=>G['h'+s]=H.map((r,y)=>[...r].map((c,x)=>{if(c=='.')return c;if(s>1&&(x==C[y]||(s==3&&x==C[y]-1)))return '.';if(s==1)return y<3?'+':'#';if(s==0)return '#';return s==3?'#':y<6?'+':'#'}).join('')).join('|'));
 const L=on=>{let r=Array(12).fill('............');[3,2,1,0].forEach((l,k)=>{for(let j=0;j<2;j++)r[k*3+j]=on.includes(l)?'############':'++++++++++++'});return r.join('|')};
 G.lall=L([0,1,2,3]);G.low=L([0,1]);G.high=L([2,3])})();
const icon=(k,t)=>{const r=G[k].split('|');let a='',b='';r.forEach((s,y)=>{for(const m of s.matchAll(/#+|\++/g)){const d=`M${m.index} ${y}h${m[0].length}v1h-${m[0].length}z`;m[0][0]=='#'?a+=d:b+=d}});
 return `<svg class="i" viewBox="0 0 12 12" ${t?`role="img"><title>${t}</title>`:'aria-hidden="true">'}<path d="${a}" fill="currentColor"/><path d="${b}" fill="currentColor" opacity=".45"/></svg>`};

const SN={satiety:'Satiety',energy:'Energy',safety:'Safety',comfort:'Comfort',social:'Social',toilet:'Toilet'},STAT=Object.keys(SN);
const ACT={walk:'Walk',run:'Run',path:'Find a path',eat:'Eat',attack:'Attack',sleep:'Sleep',mate:'Socialize',toilet:'Poop',idle:'Idle'};
const HN=['Great','Middle','Not good','Almost dead'],KINDS=['minnow','carp','pike','snail','crayfish'];
const lim=(x,a,b)=>Math.max(a,Math.min(b,x)),esc=s=>String(s).replace(/[&<>"]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
let Z0=.1,Z1=16;const zt=z=>Math.log(z/Z0)/Math.log(Z1/Z0),tz=t=>Z0*(Z1/Z0)**t;
const IMG={};for(const k of KINDS){IMG[k]=new Image();IMG[k].src='sprites/'+k+'_0.png'}

const queue=[];let ui=null,state=null,zoom=4,layer=0,cam=[.5,.5,1,1],fpsO=false,wiO=false,nd=false;
const bg=document.createElement('canvas');
const send=(c,o)=>queue.push({c,...o});
window.lnTake=()=>queue.length?JSON.stringify(queue.splice(0)):'';
window.lnView=(x,y,w,h,z)=>{cam=[x,y,w,h];if(!ui)return;if(z!==zoom){zoom=z;ui.ctl()}ui.rect()};
window.lnMap=(w,h,px)=>{if(bg.width!==w||bg.height!==h){bg.width=w;bg.height=h}bg.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(px),w,h),0,0);ui?.rect()};
window.lnState=j=>{state=JSON.parse(j);[Z0,Z1]=state.zoom;layer=state.layer;if(!ui){document.querySelector('.load')?.remove();build()}else ui.show()};

const small=matchMedia('(max-width:1179px),(max-height:619px)');small.addEventListener('change',()=>{if(state)build()});
const put=(el,html)=>{if(el&&el._h!==html){el._h=html;el.innerHTML=html}};
const lvl=v=>v<30?'l':v<55?'m':'';

function build(){
 const mob=small.matches,el=document.createElement('div');document.querySelector('.g')?.remove();el.className='g '+(mob?'mob':'desk');document.body.append(el);
 const sl=(n,min)=>`<div class="p sl"><button data-a="${n}-" aria-label="${n} down">${icon('minus')}</button><div class="tr"><i></i><u></u><span data-${n}></span><input type="range" min="${min}" max="1" step="any" data-r="${n}" aria-label="${n}"></div><button data-a="${n}+" aria-label="${n} up">${icon('plus')}</button></div>`;
 el.innerHTML=`<div class="world"></div><div class="tl"><div class="mb p"><button data-a="menu" aria-label="Menu" aria-expanded="false">${icon('menu')}${mob?'':'Menu'}</button><div class="drop p" hidden><button data-a="new">New Run</button><button data-a="restart">Restart</button><button data-a="open">Open file</button></div></div>
 <div class="pb p"><button data-a="play"></button><button data-a="sp-" aria-label="Slower">${icon('slower')}</button><output class="num"></output><button data-a="sp+" aria-label="Faster">${icon('faster')}</button></div></div>
 <div class="fps p"><button data-a="fps"><span class="num"></span><b></b></button><dl hidden></dl></div>
 <div class="wi p"><button data-a="wi" aria-label="World info">${icon('world')}<span class="wt">World</span><span class="x">${icon('up')}</span></button><dl hidden></dl><canvas class="pg" width="206" height="48" hidden aria-label="Population over time"></canvas><div class="inf p" role="status" hidden></div></div>
 <div class="mapc">${sl('layer',-1)}<div class="map p"><canvas></canvas></div>${sl('zoom',0)}</div><div class="cp p" hidden></div>`;
 const $=s=>el.querySelector(s),cv=$('.world'),mp=$('.map canvas'),mx=mp.getContext('2d');let skel='';

 function ctl(){const z=zoom,l=layer,ls=(l>0?'+':l<0?'\u2212':'')+Math.abs(l).toFixed(1);
  put($('[data-layer]'),mob?ls:icon(l<0?'low':l>0?'high':'lall')+'Layer '+ls);put($('[data-zoom]'),(mob?'':'Zoom ')+'\u00d7'+(z<1?z.toFixed(2):z.toFixed(1)));
  [['layer',l,l>0?50:50+l*50,Math.abs(l)*50],['zoom',zt(z),0,zt(z)*100]].forEach(([n,x,a,b])=>{const r=$(`[data-r=${n}]`);if(!r._held)r.value=x;r.parentNode.querySelectorAll('i,u').forEach(i=>{i.style.left=a+'%';i.style.width=b+'%'})})}
 function rect(){if(!bg.width||!bg.height)return;const k=mob?2:3,W=bg.width*k,H=bg.height*k;if(mp.width!==W||mp.height!==H){mp.width=W;mp.height=H}
  mx.imageSmoothingEnabled=false;mx.drawImage(bg,0,0,W,H);const[x,y,w,h]=cam,a=lim((x-w/2)*W,0,W-4),b=lim((y-h/2)*H,0,H-4),c=lim((x+w/2)*W,4,W),d=lim((y+h/2)*H,4,H);mx.strokeStyle='#fff';mx.lineWidth=2;mx.strokeRect(Math.round(a)+1,Math.round(b)+1,Math.round(c-a)-2,Math.round(d-b)-2)}
 const bars=st=>STAT.map((k,i)=>`<div title="${SN[k]}">${icon(k,SN[k])}<div class="bar"><i></i></div></div>`).join('');
 const needs=l=>l.map(n=>`<div><div class="nc ${n.color?'':'self'}"${n.color?` style="background:${esc(n.color)}"`:''}>${icon(n.icon)}</div><div class="ur"><i></i></div><span>${esc(n.name)}</span></div>`).join('');
 function photo(s){const c=$('.photo canvas'),im=IMG[s.kind],x=c.getContext('2d');const paint=()=>{x.globalCompositeOperation='source-over';x.clearRect(0,0,32,32);if(!im||!im.naturalWidth){x.fillStyle=s.color;x.fillRect(8,8,16,16);return}
   x.drawImage(im,0,0);x.globalCompositeOperation='multiply';x.fillStyle=s.color;x.fillRect(0,0,32,32);x.globalCompositeOperation='destination-in';x.drawImage(im,0,0)};paint();if(im&&!im.complete)im.addEventListener('load',()=>{if(c.isConnected)paint()},{once:true})}
 function cp(){const c=$('.cp'),s=state.creature;c.hidden=!s;if(!s){skel='';return}
  if(skel!==s.id+nd){skel=s.id+nd;const sex=`<div class="bx">${icon(s.male?'male':'female',s.male?'Male':'Female')}</div>`,age=`<span class="num age">${mob?'<em>Age</em>':'Age: '}<span data-age></span> s</span>`,
    ph=`<button class="photo" data-a="find" aria-label="Find this creature: ${esc(s.title)}" title="${esc(s.title)}"><canvas width="32" height="32"></canvas>${icon('find')}</button>`,st=`<div class="st">${bars()}</div>`,ne='<div class="nd" tabindex="0" aria-label="Needs"></div>';
   c.innerHTML=mob?`<div class="who"><div class="a">${sex}${age}<div class="ac"></div></div></div><div class="left">${ph}<div class="hp"></div><button class="tog" data-a="nd">${icon(nd?'bars':'list')}${nd?'Stats':'Needs'}</button></div>${nd?ne:st}`
    :`${ph}<div class="who"><div>${sex}${age}</div><div class="hp"></div><div class="ac"></div></div>${st}${ne}`;photo(s)}
  $('[data-age]').textContent=s.age;
  put($('.hp'),`<div class="bx h${s.health}">${icon('h'+s.health,'Health: '+HN[s.health])}</div><div class="bx ${s.pregnant?'':'off'}">${icon('eggs',s.pregnant?'Pregnant':'Not pregnant')}</div>`);
  put($('.ac'),s.chain.map((a,i)=>`<div class="bx ${i?'':'now'}">${icon(a,(ACT[a]||a)+(i?'':' (now)'))}</div>`).join(''));
  c.querySelectorAll('.st .bar').forEach((b,i)=>{b.className='bar '+lvl(s.stats[i]);b.firstChild.style.width=s.stats[i]+'%'});
  put($('.nd'),needs(s.needs));c.querySelectorAll('.nd .ur i').forEach((b,i)=>{const u=s.needs[i].urgency+'%';b.style.height=u;b.style.setProperty('--v',u);b.parentNode.title='Urgency '+u})}
 const row=([n,v])=>`<dt>${n}</dt><dd class="num">${v}</dd>`;
 // Population over time: one point per sim second, thinned to every other point past 300; a restart (time going back) clears it.
 const pop=[];let infT=-1e9,infC='';
 function popAdd(t,p){if(pop.length&&t<pop[pop.length-1][0])pop.length=0;if(!pop.length||t>pop[pop.length-1][0]){pop.push([t,p]);if(pop.length>300)for(let i=1;i<pop.length;i++)pop.splice(i,1)}}
 function popDraw(c){const g=c.getContext('2d'),W=c.width,H=c.height;g.clearRect(0,0,W,H);if(pop.length<2)return;const st=getComputedStyle(c),t0=pop[0][0],t1=pop[pop.length-1][0],max=Math.max(1,...pop.map(q=>q[1]));
  g.strokeStyle=st.getPropertyValue('--line').trim()||'#555';g.lineWidth=1;g.beginPath();g.moveTo(0,H-.5);g.lineTo(W,H-.5);g.stroke();
  g.strokeStyle=st.getPropertyValue('--good').trim()||'#6c6';g.lineWidth=2;g.beginPath();pop.forEach(([t,p],i)=>{const x=(t-t0)/Math.max(1,t1-t0)*(W-2)+1,y=H-2-p/max*(H-6);i?g.lineTo(x,y):g.moveTo(x,y)});g.stroke();
  g.fillStyle=st.getPropertyValue('--muted').trim()||'#aaa';g.font='10px sans-serif';g.fillText(String(max),2,10)}
 function show(){const s=state,b=$('[data-a=play]');put(b,icon(s.paused?'play':'pause'));b.setAttribute('aria-label',s.paused?'Play':'Pause');$('.pb output').textContent='\u00d7'+s.speed;
  $('.fps').classList.toggle('open',fpsO);$('.fps button').setAttribute('aria-expanded',fpsO);put($('.fps b'),icon(fpsO?'up':'down'));$('.fps .num').textContent=mob?s.fps+' fps':'FPS: '+s.fps;const f=$('.fps dl');f.hidden=!fpsO;if(fpsO)put(f,s.systems.map(([n,v])=>row([n,v.toFixed(1)+' ms'])).join('')+row(['Sprites',s.sprites])+row(['Materials',s.materials])+row(['New materials',s.new_materials]));
  $('.wi').classList.toggle('open',wiO);$('.wi button').setAttribute('aria-expanded',wiO);$('.wt').hidden=$('.wi .x').hidden=!wiO;const w=$('.wi dl');w.hidden=!wiO;if(wiO)put(w,[['Time',`${s.time/60|0}:${String(s.time%60).padStart(2,'0')}`],['Population',s.population],['Births',s.births],['Deaths',s.deaths]].map(row).join(''));
  // Infection tag: shown while a bacteria lives, and at least 3 s of real time, so a short one at x4 is seen.
  if(s.infection){infT=performance.now();infC=s.infection}const inf=$('.wi .inf'),on=performance.now()-infT<3000;inf.hidden=!on;if(on)put(inf,`<b>Bacteria infection</b><span>${infC==='slow'?'low FPS':'crowded pond'}</span>`);
  popAdd(s.time,s.population);const pg=$('.wi .pg');pg.hidden=!wiO;if(wiO)popDraw(pg);
  if(s.notice)note(s.notice);ctl();cp()}
 const menu=o=>{$('.drop').hidden=!o;$('[data-a=menu]').setAttribute('aria-expanded',o)};
 function dlg(n){const d=document.createElement('div');d.className='dlg';d.innerHTML=`<div class="p" role="dialog" aria-modal="true" aria-label="${n?'New run':'Restart'}"><h4>${n?'Start a new run?':'Restart this run?'}</h4><p>${n?'A new world is made from a random seed. The current run is lost.':'The world starts again from time 0 with the same seed.'}</p><div><button data-a="no">Cancel</button><button class="go" data-a="${n?'newyes':'resyes'}">${n?'New Run':'Restart'}</button></div></div>`;el.append(d);d.querySelector('button').focus()}
 const shut=()=>$('.dlg')?.remove();
 // Menu > Open file: a settings JSON; the game checks it and restarts with it, or sends back an error (state.notice).
 function pick(){const f=document.createElement('input');f.type='file';f.accept='.json,application/json';f.onchange=async()=>{const x=f.files[0];if(x)send('open_file',{text:await x.text()})};f.click()}
 function note(m){shut();const d=document.createElement('div');d.className='dlg';d.innerHTML=`<div class="p" role="alertdialog" aria-modal="true" aria-label="Open file failed"><h4>Could not open the file</h4><p></p><div><button class="go" data-a="no">OK</button></div></div>`;d.querySelector('p').textContent=m;el.append(d);d.querySelector('button').focus()}
 const setL=x=>{layer=Math.abs(x)<.05?0:lim(Math.round(x*100)/100,-1,1);send('layer',{v:layer});ctl()},zoomAt=(z,x,y)=>{zoom=lim(z,Z0,Z1);send('zoom',{z:zoom,x,y});ctl()};
 const A={menu:()=>menu($('.drop').hidden),new:()=>dlg(true),restart:()=>dlg(false),no:shut,open:pick,newyes:()=>send('new_run',{seed:crypto.getRandomValues(new Uint32Array(1))[0]}),resyes:()=>send('restart'),play:()=>send('play'),'sp-':()=>send('speed',{d:-1}),'sp+':()=>send('speed',{d:1}),
  'layer-':()=>setL(layer-.1),'layer+':()=>setL(layer+.1),'zoom-':()=>zoomAt(zoom/1.25,0,0),'zoom+':()=>zoomAt(zoom*1.25,0,0),fps:()=>{fpsO=!fpsO;show()},wi:()=>{wiO=!wiO;show()},nd:()=>{nd=!nd;cp()},find:()=>send('find')};
 el.addEventListener('click',e=>{const b=e.target.closest('[data-a]');if(!b)return;if(b.dataset.a!=='menu')menu(false);A[b.dataset.a]?.()});
 el.addEventListener('input',e=>{const r=e.target,n=r.dataset.r;r._held=true;if(n==='layer')setL(+r.value);if(n==='zoom')zoomAt(tz(+r.value),0,0)});
 el.addEventListener('change',e=>{e.target._held=false;ctl()});
 // World: drag, click, wheel, two fingers.
 let dr=null,pn=null;const pt=new Map(),mid=(x,y)=>({x:x-innerWidth/2,y:y-innerHeight/2}),pz=()=>{const[a,b]=[...pt.values()];return{d:Math.hypot(a.x-b.x,a.y-b.y)||1,...mid((a.x+b.x)/2,(a.y+b.y)/2)}};
 cv.onpointerdown=e=>{pt.set(e.pointerId,{x:e.clientX,y:e.clientY});cv.setPointerCapture(e.pointerId);menu(false);if(pt.size===2){dr=null;pn=pz()}else if(pt.size===1)dr={x:e.clientX,y:e.clientY,lx:e.clientX,ly:e.clientY,m:false}};
 cv.onpointermove=e=>{if(!pt.has(e.pointerId))return;pt.set(e.pointerId,{x:e.clientX,y:e.clientY});
  if(pt.size===2&&pn){const n=pz();send('pan',{x:n.x-pn.x,y:n.y-pn.y});zoomAt(zoom*n.d/pn.d,n.x,n.y);pn=n;return}
  if(!dr)return;if(!dr.m&&Math.hypot(e.clientX-dr.x,e.clientY-dr.y)>6)dr.m=true;if(dr.m){send('pan',{x:e.clientX-dr.lx,y:e.clientY-dr.ly});dr.lx=e.clientX;dr.ly=e.clientY}};
 cv.onpointerup=e=>{if(dr&&!dr.m)send('click',{...mid(e.clientX,e.clientY),r:e.pointerType==='mouse'?12:24});pt.delete(e.pointerId);dr=pn=null};
 cv.onpointercancel=e=>{pt.delete(e.pointerId);dr=pn=null};
 cv.addEventListener('wheel',e=>{e.preventDefault();const m=mid(e.clientX,e.clientY);zoomAt(zoom*Math.exp(-lim(e.deltaY*(e.deltaMode?33:1),-200,200)*.002),m.x,m.y)},{passive:false});
 const go=e=>{const b=mp.getBoundingClientRect();send('go',{x:lim((e.clientX-b.left)/b.width,0,1),y:lim((e.clientY-b.top)/b.height,0,1)})};mp.onpointerdown=e=>{mp.setPointerCapture(e.pointerId);go(e)};mp.onpointermove=e=>{if(e.buttons)go(e)};
 ui={ctl,rect,show,menu,shut,zoomAt,el};show();rect()}

addEventListener('keydown',e=>{if(!ui||e.ctrlKey||e.metaKey||e.altKey)return;const k=e.key.toLowerCase();if(k==='escape'){ui.menu(false);ui.shut();return}
 if(ui.el.querySelector('.dlg')||e.target.matches?.('input,.nd'))return;const P={arrowleft:[80,0],a:[80,0],arrowright:[-80,0],d:[-80,0],arrowup:[0,80],w:[0,80],arrowdown:[0,-80],s:[0,-80]}[k];
 if(P){send('pan',{x:P[0],y:P[1]});e.preventDefault()}else if(k==='+'||k==='=')ui.zoomAt(zoom*1.25,0,0);else if(k==='-')ui.zoomAt(zoom/1.25,0,0);else if(k==='home')send('fit');else if(k===' '&&!e.target.matches?.('button')){send('play');e.preventDefault()}});
document.addEventListener('contextmenu',e=>e.preventDefault());
})();
