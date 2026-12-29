const PK=['out','todo','diff','links','files','live','side','sent','cal','num','hist','info']
const botDefaults=()=>({'botPause/law':true})
const Z={v:botDefaults(),al:null,VS:[]}
const esh=x=>String(x).replace(/"/g,'&quot;')
const esq=x=>esh(String(x).replace(/&/g,'&amp;').replace(/</g,'&lt;'))
const reg=o=>Z.VS.push(o)-1
const val=(k,d)=>k in Z.v?Z.v[k]:d
const sh=(p,s,h,c='',t='div',x='')=>pt(p,h,c,t,`data-shape="${s}" ${x}`)
const R=(ic,t,sub,v,a,k)=>C.row(ic?(ic[0]=='<'?ic:i(ic,20)):'',t,sub,v,a,k)
const ME='<b>나</b>'
const SPN='<i class="spin" role="img" aria-label="진행 중"></i>'
const LK=lk
const FOLD=h=>/^(직접 주소 붙여넣기|더 (정하기|하기|보기|켜고 끄기|찾아보기|있는 메신저)|다른 메신저|멈춘 뒤|자세히|한눈에|맡긴 일|다른 곳에서|직접 정하기|토큰 아끼기|작은 일을 맡기기|한도|확인|지키기|실행하는 일|도구마다|상태|붙이기|오간 것)$/.test(h)
const openKey=(h,sh=S.sheet)=>'more '+(!ph()&&S.setOpen?S.setPage:S.at)+' '+sh+' '+h
const sec=(h,x,b)=>h&&FOLD(h)&&!S.xall?(k=>sh('row','묶음',`<button class="rw fold" data-part="row" data-shape="펼치는 줄" data-a="open:${k}" aria-expanded="${!!S.open[k]}"><span class="tx"><b>${h}</b></span>${i(S.open[k]?'d':'r',16)}</button>${S.open[k]?x:''}`,'ss fd','section'))(openKey(h)):sh('row','묶음',`${h||b?`<div class="sh3"><h3>${h}</h3>${b||''}</div>`:''}${x}`,'ss','section')
const G=(h,L,b)=>sec(h,L.map(x=>Array.isArray(x)?R(...x):x).join(''),b)
const IT=L=>sh('row','버튼 달린 줄',L.map(x=>li0(...x)).join(''),'rws')
const al=(t,b,ok,done,run)=>'al:'+reg({t,b,ok,done,run})
const AC=(...L)=>sh('ask','버튼',L.join(''),'acts')
const go1=(a,t)=>AC(act(a,t,'p'))
const FCT=L=>sh('num','이름과 값',kv(L),'fct')
const TX=(t,v='')=>sh('msg',v=='caption'?'작은 글':/^h/.test(v)?'제목 글':'안내 글',t,'a-t '+v,'p')
const say=t=>TX(t)
const CP=t=>TX(t,'caption')
const EG=(L,b)=>sh('input','예시 글',L.map(t=>lk('eg:'+esq(t),t)).join('')+(b||''),'eg')
const pc=()=>ph()?sh('note','보기만',`${i('pc',16)}컴퓨터에서 바꿀 수 있어요. 여기서는 볼 수만 있어요.`,'pcn','p'):''
const HR=(ic,t,b,L)=>ic?sh('head','얼굴 머리',`${ic}<div><b>${t}</b><p>${b}</p></div>`,'bd'):sh('head','큰 머리',`<h2>${t}</h2>${b?`<p>${b}</p>`:''}${(L||[]).join('')}`,'wel')
const CK=(t,L,many)=>{if(L.some(x=>x[1].startsWith('zv:'))){const k='ck/'+t+L.map(x=>x[2]).join('/'),v=val(k,L.flatMap((x,n)=>x[0]?[n]:[]));L=L.map((x,n)=>[v.includes(n),'ck:'+reg({k,n,many,v}),...x.slice(2)])}return sh('pick',many?'여러 개 고르기':'하나 고르기',`${t?`<legend>${t}</legend>`:''}${L.map(([on,a,l,s,ic])=>`<button role="${many?'checkbox':'radio'}" aria-checked="${!!on}" data-a="${a}"><i class="${many?'sq':''}">${on?i('ok',16):''}</i>${ic||''}<span>${l}${s?`<small>${s}</small>`:''}</span></button>`).join('')}`,'a-c','fieldset')}
const FI=(l,x)=>sh('form','적는 칸',`<span>${l}</span>${x}`,'a-f','label')
const fld=(l,p,k,big)=>FI(l,big?`<textarea data-z="${k||l}" placeholder="${p}">${esq(val(k||l,''))}</textarea>`:`<input data-z="${k||l}" placeholder="${p}" value="${esq(val(k||l,''))}">`)
const seg=(k,L)=>{const c=val(k,L[0]);return sh('pick','나눠 보기',L.map(x=>`<button data-a="zv:${k}:${x}" aria-pressed="${c==x}">${x}</button>`).join(''),'sgm')}
const PB=(l,x)=>sh('num','막대',`<span>${l}</span><div class="br"><i style="width:${x}%"></i></div>`,'a-p')
const BX=(k,h)=>k=='row'?`<div class="a-row ${h.length>2?'gr':''}">${h.join('')}</div>`:k=='list'?`<ul class="a-list">${h.map(x=>`<li>${x}</li>`).join('')}</ul>`:`<div class="a-col">${h.join('')}</div>`
const OL=(ic,t,a)=>sh('out','한 줄 결과',`<span>${i(ic,20)}</span><em>${t}</em>`,'a-m','button',`data-a="${a}"`)
const FS=(h,L,o={})=>{const ro=o.pc&&ph();return sec(h,sh('form','설정 줄',L.map(([l,d,op,s])=>{const k=(o.k||S.at)+'/'+h+'/'+l,v=val(k,d),tx=`<span class="tx"><b>${l}</b>${s?`<small>${s}</small>`:''}</span>`;return typeof d=='boolean'?`<div class="rw fr2">${tx}<button class="sw" role="switch" aria-checked="${v}" aria-label="${esq(l)}" ${ro?'disabled':''} data-a="tg:${reg({k,v})}"><i></i></button></div>`:ro||!op?`<div class="rw fr2">${tx}<em class="num">${v}</em></div>`:typeof op=='string'?`<button class="rw fr2" data-a="${op}">${tx}<em class="num">${v}</em>${i('r',16)}</button>`:`<button class="rw fr2" data-a="vs:${reg({k,l,op,v})}">${tx}<em class="num">${v}</em>${i('r',16)}</button>`}).join(''),'fs0'))}
const limS=k=>{const[w,n,s]=LIM[k];return`${w} · ${n?`${n}% 남음`:'<span class="wn">0% 남음</span>'} · ${untl(s)} 뒤 초기화`}
const limN=(k,t)=>{const[w,n,s]=LIM[k];return[[t,w].filter(Boolean).join(' '),`${n}% 남음`,`${untl(s)} 뒤 초기화<br>${LIMT}에 잼`,n,n?'':'wn']}
const cnv=v=>{const m=v=='lost'?'연결이 끊겼어요':`${hostR().hostName||'컴퓨터'}에 다시 연결하는 중`;return sh('note','끊김 한 줄',`${v=='lost'?i('cloud',16):SPN}<span title="${esq(m)}">${esc(m)}</span><time class="num">14:52까지 받음</time>${v=='lost'?lk('cnr','다시 연결'):''}`,'cnl','div','role="status"')}
const cnl=()=>dis()?cnv(S.cd):''
const TR=(L,cur,bad)=>C.flow(L,cur,bad)
C.find=t=>sh('pick','찾기 칸',`${i('search',16)}<input placeholder="${t}" aria-label="${t}">`,'sk0','label')
V.qr=()=>sh('view','찍는 그림',i('qr',44),'qr')
V.txt=L=>sh('view','글',`<div class="dc">${L.map(([h,p])=>`<h3>${h}</h3><p>${p}</p>`).join('')}</div>`,'vw')
V.md=L=>V.doc(L.map(([h,p])=>`<h3>${h}</h3><p>${p}</p>`).join(''))
V.code=L=>V.wrap('diff',`<pre>${L.map((x,n)=>`<span class="cd"><i>${n+1}</i>${esc(x)}</span>`).join('')}</pre>`)
const WEB=`<svg viewBox="0 0 360 240" class="wsv" aria-label="운동 기록 앱 화면"><rect width="360" height="240" fill="#fff"/><text x="20" y="40" font-size="18" font-weight="600" fill="#151517">오늘의 운동</text>${[64,104,144].map((y,n)=>`<rect x="20" y="${y}" width="${[320,320,190][n]}" height="28" rx="8" fill="#ececf0"/>`).join('')}<rect x="20" y="192" width="96" height="32" rx="10" fill="#151517"/><text x="68" y="213" font-size="13" text-anchor="middle" fill="#fff">저장</text></svg>`
const CL='claude',CX='codex',AG='agy',OW='own'
const CD=[['','보통'],['empty','비었을 때'],['load','불러오는 중'],['fail','실패'],['off','다시 연결하는 중'],['lost','끊김']]
const EMP={ask:['정할 것이 없어요. 생기면 여기에 모이고 알림으로도 알려요.'],asksift:['정할 것이 없어요.'],askold:['아직 확인한 것이 없어요.'],pj:['아직 프로젝트가 없어요. 코딩이 아닌 일도 하나로 묶을 수 있어요.','프로젝트 추가','go:pjadd'],pjold:['보관한 프로젝트가 없어요.'],work:['진행 중인 작업이 없어요.','일 맡기기','go:new'],gh:['열린 PR과 이슈가 없어요.','일 맡기기','go:new'],review:['아직 검토한 것이 없어요.'],pjfile:['아직 파일이 없어요.','일 맡기기','go:new'],self:['아직 배운 것이 없어요. 일하면서 자동으로 모여요.','직접 적기','sheet:n_selfadd'],fac:['할 일이 없어요. 넣거나 찾아보게 할 수 있어요.','할 일 넣기','sheet:n_facadd'],find:['검색 결과가 없어요. 다른 말로 찾아보세요.'],old:['보관한 대화가 없어요.'],bots:['아직 봇이 없어요. 반복되는 일을 맡겨 보세요.','봇 만들기','go:botadd'],sc:['예약이 없어요.','예약 만들기','go:scadd'],skill:['쓰는 스킬이 없어요.','스킬 만들기','sheet:n_skadd'],live:['열어 둔 화면이 없어요.','브라우저 열기','go:live1'],qa:['확인할 것이 없어요.','요청 만들기','sheet:n_qaadd'],studio:['아직 만든 것이 없어요.','틀 고르기','toast:틀을 보여 줘요'],inc:['문제가 없어요.','문제 알리기','sheet:n_incadd'],use:['아직 사용 기록이 없어요. 일을 맡기면 여기에 쌓여요.'],useby:['아직 사용 기록이 없어요.'],quality:['아직 끝난 일이 없어요.'],bell:['새 알림이 없어요.'],acct:['연결된 AI가 없어요. 하나만 있으면 시작할 수 있어요.','계정 추가','go:acctadd'],keys:['넣어 둔 비밀 값이 없어요.'],conn:['연결된 서비스가 없어요.','서비스 연결','go:connr'],connr:['연결된 커넥터가 없어요.','커넥터 넣기','toast:연결할 서비스를 골라 주세요'],mcp:['MCP 서버가 없어요.','찾아 넣기','toast:온라인 목록을 불러와요'],dev:['연결된 기기가 없어요.','기기 연결하기','go:pair'],b_mem:['아직 기억한 것이 없어요.'],b_skill:['쓰는 스킬이 없어요.','스킬 넣기','go:skill'],b_run:['아직 한 일이 없어요.','지금 실행하기','toast:지금 실행해요'],b_dash:['한 번 실행하면 숫자가 나와요.','지금 실행하기','toast:지금 실행해요'],b_link:['연결된 서비스가 없어요.','연결 추가하기','go:conn'],b_back:['아직 백업이 없어요.','지금 백업하기','toast:백업했어요'],bak:['아직 백업이 없어요.','지금 백업하기','toast:백업했어요'],hook:['훅이 없어요.'],wf:['직접 만든 워크플로가 없어요. 처음부터 있는 것 7개는 바로 쓸 수 있어요.','워크플로 만들기','sheet:n_wfadd'],modlist:['쓸 수 있는 모델이 없어요.','계정 추가','go:acctadd'],botall:['아직 봇이 없어요.','봇 만들기','go:botadd']}
const LOADS=k=>k in EMP||/^(x_|pr1|issue1|work1|file1|b_|sc1|qa1|inc1|srv|upd|acct1|dev1|ssh|feat)/.test(k)
