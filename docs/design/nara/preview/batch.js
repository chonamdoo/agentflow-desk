;(()=>{
const h=React.createElement,{useState:use,useEffect}=React,q=urlParams,key=q.get('area'),state=+q.get('state'),phone=innerWidth<600,theme=q.get('theme'),isThread=key==='thread',isInbox=key==='inbox'
const go=(area,state=0)=>parent.postMessage({area,state},'*')
const box=(className,...children)=>h('div',{className},...children),txt=(s,c='')=>h('span',{className:c},s),b=s=>h('b',null,s),p=s=>h('p',null,s),muted=s=>h('small',null,s),btn=(title,onClick,className='',options={})=>h(Button,{onClick,className,...options},title),face=(preset=8)=>h(BotFace,{preset})
const pair=(a,c)=>box('bPair',a,c),action=(a,c)=>btn(a,c,'primary'),line=(...items)=>box('bLine',...items)
const dialog=(label,close,children,cls='',trigger={})=>h(ModalDialog,{label,dismiss:close,cls:'bModal '+cls,trigger},box('bPaper',pair(h('h2',null,label),CloseButton(close)),children))
const rows=[['검색 색인 다시 만들기','멈춤','한결','중복된 항목 12개를 뺐어요. 마지막으로 저장한 지점부터 다시 만들 수 있어요.',8],['이전 대화 호환성 검사','진행 중','보리','이전 버전에서 만든 대화로 검색을 확인하고 있어요.',15],['응답 시간 비교','완료','하루','검색 응답 시간 중앙값이 142 ms에서 86 ms로 줄었어요.',12],['변경 내용 검토','대기','보리','호환성 검사가 끝나면 검토를 시작해요.',15]]
function Tasks(){
 const [tab,select]=use(0),[idx,show]=use(phone&&state!==1?null:0),[menu,toggle]=use(state===1),[limit,stop]=use(state===3),[sheet,open]=use(state===2?'swarm':''),[tasks,set]=use(state===3?rows.map((r,i)=>i===1?[r[0],'한도 대기',r[2],'팀이 다시 시작하면 검사를 이어 가요.',r[4]]:r):rows),[fixed,fix]=use(false)
 const close=()=>open(''),row=tasks[idx],filtered=tasks.map((r,i)=>i).filter(i=>!tab||tasks[i][1]===['','진행 중','멈춤','완료'][tab])
 const update=s=>{set(tasks.map((r,i)=>i===idx?[r[0],s,r[2],s==='진행 중'?'저장한 지점부터 색인을 만들고 있어요.':'현재 진행 상황을 저장했어요.',r[4]]:r));select(0);toggle(false)}
 const detail=row&&box('bDetail',pair(phone?btn('목록',()=>{show(null);toggle(false)},'',{icon:dr}):muted('작업 상세'),btn('작업 메뉴',()=>toggle(!menu),'',{icon:Er,'aria-expanded':menu})),
 menu&&box('bMenu',row[1]==='멈춤'&&!limit?btn('이 작업만 이어 하기',()=>update('진행 중')):row[1]==='진행 중'&&!limit?btn('이 작업만 멈추기',()=>update('멈춤')):btn('작업 기록 보기',()=>open('log')),btn('대화 열기',()=>go('thread',4))),
 h('h2',null,row[0]),line(face(row[4]),txt(row[2]+' · '+row[1])),p(row[3]),h('details',null,h('summary',null,'작업 근거'),p('검색 검사 보고서 · 13:08'),muted('search-report.md')))
 return box('bWork',box('bMain',pair(h('h1',null,'검색 개선 팀'),btn('병렬 계획',()=>open('swarm'),'outline',{icon:HI})),
 limit?box('bLimit',box('',b('팀 한도 100만을 다 썼어요'),p('이어 하면 환산 토큰 100만을 더 쓸 수 있어요.')),btn('팀 이어 하기',()=>open('team'),'textAction')):box('bSummary',txt('작업 4개 · 완료 '+tasks.filter(r=>r[1]==='완료').length+'개'),muted('오늘 13:12 기준')),
 box('bGrid',(!phone||!row)&&box('bList',box('bTabs',...['전체','진행 중','멈춤','완료'].map((t,i)=>btn(t,()=>{select(i);show(phone?null:tasks.findIndex(r=>!i||r[1]===t));toggle(false)},'',{'aria-pressed':tab===i,active:tab===i}))),
 !filtered.length&&p('이 상태의 작업이 없어요.'),...filtered.map(i=>btn(h(React.Fragment,null,txt(tasks[i][0]),txt(tasks[i][1],'bStatus')),()=>{show(i);toggle(false)},'bTask',{active:i===idx,'aria-pressed':i===idx}))),detail)),
 sheet==='team'&&dialog('팀 실행 한도',close,box('bStack',p('팀 전체가 한도에 도달해 멈췄어요.'),p('환산 토큰을 0부터 다시 세고 100만까지 쓸 수 있어요. 직접 멈춘 작업은 그대로 둡니다.'),box('bEnd',btn('취소',close,'outline'),action('팀 이어 하기',()=>{stop(false);set(rows);close()})))),
 sheet==='log'&&dialog('작업 기록',close,p(row[3])),
 sheet==='swarm'&&dialog('병렬 작업 계획',close,box('bStack',p('두 작업을 나눠서 검색 결과를 비교해요.'),line(face(8),'한결 · 검색 색인 확인'),line(face(15),'보리 · 이전 기록 비교'),
 !fixed?box('bWarning',b('이전 결과를 읽지 못했어요'),p('비교 기준이 없어 시작을 보류했어요. 연결을 확인한 뒤 결과를 다시 불러오세요.'),h('details',null,h('summary',null,'세부 정보'),p('13:12 재시도 실패 · 검색 기록 접근 권한이 필요해요. 결과를 확인한 뒤 계획을 검토하세요.'))):p(limit?'비교할 기록을 불러왔어요. 팀 한도를 확인한 뒤 계획을 검토하세요.':'비교할 기록을 불러왔어요. 이제 계획을 검토할 수 있어요.'),
 box('bEnd',btn('닫기',close,'outline'),!fixed?action('다시 불러오기',()=>fix(true)):limit&&action('한도 확인',()=>open('team'))))))
}
function Trial(){
 const [more,toggle]=use(state===2),[detail,view]=use(state===1),[attempt,run]=use(3),[record,set]=use(false),[info,open]=use('')
 const steps=['변경 파일 확인','검색 테스트','결과 정리','팀에 공유'].map((label,i)=>({label,id:String(i),owner:['한결','보리','하루','하루'][i],state:i===3?'mine':'ok',statusLabel:i===3?'승인 필요':''}))
 return box('bWork',box('bMain bTrial',muted('검색 품질 점검'),pair(h('h1',null,'시범 실행'),muted('오늘 13:12 · '+attempt+'회차')),line(h(lx,{size:18}),b('3단계 통과 · 공유 전 승인 필요')),h(TrialFlow,{steps}),
 box('bActions',action('다시 실행',()=>{run(attempt+1);view(false);toggle(false)}),btn(detail?'상세 접기':'상세 보기',()=>{view(!detail);toggle(false)},'outline'),btn('더 보기',()=>toggle(!more),'',{icon:Er,'aria-expanded':more})),
 more&&box('bMenu',btn('실행 기록',()=>{set(!record);toggle(false)}),btn('입력값 보기',()=>{open('변경 파일 2개 · 검색어 8개');toggle(false)})),
 detail&&box('bStack',b('공유 전에 멈췄어요'),p('검색 테스트 8개가 통과했어요. 응답 시간 중앙값은 86 ms예요.'),p('팀 채널에 보고서를 보내려면 승인이 필요해요. 시범 실행에서는 보내지 않았어요.')),
 record&&box('bStack',b('실행 기록'),...Array.from({length:attempt},(_,i)=>pair(txt((attempt-i)+'회차'),muted('3단계 통과 · 승인 필요')))),
 info&&dialog('시범 실행 입력값',()=>open(''),p(info))))
}
function DeleteView({close}){
 const [changed,change]=use(state===2),[done,finish]=use(false)
 return dialog(done?'대화를 삭제했어요':'대화를 영구 삭제할까요?',close,done?box('bStack',p('완료된 실행의 결과 상태와 시각은 남아 있어요.'),box('bEnd',action('확인',close))):box('bStack',p('‘대화 검색 속도 개선’과 연결된 예약, 초안을 함께 지워요. 되돌릴 수 없어요.'),
 box('bSchedule',pair(txt('검색 속도 점검'),b(state===1?'꺼짐':'켜짐')),pair(txt('아침 요약'),b('꺼짐')),state===2&&pair(txt('변경 파일 확인'),b('켜짐'))),
 changed&&h('p',{role:'alert'},'예약 목록이 바뀌었어요. 다시 확인해 주세요.'),
 box('',b('남는 기록'),p('프로젝트 자동화는 유지돼요. 끝난 실행은 결과 상태와 시각만 남아요.')),
 box('bEnd',btn('취소',close,'outline'),btn(changed?'목록 다시 확인':'영구 삭제',()=>changed?change(false):finish(true),changed?'primary':'bDanger'))),'bDelete',{role:'alertdialog'})
}
function Chat({model,open,showPanel,behind}){
 const skills=key==='skills',[draft,write]=use(skills?'검색 개선 내용을 고객에게 안내해 줘.':''),[reply,change]=use('한결'),[pins,set]=use(['local','write']),[picker,show]=use(skills&&state===1),[sent,send]=use([])
 const submit=()=>{if(draft.trim()){send([...sent,draft]);write('');set([])}}
 const preview={sample:{},open:picker,show,context:{pins},draft,go:(id,v)=>id==='pickSent'?submit():set(v.pins)}
 useEffect(()=>{if(skills&&state===2)requestAnimationFrame(()=>(document.querySelector('[data-part="reply-target"]')||document.querySelector('[data-part="input"] button'))?.click())},[])
 return box(behind?'bChat bBehind':'bChat',box('scroll',h('article',null,
 h(SentMessage,{text:skills?'지난주보다 검색이 얼마나 빨라졌어?':'검색 결과를 더 빨리 볼 수 있게 개선해 줘.',sentAt:'12:54'}),
 line(face(),b('한결'),muted('12:58')),p('검색 색인을 갱신하고 같은 검색어 8개로 다시 측정했어요.'),
 box('bMetrics',pair(txt('응답 시간 중앙값'),b('142 ms → 86 ms')),pair(txt('검색 테스트'),b('8개 통과'))),
 p(skills?'이전보다 39% 빨라졌어요. 고객 안내에 쓸 수 있도록 측정 기준도 함께 정리했어요.':key==='delete'?'이전 대화 호환성 검사도 끝났어요.':'이전 대화도 빠짐없이 찾을 수 있는지 확인하고 있어요.'),
 !skills&&key!=='delete'&&h(ThreadActivity.Transcript,{model}),isThread&&btn('진행 상황 보기',showPanel,'textAction',{icon:gx}),
 key==='delete'&&btn('대화 영구 삭제',()=>open('delete'),'outline'),...sent.map(text=>h(SentMessage,{text,sentAt:'13:14'})))),
 h(NaraComposer,{theme,phone,draft,write,open,send:submit,disabled:!draft.trim(),label:'보내기',placeholder:'메시지 입력',replyTarget:h(NaraComposer.ReplyTarget,{value:reply,onChange:change}),skillPreview:skills?preview:null}))
}
const NativeAgents=ThreadActivity.Agents
ThreadActivity.Agents=function ScopedAgents(props){
 const {model}=props,history=model.agents.history
 if(model.agents.state)return h(NativeAgents,props)
 const tabs=['현재 작업','이전 작업']
 const change=next=>model.update({history:next,all:false,selected:null})
 return box('bScope '+(history?'bPast':'bNow'),h('div',{className:'bTabs',role:'tablist','aria-label':'에이전트 범위'},...tabs.map((t,i)=>btn(t,()=>change(!!i),'',{role:'tab',active:!!i===history,'aria-selected':!!i===history,tabIndex:!!i===history?0:-1,onKeyDown:ev=>{if(['ArrowLeft','ArrowRight'].includes(ev.key)){ev.preventDefault();change(!history);ev.currentTarget.parentElement.children[1-i].focus()}}}))),h('div',{role:'tabpanel','aria-label':tabs[+history]},history&&muted('3건 · 실패 1건'),h(NativeAgents,props)))
}
const originalSummary=ThreadActivity.summary
ThreadActivity.summary=model=>{const result=originalSummary(model);return model&&!model.agents.state?{...result,agents:'진행 1 · 대기 1'}:result}
function App(){
 const [nav,sidebar]=use(!phone||isThread&&state===5||isInbox&&state===5),[pane,panel]=use(isThread&&state!==4&&(!phone||state!==5)||!phone&&key==='skills'),[view,inside]=use(isThread&&[1,6,8,9].includes(state)?'schedulesView':isThread&&[2,3,7,10].includes(state)?'agentsView':'thread'),[work,save]=use({}),[modal,open]=use(key==='delete'?'delete':''),[pins,pin]=use([defaultThreadTitle]),[fold,folding]=use([false,true,true]),[count,pending]=use(4)
 const togglePin=k=>pin(pins.includes(k)?pins.filter(t=>t!==k):[k,...pins]),library=NaraNavigation.useLibrary({pins,togglePin}),model=ThreadActivity.useExample(isThread?({3:'history',6:'editing',7:'unseen',8:'long'}[state]||'several'):'several')
 useEffect(()=>{if(isThread&&state===9)model.items[0].change({view:'open'});if(isThread&&state===10)model.update({selected:'검색 시간 측정'});if(isThread&&state===3)model.update({selected:'검색 기록 비교'})},[])
 useEffect(()=>{if(model.items[1])model.items[1].change({result:'archived'})},[])
 useEffect(()=>{const receive=ev=>{if(ev.source!==document.querySelector('.bInbox')?.contentWindow)return;if(ev.data==='open-nav')sidebar(true);if(Number.isInteger(ev.data?.pending))pending(ev.data.pending)};const esc=ev=>{if(ev.key==='Escape'&&!document.querySelector('dialog[open]')){if(phone&&nav)sidebar(false);else if(view!=='thread')inside('thread');else panel(false)}}
 addEventListener('message',receive);addEventListener('keydown',esc);return()=>{removeEventListener('message',receive);removeEventListener('keydown',esc)}},[view,nav])
 const close=()=>open(''),right=()=>{inside('thread');panel(true)},move=k=>{if(phone)sidebar(false);if(k==='inbox')go('inbox',4);else open(k)}
 const data={projects:defaultProjects.slice(0,2),unread:['설정 화면 정리'],firstProject:{},menu:{tag:(kind,_,entry)=>kind==='thread'?{onContextMenu:e=>{e.preventDefault();open({entry})}}:{}},drawer:phone,library,updateState:'current',pending:count,pins,togglePin,read:[],go:move,thread:isThread||key==='skills'?defaultThreadTitle:'',setThread:t=>t===defaultThreadTitle?go('thread',4):open(t),usage:{remaining:[72,48]},collapse:()=>sidebar(false),fold,setFold:folding,botList:defaultBots}
 const areaName=key==='tasks'?'팀 작업':key==='trial'?'워크플로':defaultThreadTitle
 const dock=h(ThreadDock,{mobile:phone},h(ThreadPanel,{activity:model,thread:defaultThreadTitle,work,saveWork:save,showMirror:()=>open('live'),inside:view,insideSet:inside,mobile:phone}))
 const inboxScene=['both','long','normal','done','both','both','fallback'][state]
 const content=isInbox?h('iframe',{title:'확인 및 승인',className:'bInbox',src:'../../../inbox.html?bare=1&theme='+theme+'&screen='+(innerWidth===400?375:innerWidth)+'&scene='+inboxScene+([4,5].includes(state)?'&list=1':'')+(!phone&&!nav?'&collapsed=1':'')}):
 box('bColumn',phone?h(PhoneHeader,{title:pane?view==='thread'?'스레드':Kc[view]:areaName,page:pane,leading:h(pane?dr:uI,{size:20}),back:()=>pane?view==='thread'?panel(false):inside('thread'):sidebar(true),chat:!pane,onThread:right}):h(TitleBar,{thread:areaName,project:defaultProjects[0],showMenu:!nav,onMenu:()=>sidebar(true),onPanel:()=>go('tasks'),onThread:()=>panel(!pane),expanded:pane}),
 box('workspace',key==='tasks'?!(phone&&pane)&&h(Tasks):key==='trial'?!(phone&&pane)&&h(Trial):h(Chat,{model,open,showPanel:right,behind:phone&&pane}),pane&&dock))
 const other={usage:['사용량','한결 72% · 보리 48% 남음'],settings:['설정','화면 위에서 라이트와 다크를 전환할 수 있어요.'],search:['검색','대화 검색 속도 개선'],newbot:['새 봇','현재 봇 3개를 사용하고 있어요.'],project:['프로젝트 추가','agentflow-desk · nara-mobile'],attach:['입력 도구','이번 요청에 사용할 도구를 선택하세요.'],listen:['말하기','이 시안에서는 음성을 녹음하지 않아요.'],live:['실행 화면','검색 테스트 8개 통과']}[modal]
 return box(phone?'phone bPhone':'app bDesk',phone&&nav&&h('button',{className:'bShade','aria-label':'메뉴 닫기',onClick:()=>sidebar(false)}),nav&&h(Sidebar,data),React.cloneElement(content,{inert:phone&&nav?true:undefined}),
 modal==='delete'?h(DeleteView,{close}):modal?.entry?dialog(modal.entry.name,close,btn(modal.entry.pinned?'고정 해제':'상단에 고정',()=>{togglePin(modal.entry.key);close()})):modal?dialog(other?.[0]||modal,close,box('bStack',p(other?.[1]||'이 대화의 입력창을 확인할 수 있어요.'),modal==='attach'&&btn('스킬 선택',()=>go('skills',1),'outline'),modal==='search'&&btn(defaultThreadTitle,()=>go('thread',4),'outline'),box('bEnd',action('닫기',close)))):null)
}
for(const token of batchTokens['colors.json'].tokens)if(token.symbols.css&&token[theme]?.web)document.documentElement.style.setProperty(token.symbols.css,token[theme].web)
ReactDOM.createRoot(document.getElementById('root')).render(h(App))
})()
