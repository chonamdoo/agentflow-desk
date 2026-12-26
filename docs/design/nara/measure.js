window.MEASURE=(root,where,dev)=>{
 const dr=root.querySelector('.drawer');if(dr)return MEASURE(dr,where,dev);
const out=[],F=root.getBoundingClientRect(),phone=!!root.closest('.phone')||root.matches('.phone');
const lab=e=>(e.innerText||e.getAttribute('aria-label')||'').replace(/\s+/g,' ').trim().slice(0,34);
const cls=e=>e.tagName.toLowerCase()+(typeof e.className=='string'&&e.className?'.'+e.className.trim().split(/\s+/).join('.'):'');
const add=(k,e,x)=>out.push([k,dev,where,cls(e)+' < '+(e.parentElement?cls(e.parentElement):''),lab(e),x]);
const skip='.pst i,.pst svg,.phs,.live,.sfc,.mock,.wbz,.kc,.stat,.lights,.pg>header';
const vis=c=>c.visibility!='hidden'&&c.display!='none'&&+c.opacity>0;
const clear=v=>v=='transparent'||/rgba\(.*, 0\)$/.test(v);
const painted=(e,c)=>!clear(c.backgroundColor)||c.backgroundImage!='none'||(c.boxShadow!='none'&&!/inset/.test(c.boxShadow.split('px')[0]));
const inS=(e,box)=>{for(let a=e;a&&a!=box;a=a.parentElement)if(/auto|scroll|hidden/.test(getComputedStyle(a).overflow))return 1;return 0};
const kids=box=>{const L=[];const w=document.createTreeWalker(box,NodeFilter.SHOW_TEXT|NodeFilter.SHOW_ELEMENT,{acceptNode:n=>n.nodeType==1&&(n.closest('svg')!=null&&n.tagName!='svg')?NodeFilter.FILTER_REJECT:NodeFilter.FILTER_ACCEPT});
 for(let n;n=w.nextNode();){if(n.nodeType==3){if(!n.data.trim())continue;const c=getComputedStyle(n.parentElement);if(!vis(c)||c.position=='absolute'&&n.parentElement!=box)continue;if(inS(n.parentElement,box))continue;const g=document.createRange();g.selectNodeContents(n);for(const r of g.getClientRects())if(r.width>1)L.push(['t',r,n.parentElement])}
  else if(n.tagName=='svg'||n.tagName=='IMG'){const r=n.getBoundingClientRect();if(r.width&&!inS(n.parentElement,box))L.push(['g',r,n])}}
 return L};
for(const e of root.querySelectorAll('*')){if(e.closest('svg')||e.closest(skip))continue;const c=getComputedStyle(e);if(!vis(c))continue;const r=e.getBoundingClientRect();if(r.width<2||r.height<2)continue;
 const rad=parseFloat(c.borderTopLeftRadius)||0;
 const bt=['Top','Right','Bottom','Left'].map(s=>parseFloat(c['border'+s+'Width'])||0),clip=/padding-box/.test(c.backgroundClip);
 const B=clip?{left:r.left+bt[3],right:r.right-bt[1],top:r.top+bt[0],bottom:r.bottom-bt[2]}:r;
 if(e.matches('i.sq,[role=checkbox]>i:first-child,[role=radio]>i:first-child')){const s=e.querySelector('svg');if(s){const p=[...s.querySelectorAll('path,polyline,circle')].map(x=>x.getBoundingClientRect());if(p.length){const L=Math.min(...p.map(q=>q.left)),R=Math.max(...p.map(q=>q.right)),T=Math.min(...p.map(q=>q.top)),D=Math.max(...p.map(q=>q.bottom)),dx=(L+R)/2-(r.left+r.right)/2,dy=(T+D)/2-(r.top+r.bottom)/2;if(Math.abs(dx)>1||Math.abs(dy)>1)add('체크 표시가 가운데 아님',e,dx.toFixed(1)+','+dy.toFixed(1));if(L<r.left||R>r.right||T<r.top||D>r.bottom)add('체크 표시가 칸 밖',e,'')}}}
 if(!(rad>0&&painted(e,c)))continue;
 if(/auto|scroll/.test(c.overflowX))continue;
 const L=kids(e);if(!L.length)continue;const T=L.filter(x=>x[0]=='t');
 const l=Math.min(...L.map(x=>x[1].left))-B.left,rr=B.right-Math.max(...L.map(x=>x[1].right)),t=Math.min(...L.map(x=>x[1].top))-B.top,b=B.bottom-Math.max(...L.map(x=>x[1].bottom));
 if(!T.length)continue;
 const hang=[e,...e.querySelectorAll('*')].some(x=>/pre-wrap/.test(getComputedStyle(x).whiteSpace))?5:0,btn=e.matches('button,.lk,.chip,.tag'),w=B.right-B.left,h=B.bottom-B.top;
 if(w<=26&&h<=26||e.matches('.num,.bdg')&&w<30){if(Math.abs(l-rr)>2)add('작은 표시 가운데 아님',e,l.toFixed(1)+'/'+rr.toFixed(1));continue}
 const min=btn?6:8;
 if(l<min-.5)add('왼쪽 여백 모자람',e,l.toFixed(1));
 if(rr<min-hang-.5&&!e.matches('.lk'))add('오른쪽 여백 모자람',e,rr.toFixed(1));else if(rr<3.5)add('오른쪽 여백 모자람',e,rr.toFixed(1));
 if(t<1||b<1)add('위아래 여백 모자람',e,t.toFixed(1)+'/'+b.toFixed(1));
 if(btn&&h<=60&&Math.abs(t-b)>3)add('위아래가 다름',e,t.toFixed(1)+'/'+b.toFixed(1));
 if(e.matches('.b')&&Math.abs(l-rr)>2)add('버튼 글 가운데 아님',e,l.toFixed(1)+'/'+rr.toFixed(1));
 if(e.matches('.me')&&Math.abs(l-parseFloat(c.paddingLeft))>2)add('말풍선 여백 다름',e,l.toFixed(1));
}
for(const e of root.querySelectorAll('button,.lk,.b,h2,h3,.tx,.rw')){if(e.closest(skip))continue;{const k=getComputedStyle(e);if(/column/.test(k.flexDirection)&&/flex/.test(k.display)||/grid/.test(k.display))continue}const g=[...e.querySelectorAll(':scope>svg')];if(!g.length)continue;const T=[];for(const n of e.childNodes){if(n.nodeType==3&&n.data.trim()){const q=document.createRange();q.selectNodeContents(n);T.push(...q.getClientRects())}else if(n.nodeType==1&&n.tagName!='svg'&&getComputedStyle(n).position!='absolute'){const w=document.createTreeWalker(n,NodeFilter.SHOW_TEXT);for(let y;y=w.nextNode();){if(!y.data.trim())continue;const q=document.createRange();q.selectNodeContents(y);const hid=getComputedStyle(y.parentElement).overflowX=='hidden',z=y.parentElement.getBoundingClientRect();T.push(...[...q.getClientRects()].map(v=>hid?new DOMRect(Math.max(v.left,z.left),v.top,Math.max(0,Math.min(v.right,z.right)-Math.max(v.left,z.left)),v.height):v))}}}
 const U=T.filter(q=>q.width>1);if(!U.length)continue;const tp=Math.min(...U.map(q=>q.top)),bo=Math.max(...U.map(q=>q.bottom));const lines=new Set(U.map(q=>Math.round(q.top/6))).size;
 for(const s of g){const q=s.getBoundingClientRect();if(!q.width)continue;const d=(q.top+q.bottom)/2-(tp+bo)/2;if(lines<=1&&Math.abs(d)>2)add('그림과 글 높이 어긋남',e,d.toFixed(1));for(const x of U)if(Math.min(x.right,q.right)-Math.max(x.left,q.left)>1&&Math.min(x.bottom,q.bottom)-Math.max(x.top,q.top)>1){add('그림이 글을 덮음',e,'');break}}}
const sc=root.matches('.f,.drawer')?root:root.closest('.f');if(sc.scrollWidth>sc.clientWidth+1)add('화면이 옆으로 넘침',sc,sc.scrollWidth+'>'+sc.clientWidth);
for(const e of root.querySelectorAll('.log,.list,.mid,.dock,.sheet,.side,.ask,.outs0')){if(e.scrollWidth>e.clientWidth+1&&getComputedStyle(e).overflowX!='visible')add('안쪽이 옆으로 넘침',e,e.scrollWidth+'>'+e.clientWidth)}
const edge=(e,end)=>{let R=null;for(const n of[e,...e.querySelectorAll('*')]){if(n.closest('svg')||n.closest(skip))continue;const c=getComputedStyle(n);if(!(parseFloat(c.borderTopLeftRadius)>0&&vis(c)&&painted(n,c)))continue;const q=n.getBoundingClientRect(),z=/padding-box/.test(c.backgroundClip)?1:0,r={left:q.left,right:q.right,width:q.width,top:q.top+z*parseFloat(c.borderTopWidth),bottom:q.bottom-z*parseFloat(c.borderBottomWidth)};for(let a=n.parentElement;a&&a!=e.parentElement;a=a.parentElement)if(/auto|scroll|hidden/.test(getComputedStyle(a).overflowY)){const z=a.getBoundingClientRect();r.top=Math.max(r.top,z.top);r.bottom=Math.min(r.bottom,z.bottom)}if(r.bottom-r.top<20||r.width<2)continue;if(!R||(end?r.bottom>R.bottom:r.top<R.top))R=r}return R};
for(const p of root.querySelectorAll('.log,.list,.sxb,.pgx,.ss,.acts,.foot>div,.outs0,.sdc')){const K=[...p.children].filter(e=>{const c=getComputedStyle(e);return vis(c)&&!/absolute|fixed|sticky/.test(c.position)&&e.getBoundingClientRect().height>1}).map(e=>[e,e.getBoundingClientRect(),painted(e,getComputedStyle(e))]);for(let n=1;n<K.length;n++){const[a,A,x]=K[n-1],[b,B,y]=K[n];const h=Math.min(A.right,B.right)-Math.max(A.left,B.left),v=Math.min(A.bottom,B.bottom)-Math.max(A.top,B.top);const lk=/(^| )(lk|sw)( |$)/;if(lk.test(a.className)||lk.test(b.className))continue;if(h>1&&v>1)add('형제가 겹침',b,cls(a)+' '+Math.round(h)+'x'+Math.round(v));else if(x&&y&&(h>1&&-v<4||v>1&&-h<4))add('사이가 붙음',b,cls(a)+' '+(h>1?-v:-h).toFixed(1));else if(h>1&&!(x&&y)){const P=[edge(a,1),edge(b,0)];if(P[0]&&P[1]&&Math.min(P[0].right,P[1].right)-Math.max(P[0].left,P[1].left)>1&&P[1].top-P[0].bottom<7.5)add('위아래 상자가 붙음',b,cls(a)+' '+(P[1].top-P[0].bottom).toFixed(1))}}}
for(const e of root.querySelectorAll('*')){if(e.closest('svg')||e.closest(skip))continue;const own=[...e.childNodes].some(n=>n.nodeType==3&&n.data.trim());if(!own)continue;const c=getComputedStyle(e);if(!vis(c))continue;const q=document.createRange();q.selectNodeContents(e);const R=[...q.getClientRects()].filter(x=>x.width>1);if(!R.length)continue;let a=e,sx=0,h=0;while(a&&a!=sc){const k=getComputedStyle(a);if(/auto|scroll/.test(k.overflowX))sx=1;if(k.overflowX=='hidden'&&k.textOverflow=='ellipsis')h=1;a=a.parentElement}if(sx||h)continue;const M=Math.max(...R.map(x=>x.right)),N=Math.min(...R.map(x=>x.left)),G=sc.getBoundingClientRect();if(M>G.right+1||N<G.left-1)add('글이 화면 밖',e,Math.round(M-G.right)+'/'+Math.round(G.left-N))}
return out};
window.MEASURE_ALL=(d,pre)=>{const o=[],s=()=>{reset();S.dev=d;S.tab='job';S.job='J05';S.mo=1;S.x0=1;pre&&pre()},run=w=>{const f=document.querySelector('.f');if(f)o.push(...MEASURE(f,w,d+'@'+innerWidth))};
for(const id of Object.keys(X)){s();HD.view(id);draw();run(id)}
SIT.forEach((x,n)=>{HD.sxgo(n);S.dev=d;draw();run('상황: '+x.t)});
for(const j in J)for(let m=0;m<J[j].mo.length;m++){s();S.job=j;S.mo=m;draw();run('대화 '+j+'.'+m)}
for(const v of ['and','web']){s();if(ph())break;S.lv=v;S.lw=1;HD.view('x_live');draw();run('넓은 실행 화면 '+v)}
return o};
