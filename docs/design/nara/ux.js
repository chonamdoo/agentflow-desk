const FLT=[['','전체'],['run','진행 중'],['wait','답 기다림'],['new','안 읽음']],CVS=['J21','J30','J16','J05','J08','J06','J17','J07'],CRUN=['J16','J06'],CNEW=['J30','J16']
const logH=()=>{const x=sx('chat');if(x?.log)return x.log();const a=jj().add;return a[Math.min(S.mo,Math.max(0,a.length-1))]()}
const busy=()=>/class="run (run|team going) /.test(logH())
const cst=(k,f)=>f=='run'?!S.halt&&(k==S.job?busy():CRUN.includes(k)):f=='wait'?!!nneed(k):f=='new'?CNEW.includes(k)&&k!=S.job&&!S.rd?.[k]:true
P.pin='M14 3l7 7-2 2-2-1-5 5v3l-7-7h3l5-5-1-2zM8.5 15.5 3 21'
P.unpin='M3 3l18 18M10 10l-2 2H5l7 7v-3l2-2M13 7l-1-2 2-2 7 7-2 2-2-1-1 1M8.5 15.5 3 21'
const pinList=()=>val('pins/'+S.host,[])
const pinned=k=>pinList().includes(k)
const archived=k=>!!Z.v['archived/'+S.host+'/'+k]
const pinLabel=k=>pinned(k)?'고정 해제':'고정하기'
const pinMenu=k=>archived(k)?[]:[[pinned(k)?'unpin':'pin',pinLabel(k),'','','pin:'+k]]
const pinMark=k=>pinned(k)?`<span class="pin-mark" role="img" aria-label="고정됨">${i('pin',14)}</span>`:''
const pinRow=(k,body)=>{
const title=esq((J[k]||FJ).t+' '+pinLabel(k))
return `<div class="pin-row">${body}<button class="ib pin-action" data-a="pin:${k}" aria-label="${title}" title="${pinLabel(k)}" aria-pressed="${pinned(k)}">${i('pin',16)}</button></div>`
}
const pinGroup=(keys,row)=>{
if(!keys.length)return ''
const folded=keys.length>=5&&S.open.pins
const label='고정됨 · '+keys.length
const head=keys.length>=5?`<button class="pin-heading" data-a="open:pins" aria-expanded="${!folded}">${label}${i(folded?'r':'d',16)}</button>`:`<h3>${label}</h3>`
return `<section class="pin-group" aria-label="고정됨">${head}${folded?'':keys.map(row).join('')}</section>`
}
const pinChange=k=>{
const list=pinList(),remove=pinned(k)
Z.v['pins/'+S.host]=remove?list.filter(id=>id!=k):[k,...list]
if(!remove||list.length<=5)S.open.pins=false
if(S.sheet=='n_c_more')HD.done(remove?'고정을 해제했어요':'대화를 고정했어요')
}
const archiveChat=()=>{
if(pinned(S.job))pinChange(S.job)
Z.v['archived/'+S.host+'/'+S.job]=true
const next=CVS.find(k=>!archived(k)&&k!=S.job)
if(next){S.job=next;S.mo=Math.min(1,Math.max(0,(J[next]?.add?.length||1)-1));S.pan='';S.cd=''}else{S.cd='empty';S.pan=''}
S.at='chat';S.hs=[];S.shs=[];S.sheet='';S._k=''
toast('보관했어요. 작업 폴더는 남겼어요: 안 올린 커밋 2개')
}
const conversationRow=k=>{
const j=J[k]||FJ,project=pinned(k)&&j.p&&j!=FJ
const faces=j.k=='room'&&!pinned(k)?`<span class="stk">${j.mem.map(m=>face(m,18)).join('')}</span>`:''
const title=`<span class="tx"><b>${esc(j.t)}</b>${project?`<small>${esc(j.p)}</small>`:''}</span>`
return pinRow(k,pt('row',title+faces+cmk(k,nneed(k)),'rw cvs'+(j.k=='chat'&&j.p?' project-chat':'')+(cst(k,'new')?' un':''),'button',`data-a="job:${k}" aria-current="${S.job==k&&S.at=='chat'}"`))
}
const PJM={J05:{t:'운동 기록 앱',match:k=>J[k].p==J.J05.p},J06:{t:J.J06.p,match:k=>J[k].p==J.J06.p},J17:{t:J.J17.p,match:k=>J[k].p==J.J17.p},settle:{t:'가게 정산',match:k=>k=='J30'},village:{t:'마을 이야기 영상',match:k=>k=='J16'}}
const pjInfo=()=>{const id=val('projectChat','J05');return PJM[id]||PJM.J05}
const projectChats=()=>{
const keys=CVS.filter(k=>pjInfo().match(k)&&!archived(k))
const sorted=[...pinList().filter(k=>keys.includes(k)),...keys.filter(k=>!pinned(k))]
return G('대화',sorted.map(k=>pinRow(k,C.row(logo(J[k].w),J[k].t,k=='J05'?'PM · 고치는 중':'어제',nneed(k)||'','job:'+k,'n1'))),LK('go:new','새 대화'))
}
const mobileProjectChats=()=>{
const row=k=>pinRow(k,C.row(i('say',20),J[k].t,J[k].p,nneed(k)||'','job:'+k,'n1'))
const quick=(name,keys)=>{
const rows=keys.filter(k=>!pinned(k)&&!archived(k)).map(row)
return rows.length?G(name,rows):''
}
return pinGroup(pinList().filter(k=>J[k]?.p),row)+quick('확인 필요',['J05'])+quick('진행 중',['J06','J16'])
}
const fcap=()=>sh('pick','거르기 캡슐',FLT.map(([f,t])=>`<button data-a="flt:${f}" aria-pressed="${(S.flt||'')==f}"><span>${t}</span><em class="num">${CVS.filter(k=>!archived(k)&&cst(k,f)).length}</em></button>`).join(''),'flt','div','role="group" aria-label="대화 거르기"')
const cmk=(k,n)=>n?`<em class="n1">${n}</em>`:cst(k,'run')?SPN:cst(k,'new')?'<i class="nwd" role="img" aria-label="안 읽음"></i>':''

P.funnel='M3 5h18l-7 8v5l-4 2v-7Z'
const backIcon=()=>i(S.dev=='Android'||mw()?'back':'l',20)
const filterTrigger=(sheet,active,label='필터')=>`<button class="ib filter-trigger" data-a="sheet:${sheet}" aria-label="${label}${active?', 적용 중':''}" aria-haspopup="dialog" aria-expanded="${S.sheet==sheet}">${i('funnel',20)}${active?'<i class="dot"></i>':''}</button>`
const listModes={
ask:['askf',['모두','승인','질문','모아 정하기','머지'],['','[data-a="go:ask1"],[data-a^="go:ask1:"]','[data-a="sheet:n_ask_q"]','[data-a="go:asksift"]','[data-a="go:pr1"],[data-a^="go:pr1:"]']],
work:['work',['하는 중','끝남','모두']],
board:['bd',['모두','입금 봇','편집 봇'],['','[data-bot="pay"]','[data-bot="cut"]']],
sc:['scv',['주','일','월']]
}
const listStrip=id=>ph()?'':seg(...listModes[id])
const listTrigger=id=>{
if(!listModes[id])return''
const [key,items]=listModes[id],current=val(key,items[0])
return filterTrigger('listFilters',current!=items[0],`${id=='sc'?'기간':'필터'}, ${current}`)
}
const listFilters=()=>{
const [key,items]=listModes[S.at],current=val(key,items[0])
return SHB(S.at=='sc'?'기간':'필터',CK('',items.map((t,n)=>[t==current,'listMode:'+n,t])))
}
const matchList=field=>{
const q=field?.value.trim().toLowerCase()||'',page=$('#log>.pgx')
if(!page)return
const [key,items,selectors]=listModes[S.at]||[],selector=selectors?.[items.indexOf(val(key,items[0]))]
let count=0
for(const section of page.querySelectorAll(':scope>.ss,:scope>.pin-group')){
const rows=[...section.querySelectorAll('.rw')]
if(!rows.length)continue
for(const row of rows){
row.hidden=!!selector&&!row.matches(selector)||!!q&&!row.textContent.toLowerCase().includes(q)
const pair=row.closest('.pin-row')
if(pair)pair.hidden=row.hidden
if(!row.hidden)count++
}
section.hidden=rows.every(r=>r.hidden)
const heading=section.querySelector('.pin-heading,:scope>h3')
if(section.matches('.pin-group')&&heading)heading.firstChild.data='고정됨 · '+rows.filter(r=>!r.hidden).length
const title=section.querySelector('.sh3 h3')
if(title){
title.dataset.name??=title.textContent
title.textContent=q||selector?title.dataset.name.replace(/ \d+$/,''):title.dataset.name
}
}
page.querySelector('.list-empty')?.remove()
if(!count&&(q||selector))page.insertAdjacentHTML('beforeend',sh('note','비었을 때','맞는 항목이 없어요.','list-empty'))
if(field)page.parentElement.scrollTop=0
}
const adaptList=()=>{
const head=$('.phone .mid>.head'),field=$('#log>.pgx>.sk0 input')
if(head&&field&&head.querySelector('.ti')&&$('#log>.pgx>.ss .rw')){
const label=ttx(S.at)+' 검색'
field.type='search'
field.id='listQuery'
field.placeholder=label
field.setAttribute('aria-label',label)
field.dataset.z='listQuery'
field.value=val('listQuery','')
head.classList.add('finder')
head.querySelector('.ti').replaceWith(field.parentElement)
}
if($('#listQuery')||listModes[S.at]?.[2])matchList($('#listQuery'))
}
const findActive=()=>!!(Z.v.findStatus||Z.v.findProject)
const findHead=()=>{
const field=sh('pick','찾기 칸',`${i('search',16)}<input type="search" id="findQuery" data-z="findQuery" value="${esc(val('findQuery',''))}" placeholder="검색" aria-label="검색" enterkeyhint="search">`,'sk0','label')
const action=filterTrigger('findFilters',findActive())
return pt('head',`<button class="ib" data-a="back" aria-label="뒤로">${backIcon()}</button>${field}${action}`,'head finder','header')
}
const findFilters=()=>{
const status=sh('pick','거르기 캡슐',FLT.map(([v,t])=>`<button data-a="zk:findStatus:${v}" aria-pressed="${val('findStatus','')==v}">${t}</button>`).join(''),'find-options','div','role="group" aria-label="상태"')
const projects=['',...new Set(CVS.map(k=>J[k].p).filter(Boolean))]
const project=`<label class="find-project">프로젝트<select data-z="findProject">${projects.map(p=>`<option value="${esc(p)}"${val('findProject','')==p?' selected':''}>${esc(p||'전체')}</option>`).join('')}</select></label>`
return SHB('필터',status+project)
}
const findItems=[['J05','방금',482],['J06','3분 전',517],['J16','12분 전'],['J30','1시간 전'],['J17','어제'],['J08','어제'],['J21','이틀 전'],['J07','이틀 전']]
const findRow=([k,time,pr])=>{
const j=J[k],diff=j.rows.diff?.[0]
const provider=val('mdl/'+k,(BOT[j.w]?CL:j.w)+':0').split(':')[0]
const title=`<span class="find-title"><small>${pinMark(k)}${esc(j.p||'일반 대화')}</small><b title="${esc(j.t)}">${esc(j.t)}</b></span>`
const meta=`<span class="find-meta num"><span>${nneed(k)?'답 기다림':time}</span>${diff||pr?`<span>${[diff,pr&&'PR #'+pr].filter(Boolean).join(' · ')}</span>`:''}</span>`
return pt('row',title+meta+logo(provider),'finder-row','button',`data-a="job:${k}"`)
}
const findResults=()=>{
const q=val('findQuery','').trim().toLowerCase()
const rows=findItems.filter(([k])=>!archived(k)&&cst(k,Z.v.findStatus)&&(!Z.v.findProject||J[k].p==Z.v.findProject)&&[J[k].t,J[k].p].some(t=>t.toLowerCase().includes(q)))
const archive=!findActive()&&['보관한 대화','아이콘 바꾸기','첫 화면 글'].some(t=>t.includes(q))?C.row(i('folder',16),'보관한 대화','',null,'go:old'):''
return rows.map(findRow).join('')+archive||none(...EMP.find)
}

const WQO=['글자 크기도 봐 줘','끝나면 PR 만들어 줘. 제목은 저장 방식 고침으로 하고, 본문에는 원인과 실제 기기에서 확인하지 못한 점을 꼭 적어 줘'],wqM=()=>S.wq?.[S.job]||[]
const WQD=()=>S.wqo===0?[]:S.wqo||WQO
const WQL=()=>[...WQD(),...wqM().slice(0,-1).map(x=>x.t)]
const wqQ=n=>{const L=[...WQD()],k=L.length;if(+n>=k)return wqT(+n-k);const[t]=L.splice(+n,1);S.wqo=L;return{t,raw:t}}
const wqR=(t,n)=>sh('row','기다리는 말 줄',`<p title="${esh(t)}">${t}</p><div>${`<button class="lk" data-a="wqs:${n}" aria-describedby="wqw">지금 보내기</button>`}${LK('wqc:'+n,'취소')}${LK('done:입력창에서 고쳐요','고치기')}</div>`,'wqr')
const wqB=(x,n)=>sh('msg','대기 말',`<p class="me">${x.t}</p><div class="wqa"><span role="status">${x.h?'답이 끝나면 보내요':'대기 중'}</span><button class="lk" data-a="wqn:${n}" aria-describedby="wqd${n}">지금 보내기</button><button class="lk" data-a="wqh:${n}" aria-pressed="${!!x.h}">끝난 뒤</button>${LK('wqx:'+n,'취소')}</div><p class="wqd" id="wqd${n}">지금 보내면 하던 답을 멈춰요</p>`,'wq')
const wqS=()=>{const L=wqM();return busy()?L.slice(-1).map(x=>wqB(x,L.length-1)).join(''):L.map(x=>C.me(x.t)).join('')}
const snw=()=>(S.said[S.job]||[]).some(x=>x.t&&x.mo===S.mo)
const stpH=h=>snw()?h.replace(/class="run (run|team going) ([\s\S]*?)<i class="ld run"><i class="spin"[^>]*><\/i><\/i>([\s\S]*?<time class="num">)/g,(_,k,a,b)=>`class="run ${k=='run'?'stop':'team'} ${a}<i class="ld ok">${i('stop',16)}</i>${b}멈춤 · `):h
const sdS=()=>(S.said[S.job]||[]).map(x=>x.t?C.me(x.t)+sh('msg','작은 글','하던 답을 멈추고 보냈어요','wqd mt1','p'):C.me(x)).join('')+(snw()?C.run(jj().w,'보낸 말에 답하는 중','방금','run'):'')
const wqT=n=>S.wq[S.job].splice(+n,1)[0]

const turn=(w,n,time,L)=>C.run(w,`완료 · 도구 ${n}회`,time,'done',L.map(x=>`<div class="sh"><span>${x[0]}</span><b class="num">${x[1]}</b></div>`).join(''))
const EXE=/\.(sh|app|command)$/i
const fileR=([n,s,ic])=>{const x=EXE.test(n),a=!x?'pan:out':ph()?al('이 파일은 여기서 실행하지 않아요',`${n} 파일은 컴퓨터에서 명령을 실행할 수 있어요. 여기서는 내용만 볼 수 있어요.`,'내용 보기','','pan:out'):al('이 파일은 바로 실행하지 않아요',`${n} 파일은 이 컴퓨터에서 명령을 실행할 수 있어요. 위치를 연 다음 내용을 먼저 확인해 주세요.`,'Finder에서 보기','Finder에서 파일 위치를 열었어요');return`<div class="srv ofr">${pt('row',`<i class="ofi">${i(x?'shield':ic,20)}</i><span class="tx"><b>${n}</b><small>${s}</small></span>${x?'':i('r',16)}`,'rw','button',`data-shape="파일 줄" data-a="${a}"`)}${x&&!ph()?LK('toast:Finder에서 파일 위치를 열었어요','Finder에서 보기'):''}</div>`}
const fileG=L=>sh('out','파일 묶음',`<div class="ofh">${i('folder',16)}<b>파일 ${L.length}개 만듦</b></div>${L.map(fileR).join('')}${L.some(x=>EXE.test(x[0]))?`<p class="ofn">실행할 수 있는 파일은 앱에서 바로 실행하지 않아요.${ph()?' 컴퓨터에서 확인해 주세요.':''}</p>`:''}`,'ofl')

const TDX={J05:'걸음 수 기록 바로잡기',J06:'고칠 테스트 98개',J17:'막내에게 다시 묻기',J16:'자막 확인'}
const runT=()=>(stpH(logH())+sdS()).match(/class="run (?:run|team going)[^>]*>[\s\S]*?<span class="rt">([^<]+)[\s\S]*?<time class="num">([^<]*)/)
const dkL=()=>{const L=[],h=hostR(),k=hvis(h),j=jj(),sb=snw()?0:sessionAgents().length;if(dis())return L
if(k){const[t,,n]=HTX[k](h);L.push(['note','자원 부족 한 줄',i('warn',20),t,(k=='disk'?n.slice(0,1):n).filter(Boolean).join(' · '),'sheet:pan'])}
if(S.cd||nd()||!k&&sb)return L
const r=runT();if(r&&j.flow.length)L.push(['run','진행 카드',SPN,r[1],r[2]+(sb?` · 하위 작업 ${sb}`:''),sb?'sheet:n_c_sub':'pan:flow'])
if(L.length&&on('todo'))L.push(['todo','할 일 카드',i('todo',20),`할 일 ${j.rows.todo[0]}`,`다음: ${TDX[S.job]}`,'pan:todo'])
return L}
const dkC=([p,s,ic,t,v,a],more)=>pt(p=='todo'?'row':p,`<i class="ld">${ic}</i><span class="tx"><b title="${esh(t)}">${t}</b>${v?`<small class="num" title="${esh(v)}">${v}</small>`:''}</span>${more?`<em class="num">외 ${more}</em>${i('d',16)}`:i('r',16)}`,'rw ovi dkc','button',`data-shape="${s}" data-a="${more?'open:dk':a}"${more?' aria-expanded="false"':''}`)
const dkV=(L,op)=>!L.length?'':L.length<2?`<div class="dks">${dkC(L[0])}</div>`:op?`<div class="dks op"><button class="dkh" data-part="row" data-shape="펼치는 줄" data-a="open:dk" aria-expanded="true"><b>지금 ${L.length}</b><span class="grow"></span><span>접기</span>${i('d',16)}</button><div class="dkl">${L.map(x=>dkC(x)).join('')}</div></div>`:`<div class="dks cl n${Math.min(L.length,3)}">${dkC(L[0],L.length-1)}</div>`
const dks=()=>dkV(dkL(),!!S.open.dk)

const land=()=>ph()&&(innerHeight<480&&innerWidth>=500&&innerWidth>innerHeight||!!S.ls&&innerWidth>700)
const vvh=()=>Math.round(visualViewport?.height||innerHeight)
const kb=()=>ph()&&(!!S.kb||visualViewport!=null&&visualViewport.height<innerHeight-120||(land()?vvh()<=260:vvh()<=520))
const uxk=()=>{const x=S.sx!=null&&S.sx!==''?SIT[S.sx]:null;if(x?.nav&&(ph()||nrw()))S.sheet='nav';if(S.mir&&!ph()&&S.at=='chat')S.pan='live'}

const fitActions=f=>{
const log=f.querySelector('#log'),ask=f.querySelector('.foot>div>.ask,.log>.inline-ask')
if(ask&&kb()!=ask.classList.contains('inline-ask')){
ask.classList.toggle('inline-ask',kb())
if(kb())log.append(ask)
else f.querySelector('.foot>div>.comp,.foot>div>.qdk').before(ask)
log.scrollTop=log.scrollHeight
}
const list=f.querySelector('.sheet:not(.ovr,.mdk,.usg)>.list')
if(!list)return
const actions=list.querySelector(':scope>.acts:last-child')||list.parentElement.querySelector(':scope>.acts')
if(!actions||!actions.querySelector('.p'))return
if(!kb()&&!land()&&actions.children.length<=2){if(actions.parentElement==list)list.after(actions)}
else if(actions.parentElement!=list)list.append(actions)
}
