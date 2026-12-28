P.agents='M15 20v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M12 7.5a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0ZM16 4.3a3.5 3.5 0 0 1 0 6.5M18 14a4 4 0 0 1 4 4v2'
const sessionAgents=()=>jj().sub?.[S.mo]?(S.workers??jj().sub[S.mo]):[]
const runningAgents=items=>items.filter(x=>x[3]=='run').length
const LiveActivityPill=()=>{
if(S.at!='chat'||S.cd)return''
const items=sessionAgents(),active=snw()?0:runningAgents(items),devices=mon()&&(ph()||S.pan!='live')?opn().length:0
if(!devices&&!active)return''
const device=devices?`<button class="device-pill" data-a="${ph()?'mir:1':'pan:live'}" aria-label="${MTX()}, 실행 화면 열기">${i(devices>1?'phone':LVI[mcu()],20)}${active?`<span class="device-count">${devices}</span>`:`<span>${MTX()}</span>`}</button>`:''
const agents=active?`<button class="agents-pill" data-a="sheet:n_c_sub" aria-haspopup="dialog" aria-label="에이전트 ${items.length}개 중 ${active}개 실행 중">${i('agents',20)}<span>${active}/${items.length}${devices?'':' 실행 중'}</span></button>`:''
return sh('view','실행 상태',device+agents,'live-activity','div','role="group" aria-label="실행 상태"')
}
const ActivityDock=queue=>{
const pill=LiveActivityPill()
const dock=`<div class="activity-dock ${ph()?'mch':'pst'}">${pill}${C.toe()}</div>`
return land()&&pill?`<div class="mqr">${dock}${queue}</div>`:queue+dock
}
const toeS=()=>{
const arrow=$('.f .toe'),log=$('#log')
if(!arrow||!log)return
const dock=arrow.parentElement,area=log.getBoundingClientRect()
const height=log.clientHeight+(dock.offsetHeight?dock.offsetHeight+parseFloat(getComputedStyle(dock).marginBottom):0)
const distance=log.scrollHeight-log.clientHeight-log.scrollTop
const asking=$('.f .foot :is(.ask,.qsq:not(.cl))')||[...log.querySelectorAll('.ask,.sft')].some(e=>{
const r=e.getBoundingClientRect()
return r.bottom>area.top&&r.top<area.bottom
})
S.toe=(land()||height>=160)&&!asking&&(S.toe?distance>48:distance>=160)
arrow.disabled=!S.toe
}
const agentState=k=>k=='run'?'작업 중':k=='ok'?'완료':'멈춤'
const sheetAgents=()=>S.workers?.length?S.workers:jj().sub?.[S.mo]||SUBT
const agentRows=()=>sheetAgents().map(([w,t,s,k,branch],n)=>{
const stop=k=='run'?`<button class="ib agent-stop" data-a="agentStop:${n}" aria-label="${esq(t)} 멈추기"${mro()?' disabled':''}>${i('stop',18)}</button>`:''
const meta=`<small class="agent-meta">${agentState(k)} · ${elt(s)} · ${logo(w)} · <span title="${esq(branch)}">${esc(branch)}</span></small>`
return pt('row',`<i class="agent-dot ${k}" aria-hidden="true"></i><span class="tx"><b>${esc(t)}</b>${meta}</span>${stop}<button class="ib" data-a="agentDetail:${n}" aria-label="${esq(t)} 상세 보기">${i('r',18)}</button>`,'rw agent-row','div',`data-a="agentDetail:${n}"`)
}).join('')
const AgentsSheet=()=>{
const items=sheetAgents(),detail=S.sheet=='agentDetail'&&items[Z.v.agentIndex]
if(detail){
const [w,t,s,k,branch]=detail
return SHB('에이전트 상세',`<div class="agent-info"><h2>${esc(t)}</h2>${kv([['상태',agentState(k)],['지난 시간',elt(s)],['프로바이더',wn(w)],['브랜치',esc(branch)]])}</div>`,S.shs?.length?0:'n_c_sub','agent-detail')
}
return SHB(`에이전트<small aria-live="polite">${runningAgents(items)}개 실행 중</small>`,agentRows(),0,'agents-sheet')
}
const agentActions={
agentDetail:n=>{Z.v.agentIndex=+n;HD.sheet('agentDetail')},
agentStop:n=>{
const items=sheetAgents()
if(items[n]?.[3]!='run'||mro()||dis())return
S.workers=structuredClone(items)
S.workers[n][3]='stop'
}}
const agentSummary=()=>{
const items=sessionAgents()
return items.length?C.row(i('branch',16),`하위 작업 ${items.length}`,`실행 중 ${runningAgents(items)}`,'','sheet:n_c_sub'):''
}
const bindAgentSheet=(sheet,focus)=>{
const handle=sheet.querySelector('.grab')
handle.onpointerdown=e=>{
handle.setPointerCapture(e.pointerId)
handle.onpointerup=end=>{if(end.clientY-e.clientY>=44){HD.close();draw()}}
}
const list=sheet.querySelector('.list')
if(S.sheet=='n_c_sub'){
list.scrollTop=Z.v.agentScroll||0
list.onscroll=()=>{if(list.isConnected)Z.v.agentScroll=list.scrollTop}
}
const target=[...sheet.querySelectorAll('button')].find(b=>b.dataset.a==focus)||sheet.querySelector('.shh button')
target.focus({preventScroll:true})
}
