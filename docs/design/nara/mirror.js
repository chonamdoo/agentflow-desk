P.rotate='M4 10V5h5M4 5l3 3m13 6v5h-5m5 0-3-3M2 14l8 8 12-12-8-8Z'
P.power='M12 2v9M6.5 5.5a9 9 0 1 0 11 0'
const LVI={web:'globe',ios:'phone',and:'phone'},LVN=['and','ios','web']
const mcu=()=>S.lv in LV?S.lv:'and'
const opn=()=>S.mdv||(DRV()?[mcu()]:[])
const opl=()=>{const L=opn();return L.includes(mcu())?L:[mcu(),...L]}
const mon=()=>S.at=='chat'&&!S.cd&&opn().length>0
const mst=()=>S.cd=='off'?'re':S.cd=='lost'?'off':S.mc
const mro=()=>S.mp=='ro'
const MTX=()=>{const n=opn().length,d=lvD()[1];return S.mc=='re'?`다시 연결하는 중 · ${d}`:S.mc=='off'?`실행 화면 끊김 · ${d}`:n>1?`기기 ${n}대 열림`:d}
const PST=()=>mon()&&(ph()||S.pan!='live')?sh('view','열린 기기',`${i(opn().length>1?'phone':LVI[mcu()],18)}<span>${MTX()}</span>`,`device-pill ${ph()?'mch':'pst'}`,'button',`data-a="${ph()?'mir:1':'pan:live'}" aria-label="${MTX()}, 실행 화면 열기"`):''
const WEBM=()=>`<svg viewBox="7 7 166 366" class="phs" role="img" aria-label="Chrome에서 도는 운동 기록 앱"><rect x="7" y="7" width="166" height="366" fill="#fff"/><rect x="7" y="7" width="166" height="34" fill="#ececf0"/><rect x="15" y="14" width="150" height="20" rx="10" fill="#fff"/><text x="90" y="28" font-size="10" text-anchor="middle" fill="#55555b">localhost:5173</text><text x="20" y="72" font-size="15" font-weight="600" fill="#151517">오늘의 운동</text>${[88,126,164].map((y,n)=>`<rect x="20" y="${y}" width="140" height="28" rx="8" fill="#ececf0"/><rect x="30" y="${y+10}" width="${[64,48,72][n]}" height="8" rx="4" fill="#c9c9d0"/>`).join('')}<rect x="20" y="322" width="140" height="34" rx="10" fill="#151517"/><text x="90" y="344" font-size="13" text-anchor="middle" fill="#fff">저장</text>${S.me||mro()||mst()?'':'<circle class="tap" cx="118" cy="340" r="11"/>'}</svg>`
const oriented=(k,screen,w,h)=>S.rotated==k&&screen.startsWith('<svg')?`<svg class="phs" viewBox="0 0 ${h} ${w}"><g transform="translate(${h} 0) rotate(90)">${screen.replace('class="phs"',`width="${w}" height="${h}"`)}</g></svg>`:screen
const MSC=k=>k=='web'?WEBM():PHN(k).replace('0 0 180 380','7 7 166 366')
const mkind=()=>{const s=mst();return s=='re'?'연결 중':s?'끊김':mro()?'보기만':''}
const MHD=m=>{
const k=mcu(),d=LV[k],pip=m=='pip',off=mst()?'disabled':''
const b=(a,ic,t,x='')=>`<button class="ib" data-a="${a}" aria-label="${t}" ${x}>${i(ic,pip?16:20)}</button>`
const home=mro()?'':b('mky:home','home',pip?'홈':'기기 홈',off)
if(pip){
const nm=`<span><b>${d[1]}</b><small>${mkind()||d[2].split(' ').pop()}</small></span>`
const pick=!mro()||opl().length>1?`<button class="mnm" data-a="mm:sw" aria-expanded="${S.mm=='sw'}" aria-label="기기 바꾸기, 지금 ${d[1]}">${nm}${i('d',16)}</button>`:`<div class="mnm">${nm}</div>`
return sh('head','실시간 화면 머리',pick+home+(mro()||k=='ios'?'':b('mky:back','back','뒤로',off))+b('pan:live','big','옆 칸에서 크게 보기')+b('pm','d','작은 화면 접기','aria-expanded="true"')+b('px','x','작은 화면 닫기'),'mhd h-pip')+MMN(true)
}
const more=b('mm:more','dots','기기 옵션',`aria-expanded="${!!S.mm}"`)
return sh('head','미러링 바',b(m=='full'?'mir:0':m=='detail'?'go:live':'pan:','x','닫기')+`<b class="device-name">${d[1]}</b>`+home+more,'mhd mbar h-'+m)+MMN(false)
}
const mrow=(ic,t,a,end='',x='')=>pt('row',`<i class="ld">${i(ic,20)}</i><span class="tx"><b>${t}</b></span>${end}`,'rw','button',`data-a="${a}" ${x}`)
const MMN=pip=>{
if(!S.mm)return''
const L=opl(),more=S.mm=='more',choices=pip&&!mro()?[...L,...LVN.filter(k=>!L.includes(k))]:L
const devices=choices.map(k=>{
const on=k==mcu(),name=`${LV[k][1]} (${LV[k][2].split(' ')[0]})`
return mrow(LVI[k],name,'mlv:'+k,on?i('ok',18):L.includes(k)?'':k=='web'?'열기':'켜기',`aria-current="${on}"`)
}).join('')
const actions=[['refresh','화면 새로고침','refresh'],['grid','앱 전환','apps'],['rotate','화면 회전','rotate'],['power','기기 종료','stop']]
const options=mrow('phone','기기 전환','mm:sw',i('r',16))+(mro()?'':actions.map(([ic,t,a])=>mrow(ic,t,'mky:'+a,'',mst()?'disabled':'')).join(''))
return sh('pick','작은 메뉴',more?options:(pip?'':mrow('back','기기 목록','mm:more'))+devices,`mmn m-${S.mm}${pip?'':' mirror-menu'}`,'div',`role="group" aria-label="${more?'기기 옵션':'기기 목록'}"`)
}
const MST=btn=>{const s=mst(),row=(ic,t,x,b)=>`${ic}<span class="tx"><b>${t}</b>${x?`<small>${x}</small>`:''}</span>${b||''}`,was='14:52까지 받은 화면이에요';return s?sh('note','끊김 한 줄',s=='re'?row(SPN,'다시 연결하는 중',was):row(i('cloud',20),'연결이 끊겼어요',was,act('mrc','다시 연결')),'mst','div','role="status"'):mro()?sh('note','보기만',row(i('shield',20),'보기만 할 수 있어요','조작은 허용한 컴퓨터에서 해요'),'mst'):sh('view','다루는 이',row(S.me?ME0:logo('claude'),S.me?'내가 다루는 중':`${wn('claude')}가 다루는 중`,'',btn?S.me?(ph()?`<button class="ib" data-a="mtx:1" aria-label="글자 입력">${i('edit',20)}</button>`:'')+act('lme','돌려주기'):act('lme','넘겨받기'):''),'mst')}
const ME0=`<i class="ld"><b>나</b></i>`
const MCV=(k,a,t)=>`<div class="mrc"><button class="mcv c-${k} ${S.rotated==k?'rotated':''} ${mst()?'lost':''}" data-a="${a}" aria-label="${LV[k][1]} ${t}" ${mst()&&a=='mtp'?'disabled':''}>${oriented(k,MSC(k),166,366)}</button></div>`
const MIR=()=>{const k=mcu();return pt('sheet',MHD('full')+sh('view','실시간 화면',MCV(k,'mtp','화면'),'mrv')+(S.mt&&!mro()&&!mst()?sh('form','적는 칸',`<input data-z="mirt" value="${esq(val('mirt',''))}" placeholder="${LV[k][1]}에 넣을 글" aria-label="${LV[k][1]}에 넣을 글">${act('mtg','넣기')}<button class="ib" data-a="mtx:0" aria-label="글자 입력 닫기">${i('d',20)}</button>`,'mst mti'):MST(1)),'ovr mir','div',`role="dialog" aria-modal="true" aria-label="실행 화면 ${LV[k][1]}" data-shape="덮는 화면"`)}
const mts=k=>!opn().includes(k)?mro()||mst()?'꺼짐':k=='web'?'눌러서 열기':'눌러서 켜기':mkind()||(k==mcu()?S.me?'내가 다루는 중':'AI가 다루는 중':'열림')
const MTL=()=>`<div class="mtg" role="group" aria-label="실행 화면 고르기">${LVN.map(k=>{const on=opn().includes(k),t=mts(k);return sh('view','실행 화면 타일',`<span class="mrc"><span class="mcv c-${k} ${on?mst()?'lost':'':'none0'}">${on?k==mcu()?MSC(k):MSC(k).replace(/<circle class="tap"[^>]*>/,''):i(LVI[k],24)}</span></span><b>${LV[k][1]}</b><em>${t}</em><small>${LV[k][2]}</small>`,'mtl '+(on?'on':''),'button',`data-a="mop:${k}" aria-label="${LV[k][1]}, ${LV[k][2]}, ${t}" ${!on&&(mro()||mst())?'disabled':''}`)}).join('')}</div>`
const MTC=()=>mro()?'화면을 누르면 전체 화면으로 볼 수 있어요. 조작은 허용한 컴퓨터에서 해요.':'화면을 누르면 전체 화면으로 열려요. 기기 홈과 기기 옵션은 거기서 써요.'
const mcl=()=>{S.mir=0;S.mm='';S.mt=0}
const mtk=t=>{const w=!S.me;S.me=1;toast(t+(w?'. 이제 내가 다뤄요':''))}
const MHN={
mir:v=>{mcl();if(+v){S.sheet='';if(ph())S.mir=1;else to('x_live')}},
mm:v=>{S.mm=S.mm==v?'':v},
mlv:k=>{if(k!=mcu())S.me=0;S.mdv=[...new Set([...opl(),k])];S.lv=k;S.mt=0;S.lw=0;S.mm=''},
mop:k=>{if(k!=mcu())S.me=0;S.mdv=[...new Set([...opn(),k])];S.lv=k;S.mm='';S.mt=0;S.sheet='';S.mir=1},
mky:k=>{
if(mro()||mst())return
if(k=='stop'){
S.mdv=opn().filter(v=>v!=mcu())
S.me=0;S.mt=0;S.lw=0
if(S.rotated==mcu())S.rotated=''
if(S.mdv.length)S.lv=S.mdv[0]
else if(ph())mcl()
else if(S.at=='live1')to('live')
else HD.pan('')
return toast('기기를 종료했어요')
}
if(k=='refresh')return toast('화면을 새로고쳤어요')
if(k=='rotate')S.rotated=S.rotated==mcu()?'':mcu()
mtk({home:'홈으로 갔어요',back:'뒤로 갔어요',apps:'앱 전환 화면을 열었어요',rotate:'화면을 회전했어요'}[k])
},
mtp:()=>toast(mro()?'이 기기에서는 보기만 할 수 있어요':S.me?'화면을 눌렀어요':'넘겨받기를 누르면 직접 다룰 수 있어요'),
mtx:v=>{S.mt=+v;S.mm='';if(+v&&!S.me)mtk('글자를 넣을 수 있어요')},
mtg:()=>{const t=val('mirt','').trim();Z.v.mirt='';toast(t?'글자를 넣었어요':'넣을 글을 먼저 적어 주세요')},
mrc:()=>{S.mc='';if(dis())S.cd='';toast('다시 연결했어요')}}
