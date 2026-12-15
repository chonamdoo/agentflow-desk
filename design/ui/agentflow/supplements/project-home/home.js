const $=s=>document.querySelector(s), root=$('#root'), dlg=$('dialog'), q=new URLSearchParams(window.options||location.search)
const platform=q.get('d')||'Android', mobile=['Android','iOS'].includes(platform), mac=platform==='Mac', scene=q.get('s')||'start', first=scene==='first', base=mobile?0:1
document.documentElement.className=platform+(mobile?' phone':' desktop')+(q.get('t')==='light'?' light':'')+(q.has('wire')?' wire':'')
if(q.has('zoom')) document.documentElement.style.fontSize='24px'
const esc=s=>String(s).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;')
const ic=k=>icons[k]||'', logo=ic('logo'), bot=n=>'<span class="bot c'+n+'">'+ic('face')+'</span>'
const names=['딥 드릴','PR 리뷰','UI 디자인','프로젝트 담당자','글 다듬기','일정 도우미'],roles=['이슈의 원인과 근거 조사','코드 변경과 검사 결과 검토','화면과 사용성 검토','프로젝트 작업 계획과 진행 관리','원문을 살려 문장과 제목 제안','준비할 일과 일정 정리']
const note='금요일 오후 3시로 회의가 바뀌었어. 팀에 보낼 공지로 다듬어 줘.',todo='내일 회의 준비를 도와줘. 안건 정리, 자료 공유, 참석자 확인을 할 일로 만들어 줘.'
projects.splice(4,20,'동네 산책 에세이','봄밤 낭독회','새 작업 공간','동네 소식지','여름 여행','독서 모임','도서관 인터뷰','제품 사진','브랜드 가이드','마을 지도','집 꾸미기','영상 대본','사진전 준비','영어 공부','생활비 정리','콘텐츠 달력','홍보 문구','작업실 이전','연말 회고','자료실')
const nextStep='다음에 할 일을 정리해 줘.'
const writing='원고 첫 문단을 내 말투를 살려 다듬어 줘.'
const schedule='낭독회 준비 메모에서 빠진 일을 찾아 줘.'
const headline='원고 분위기에 맞는 제목 세 개를 제안해 줘.'
const invite='낭독회 초대 문구를 두 문장으로 써 줘.'
const neutral=[['FilePenLine','첫 문장 써 보기','어떤 글을 쓸지 정하는 질문을 해 줘.'],['ListTodo','순서 정하기','우선순위를 정할 수 있도록 질문해 줘.'],['NotebookPen','아이디어 모으기','아이디어를 모으려면 무엇부터 정하면 좋을까?']]
const crumbs=['새벽 산책 · 첫 문단','낭독회 준비 메모','PR #918 · 알림 중복']
const raw='오늘은 평소보다 조금 이른 시간에 집을 나섰다. 골목 끝 빵집에 불이 켜져 있었다. 나는 그 빛을 보고 아침이 시작된다는 걸 느꼈다.'
const polished='오늘은 평소보다 조금 일찍 집을 나섰다. 골목 끝 빵집에 불이 켜져 있었다. 내게 아침은 늘 그 불빛에서 시작됐다.'
const contexts=[
 {icon:'NotebookPen',title:crumbs[0],hint:'골목 끝 빵집에 불이 켜져 있었다.',body:raw,options:[['FilePenLine','첫 문단 다듬기',writing],['Bookmark','제목 제안받기',headline],['ListTodo','다음 할 일 정리',nextStep]],tasks:['첫 문단의 마지막 문장 다듬기','빵집을 지나 만난 장면 쓰기','글을 다 쓴 뒤 제목 고르기'],helper:4},
 {icon:'CalendarDays',title:crumbs[1],hint:'토요일 오후 7시 · 모퉁이 책방 · 20석',body:'토요일 오후 7시, 모퉁이 책방. 좌석 20개. 장소 예약 완료. 신청 인원과 낭독 순서는 아직 미정. 마이크 확인 필요.',options:[['ClipboardCheck','빠진 준비 확인',schedule],['FilePenLine','초대 문구 쓰기',invite],['ListTodo','다음 할 일 정리',nextStep]],tasks:['신청 인원과 좌석 20개 대조하기','낭독 순서 확정하기','행사 전 마이크 점검하기'],helper:5},
 {icon:'GitPullRequest',title:crumbs[2],hint:'재연결 검사 1건 실패 · 나머지 8건 통과',body:'같은 요청으로 재연결할 때 알림이 2번 표시됐어요. 기대한 알림은 1건입니다. 나머지 검사 8개는 통과했어요.',options:[['GitPullRequest','변경 내용 검토',sample],['FilePenLine','팀에 공유할 요약','검사 결과를 팀 공지로 요약해 줘.'],['ListTodo','다음 할 일 정리',nextStep]],tasks:['알림이 두 번 오는 상황 재현하기','연결을 복구하는 코드 확인하기','수정 후 검사 다시 실행하기'],helper:1}
]
const sourceMap={0:[2,0],1:[2],2:[2],3:[2],4:[0],5:[1],7:[0,1]}
const sources=p=>sourceMap[p]||[]
const recently={}
const selected=p=>recently[p]??sources(p)[0]??null
const context=x=>contexts[x.source===undefined?selected(x.p):x.source]
const common=[['FilePenLine','글 다듬기',note],['ListTodo','할 일 정리하기',todo],['Folder','프로젝트 이어가기',nextStep]]
const suggested=x=>x.g||x.b===1||x.b===2?contexts[2].options:x.b===4?contexts[0].options:x.b===5?contexts[1].options:x.b===0?neutral:x.p===null?common:context(x)?.options||neutral
const translate=x=>[writing,headline].includes(x.text)?4:[schedule,invite].includes(x.text)?5:isPR(x)?1:3
const srcCard=x=>{
const c=context(x)
return c?'<div class="label">최근 자료</div>'+row('source',tile(c.icon,1),c.title,c.hint,sources(x.p).length>1?ic('ChevronDown'):arrow):''
}
function recent(x){
const c=context(x)
modal('최근 자료','<div class="material"><strong>'+c.title+'</strong><p>'+c.body+'</p></div><small>예시 자료 · 읽기 전용</small>'+(sources(x.p).length>1?'<div class="label">다른 자료로 전환</div><div class="list">'+sources(x.p).filter(j=>contexts[j]!==c).map(j=>row('src'+j,tile(contexts[j].icon),contexts[j].title)).join('')+'</div>':''))
}
function cards(x){
const c=context(x)
if(!c)return '<h2>어떤 일을 시작할까요?</h2><p>만들고 싶은 결과나 정리할 내용을 한 줄로 적어 주세요.</p>'
const tasks=c.tasks.map((t,j)=>'<label><input type="checkbox" data-item="'+j+'" '+(x.done[j]?'checked':'')+'>'+t+'</label>').join('')
if(x.text===nextStep||x.text===schedule&&c===contexts[1])return '<h2>'+(x.text===schedule?'빠진 준비 3가지':'다음 할 일')+'</h2>'+tasks+'<small>'+c.title+' 기준 · 이 대화에만 표시</small>'
if(c===contexts[0]&&x.text===writing)return '<h2>첫 문단 제안</h2><p class="note">'+polished+'</p><details class="original"><summary>원문과 비교</summary>'+raw+'</details><small>원고는 그대로예요.</small>'
if(c===contexts[0]&&x.text===headline)return '<h2>제목 제안</h2><p class="note">1. 아침을 켜는 빵집<br>2. 골목 끝의 첫 번째 불빛<br>3. 조금 일찍 나선 날</p>'
if(c===contexts[1]&&x.text===invite)return '<h2>초대장 초안</h2><p class="note">토요일 저녁 7시, 모퉁이 책방에서 함께 읽어요. 스무 자리를 준비했으니 오실 분은 미리 알려 주세요.</p><small>초대장은 보내지 않았어요.</small>'
if(c===contexts[2]&&x.text===contexts[2].options[1][2])return '<h2>팀 공지 초안</h2><p class="note">PR #918 검사 9건 중 8건이 통과했어요. 재연결 시 알림이 두 번 오는 문제를 먼저 확인해 주세요.</p><small>외부에 보내지 않았어요.</small>'
return ''
}

const btn=(key,content,cl='',title='',off=false)=>'<button data-k="'+key+'" class="'+cl+'" '+(title?'aria-label="'+esc(title)+'" title="'+esc(title)+'"':'')+(off?' disabled':'')+'>'+content+'</button>'
const round=(key,icon,label)=>btn(key,ic(icon),'round',label), arrow=ic('ChevronRight'), copy=(a,b='')=>'<span class="grow"><strong>'+a+'</strong>'+(b?'<small>'+b+'</small>':'')+'</span>', row=(key,art,title,sub='',end=arrow)=>btn(key,art+copy(title,sub)+end,'row')
const tile=(icon,n=0)=>'<span class="tile c'+n+'">'+ic(icon)+'</span>'
const blank=()=>({text:'',file:false,p:null,b:null,g:false})
let drafts={home:blank()},current='home',mode='home',pending=null,last=null,online=true,linked=!first,fold=false,detail=false,picked=null,wrong=scene==='wrong',serial=0
const records=[],events=window.events=[],st=()=>drafts[current],active=()=>pending||st()
const pname=x=>x.p==null?'':projects[x.p],dest=x=>x.g?'릴리즈 점검':x.b==null?'AgentFlow':names[x.b]
const audit=(type,x)=>events.push({type,p:pname(x),text:x.text,to:dest(x),reply:names[x.b]||'AgentFlow',readers:x.g?[names[1],names[2]]:[dest(x)],file:x.file?'note.txt':null})
const isPR=x=>/\bPR\b|병합|코드 변경|#918/i.test(x.text),needs=x=>isPR(x)||/프로젝트|로그인 오류/.test(x.text)||x.text===nextStep&&x.b===null
const known=x=>x.b!==null
const projectLabel=x=>pname(x)?ic('Folder')+esc(pname(x)):''
const idBtn=k=>document.querySelector('[data-k="'+k+'"]')
const compact=()=>mobile||innerWidth<970
const nav=()=>'<nav>'+[['home','House','홈'],['inbox','ShieldCheck','확인'],['projects','Folder','프로젝트'],['bots','MessagesSquare','봇']].map(([k,i,t])=>btn(k,ic(i)+t,k===(st().p!==null?'projects':known(st())?'bots':'home')?'on':'')).join('')+'</nav>'
const navList=()=>btn('home',ic('House')+'홈',known(st())?'':'on')+btn('inbox',ic('ShieldCheck')+'확인')+btn('history',ic('History')+'최근 대화')+btn('bots',ic('MessagesSquare')+'내 봇과 그룹')
function sidebar(){return '<aside><div class="brand">'+logo+'AgentFlow</div><div class="rail">'+btn('new',ic('SquarePen')+'새 대화','new')+navList()+(linked?'<div class="lab">프로젝트</div>'+[4,5,base,7].map(j=>btn('openP'+j,ic('Folder')+projects[j],st().p===j&&st().b===3?'selected':'')).join('')+btn('projects',ic('ChevronDown')+'전체 24개','muted'):'<div class="lab">작업 공간</div>'+btn('connect',ic('Plus')+'프로젝트 연결'))+'<div class="lab">봇</div>'+[4,5,1].map(j=>btn('openB'+j,bot(j)+names[j],!st().g&&st().b===j?'selected':'')).join('')+ (linked?'<div class="lab">그룹 대화</div>'+btn('group',ic('Users')+'릴리즈 점검',st().g?'selected':''):'')+'</div></aside>'}
function head(){
const back=['project','route'].includes(mode)
return '<header>'+round(back?'cancel':'rail',back?'ArrowLeft':mobile?'Menu':'PanelLeft',back?'뒤로':mobile?'메뉴':'사이드바')+'<strong>'+(mobile?'AgentFlow':'홈')+'</strong>'+(!mobile?'<span class="grow"></span>'+btn('panel',ic('PanelRight')+(mac?'<span>작업 패널</span>':''),'tool','작업 패널'):'')+btn('device',ic(!online?'WifiOff':'Laptop')+(mobile?'':'<span>'+(!online?'다시 연결':linked?'Studio Mac':'기기 연결')+'</span>'),'round device '+(online&&linked?'live':''),!online?'다시 연결':linked?'Studio Mac 연결됨':'기기 연결')+'</header>'
}
function start(){
const x=st(),ideas=suggested(x),inProject=x.p!==null&&x.b===3
let next=records[0],has=current==='home'&&(next||scene==='return')
const title=inProject?pname(x):known(x)?dest(x):'무엇을 도와드릴까요?'
const sub=inProject?(context(x)?'':'목표나 아이디어를 한 줄로 적어 보세요.'):known(x)?(x.g?names[x.b]+' 봇이 답장해요.':roles[x.b]):'한 줄의 메모부터 함께 시작해요.'
return '<div class="welcome '+(inProject?'inside':'')+'">'+(inProject?tile(context(x)?.icon||'Folder',1):known(x)?(x.g?tile('Users'):bot(x.b)):logo)+'<h1>'+esc(title)+'</h1>'+(sub?'<p>'+sub+'</p>':'')+'</div>'+(inProject?srcCard(x):'')+
(has?'<div class="label">이어서 하기</div>'+ (next?row('past0',tile('History',1),esc(next.text.slice(0,54)),dest(next)):row('paused',tile('LockKeyhole',3),'로그인 오류 확인','로그인 만료로 중단 · '+projects[base])):'')+
'<div class="example">'+ideas.map(([icon,text],j)=>btn('idea'+j,tile(icon,[1,0,2][j])+'<strong>'+text+'</strong>'+ic(!known(x)&&j===2?'ChevronRight':'ArrowUpRight'),'idea')).join('')+'</div><small class="hint">보내기 전에 내용을 고칠 수 있어요.</small>'
}
const by=(n=null)=>'<div class="by">'+(n===null?logo:bot(n))+(n===null?'AgentFlow':names[n])+'</div>'
function bubble(x){
const long=x.text.length>95||x.text.split('\n').length>3
const brief=Array.from(x.text.replace(/\s+/g,' ')).slice(0,28).join('')
return '<div class="bubble">'+(long?'<details><summary><span>'+esc(brief)+'…</span><b>요청 전문 보기</b></summary><div>'+esc(x.text)+'</div></details>':esc(x.text))+(x.file&&mode!=='route'?'<small>note.txt</small>':'')+'</div>'
}
function projectCard(){
return bubble(pending)+by()+'<h2 tabindex="-1">어느 프로젝트를 볼까요?</h2><p>한 곳을 고르면 요청할 내용을 확인할 수 있어요.</p><div class="list">'+(isPR(pending)?[base,base===0?1:0]:[4,5,base]).map(j=>row('pick'+j,tile('Folder',1),projects[j])).join('')+row('other',ic('Search'),'다른 프로젝트 찾기')+'</div>'+btn('cancel','초안으로 돌아가기','link')
}
function routing(){
let x=pending
return bubble(x)+by()+'<h2 tabindex="-1">'+(x.g?'그룹에 공유할까요?':'이대로 요청할까요?')+'</h2><div class="card">'+
'<div class="line">'+(x.g?tile('Users'):bot(x.b))+copy(dest(x),x.g?'PR 리뷰와 UI 디자인 모두에게 공개':roles[x.b])+btn('change','변경'+ic('ChevronDown'),'link')+'</div>'+
(x.g?'<p>'+names[x.b]+' 봇이 답장해요.</p>':'')+(pname(x)?btn('other',projectLabel(x)+ic('ChevronDown'),'scope'):'')+
(context(x)?'<small class="based">'+context(x).title+'</small>':'')+'<div class="meta">'+ic('ShieldCheck')+'읽기 전용 · 파일 변경 없음</div>'+(x.file?'<small>예시 파일 note.txt 포함</small>':'')+
'<div class="actions">'+btn('cancel','취소','secondary')+btn('confirm',(x.g?'그룹':names[x.b])+'에 보내기','primary','',!online)+'</div></div>'+
(online?'<small class="hint">아직 전달하지 않았어요.</small>':retry())
}
function retry(){return btn('device',ic('WifiOff')+'전송 안 됨 · 다시 연결','link warning')}
function result(x){
const pr=x.b===1&&/918/.test(x.text)&&context(x)===contexts[2]
let body
const card=x.p!==null&&!x.g&&(x.b===3||x.b===context(x)?.helper)?cards(x):''
if(card)body=card
else if(pr)body='<h2>병합 전에 검사 1건을 확인해 주세요.</h2><p>PR #918에서 재연결 후 같은 알림이 두 번 왔어요.</p>'+row('proof',tile('CircleAlert',3),'알림 중복 테스트 실패','실행 기록 확인')+'<div class="meta">'+ic('CircleCheck')+'나머지 검사 8개 통과</div>'
else if(x.b===null&&x.text===note)body='<h2>팀 공지 초안</h2><p class="note">안녕하세요, 이번 회의 시간이 금요일 오후 3시로 변경됐습니다. 참석에 참고해 주세요. 감사합니다.</p><small>외부에 보내지 않았어요.</small>'
else if(x.b===null&&x.text===todo)body='<h2>내일 회의 준비</h2>'+['참석자 확인','안건 정리','자료 공유'].map((t,j)=>'<label><input type="checkbox" data-item="'+j+'" '+(x.done[j]?'checked':'')+'>'+t+'</label>').join('')+'<small>이 대화에서만 표시됩니다.</small>'
else if(x.b===3)body='<h2>담당자에게 요청을 전달했어요.</h2><p>답변을 기다리고 있어요. 파일 변경은 요청하지 않았어요.</p>'
else if(x.b!==null)body='<h2>요청을 확인했어요.</h2><p>'+roles[x.b]+'에 필요한 내용을 살펴볼게요.</p><small>시안용 응답 · 실제 작업 없음</small>'
else body='<h2>어떤 형태로 정리해 드릴까요?</h2><p>핵심만 짧게 요약하거나, 할 일로 나눠 볼 수 있어요.</p>'+btn('summary','요약 요청을 초안에 넣기','link')
return bubble(x)+by(x.b)+'<div class="card result" tabindex="-1">'+(pname(x)?'<div class="meta">'+projectLabel(x)+' · 읽기 전용</div>':'')+(x.g?'<small>릴리즈 점검 · PR 리뷰와 UI 디자인에게 공개</small>':'')+body+'</div><div class="after">'+(pr?btn('plan',ic('PencilLine')+'수정 계획 요청 쓰기','link'):body.includes('class="note"')?btn('edit',ic('PencilLine')+'초안 편집','link'):'')+btn('new',ic('SquarePen')+'새 대화','link')+'</div>'
}
function proof(){return '<small>'+projects[last.p]+' · PR #918</small><h2>알림 중복 테스트</h2><p>재연결 후 같은 요청에 대한 알림 수를 비교했어요.</p><dl><dt>예상</dt><dd>1건</dd><dt>실제</dt><dd class="warning">2건</dd><dt>근거</dt><dd>reconnect.spec.ts · 42행</dd></dl><small>예시 기록 · 읽기 전용</small>'}
function composer(){
const x=st(),chosen=known(x)
return '<div class="dock">'+(!online?retry():'')+(chosen?'<div class="target">'+btn('switch',(x.g?ic('Users'):bot(x.b))+copy(dest(x),x.g?[pname(x),'두 봇에게 공개',names[x.b]+' 답장'].filter(Boolean).join(' · '):pname(x)?(mode==='home'&&x.b===3?'':pname(x)):'개인 대화')+ic('ChevronDown'),'scope')+round('unset','X','대상 해제')+'</div>':'')+
'<div class="composer">'+(x.file?btn('file',ic('Paperclip')+'note.txt'+ic('X'),'file','첨부 제거'):'')+
'<div class="type">'+round('tools','Plus','파일 및 도구')+'<textarea rows="1" aria-label="메시지" data-home-bots="딥 드릴|글 다듬기|일정 도우미|PR 리뷰|UI 디자인" placeholder="'+(chosen?'요청을 입력하세요':'메시지를 입력하세요')+'">'+esc(x.text)+'</textarea>'+btn('send',ic('ArrowUp'),'send',chosen?dest(x)+'에 보내기':'AgentFlow에 요청하기',!x.text.trim()||!online)+'</div></div></div>'
}
function resizeComposer(){
const t=$('textarea');if(!t)return
t.style.height='1px';t.style.height=Math.min(t.scrollHeight+1,Math.min(116,innerHeight*.22))+'px'
idBtn('send').disabled=!online||!st().text.trim()
}
function draw(f){
const editable=['home','result'].includes(mode)
root.className=(fold?'fold ':'')+(detail?'split':'')
root.innerHTML=(mobile?'':sidebar())+'<section class="surface">'+head()+'<main><div class="center '+mode+'">'+(mode==='home'?start():mode==='project'?projectCard():mode==='route'?routing():mode==='wait'?'<div role="status">'+by()+'<h2>요청을 전달했어요.</h2><p>'+dest(last)+'에서 확인 중입니다.</p></div>':result(last))+'</div></main>'+(editable?composer():'')+(mobile&&editable?nav():'')+'</section>'+(detail?'<section class="proof">'+dialogHeading('실행 기록','shut')+proof()+'</section>':'')
resizeComposer()
if(mode==='route'&&innerHeight<540)$('main').scrollTop=$('main').scrollHeight
if(f){const el=f==='draft'?$('textarea'):f==='title'?$('.center [tabindex]'):idBtn(f);el?.focus({preventScroll:true});if(f==='draft'&&el)el.setSelectionRange(el.value.length,el.value.length)}
}
function dialogHeading(title,key='close'){return '<div class="line"><h2 id="dialog-title" class="grow">'+title+'</h2>'+round(key,'X','닫기')+'</div>'}
function modal(title,body){dlg.innerHTML=dialogHeading(title)+body;dlg.setAttribute('aria-labelledby','dialog-title');dlg.showModal();dlg.scrollTop=0}
function choose(changing=false){
const prefix=changing?'setB':'openB'
modal(changing?'요청 대상 변경':'내 봇과 그룹','<div class="list">'+[4,5,1,0,2,...(changing&&pending?.p!==null?[3]:[])].map(j=>row(prefix+j,bot(j),names[j],roles[j])).join('')+row('group',tile('Users',1),'릴리즈 점검','PR 리뷰와 UI 디자인 모두에게 공개')+'</div>')
}
function projectList(key='openP'){
modal('프로젝트 찾기','<input type="search" placeholder="이름으로 검색" aria-label="프로젝트 검색"><div class="list">'+projects.map((p,j)=>row(key+j,ic('Folder'),p)).join('')+'</div><p id="empty" hidden>일치하는 프로젝트가 없어요.</p>')
}
function historyList(){modal('최근 대화',records.length?'<div class="list">'+records.map((x,j)=>row('past'+j,x.b===null?logo:bot(x.b),esc(x.text.slice(0,45)),[dest(x),pname(x)].filter(Boolean).join(' · '))).join('')+'</div>':'<p>아직 대화가 없어요. 홈에서 첫 요청을 작성하세요.</p>')}
function home(k='home',x=blank()){
current=k;drafts[k]??=x;last=null;pending=null;detail=false;mode='home';draw('draft')
}
function guard(x){
if(!online||!x.text.trim())return false
if(/(^|\s)@/.test(x.text)){modal('누구에게 요청할까요?','<p>멘션이 포함되어 있어 보내지 않았어요. 입력한 이름을 지우고 봇 목록에서 직접 선택하세요.</p>'+btn('cancel','초안으로 돌아가기','secondary'));return false}
if(x.file&&x.b===3){modal('첨부를 먼저 확인하세요','<p>프로젝트 담당자에게는 첨부파일을 보낼 수 없어요. 초안과 파일은 그대로 두었습니다.</p>'+btn('cancel','초안으로 돌아가기','secondary'));return false}
return true
}
function dispatch(x){
if(mode==='wait'||!guard(x))return
last={...x,source:x.source===undefined?selected(x.p):x.source,done:[false,false,false],uid:++serial}
records.unshift(last);audit('send',last)
drafts[current]={...st(),text:'',file:false};current='chat'+last.uid;drafts[current]={...x,source:last.source,text:'',file:false}
pending=null;mode='wait';detail=false;draw()
setTimeout(()=>{mode='result';draw('title')},580)
}
function submit(){
const x=st()
if(!guard(x))return
if(x.p!==null&&([writing,headline].includes(x.text)&&context(x)!==contexts[0]||[schedule,invite].includes(x.text)&&context(x)!==contexts[1]))return modal('자료를 다시 확인해 주세요','<p>지금 선택한 자료와 요청이 달라요. 초안을 유지하고 전송을 멈췄어요.</p>'+btn('close','초안으로 돌아가기','secondary'))
if(x.p!==null&&isPR(x)&&context(x)!==contexts[2]){
return modal('검토할 자료를 확인해 주세요','<p>지금 선택한 자료에서 코드 변경 내역을 찾지 못했어요. 초안은 이곳에 남겨 뒀어요.</p>'+btn('close','초안으로 돌아가기','secondary'))
}
if(x.p!==null&&x.b===3&&context(x)&&[writing,headline,schedule,invite,sample].includes(x.text)&&translate(x)!==3&&context(x).helper===translate(x)){
 pending={...x,b:translate(x)};mode='route';detail=false;return draw('title')
}
if(x.g&&(!needs(x)||x.p!==null)){pending={...x};mode='route';detail=false;return draw('title')}
if(!needs(x)||x.p!==null)return dispatch(x)
if(!linked)return modal('프로젝트가 필요해요','<p>자료를 보려면 프로젝트를 먼저 연결하세요. 지금 쓴 내용은 유지돼요.</p>'+btn('connect','예시 프로젝트 연결','primary'))
pending={...x,b:x.b??(wrong?2:translate(x))}
detail=false;mode='project';draw('title')
}
function insert(t,force=false){
if(!force&&st().text){picked=t;return modal('작성 중인 글이 있어요','<p>지금 글을 유지하고 뒤에 추가할까요?</p><div class="actions">'+btn('keep','취소','secondary')+btn('append','뒤에 추가','primary')+'</div>')}
st().text+=(st().text?'\n':'')+t;draw('draft')
}
document.addEventListener('click',e=>{
const k=e.target.closest('button')?.dataset.k;if(!k||mode==='wait')return
if(dlg.open)dlg.close()
const x=st(),n=Number(k.match(/\d+$/)?.[0])
if(k==='close')return
if(k==='shut'){detail=false;return draw('proof')}
if(k==='cancel'){pending=null;wrong=false;mode=last?'result':'home';return draw('draft')}
if(k==='rail'){if(compact())return modal('메뉴',navList()+btn('projects',ic('Folder')+'프로젝트','link')+btn('new',ic('SquarePen')+'새 대화','link'));fold=!fold;return draw('rail')}
if(k==='home'||k==='new')return home()
if(k==='device'){
 if(!online){online=true;return draw(mode==='route'?'confirm':'draft')}
 return modal('기기 연결',linked?'<p>Studio Mac에 연결됐어요.</p>'+btn('loss','연결 끊김 체험','secondary'):'<p>연결하지 않아도 글을 다듬고 할 일을 정리할 수 있어요.</p>'+btn('connect','예시 프로젝트 연결','primary'))
}
if(k==='loss'){online=false;return draw('device')}
if(k==='connect'){linked=true;draw();if(needs(x))return submit();return projectList()}
if(k==='inbox')return modal('확인','<p>지금 승인할 요청은 없어요. 파일 변경이 필요하면 여기서 확인할 수 있어요.</p>')
if(k==='paused')return modal('로그인 오류 확인','<p>이전 작업이 멈췄어요. 연결을 확인한 뒤 해당 작업에서 다시 시도하세요.</p>'+btn('device','기기 연결 확인','secondary'))
if(k==='history')return historyList()
if(k==='panel'||k==='proof'){
 if(mode!=='result'||last.b!==1||context(last)!==contexts[2]||!last.text.includes('918'))return modal('작업 패널','<p>진행 중인 작업이 없어요. 검사 기록이 있는 결과에서 근거를 열어 보세요.</p>')
 if(mobile||innerWidth<1080)return modal('실행 기록',proof())
 detail=!detail;return draw(detail?'shut':'proof')
}
if(k==='projects')return linked?projectList():modal('프로젝트 연결','<p>예시 프로젝트로 작업을 시작해 보세요.</p>'+btn('connect','예시 프로젝트 연결','primary'))
if(k==='other')return projectList('pick')
if(k==='change')return choose(true)
if(k==='switch'&&x.b===3&&linked)return projectList()
if(k==='switch'||k==='bots')return choose(!!pending)
if(k==='tools')return modal('파일 및 도구','<div class="list">'+row('file',ic('Paperclip'),x.file?'첨부 제거':'예시 파일 첨부','note.txt')+row('bots',ic('AtSign'),'봇이나 그룹 선택','대상별 초안을 따로 보관해요')+row('projects',ic('Folder'),'프로젝트에서 시작')+'</div>')
if(k==='file'){x.file=!x.file;return draw('draft')}
if(k==='group')return modal('릴리즈 점검','<p>PR 리뷰와 UI 디자인이 모두 읽어요. 답장할 봇을 고르세요.</p><div class="list">'+[1,2].map(j=>row('reply'+j,bot(j),names[j])).join('')+'</div>')
if(k.startsWith('past')){last=records[n];current='chat'+last.uid;mode='result';pending=null;detail=false;return draw('title')}
if(k.startsWith('pick')){
 if(pending.p!==null&&n!==pending.p&&[writing,headline,schedule,invite,nextStep,sample].includes(pending.text)){
 return modal('프로젝트를 바꿀까요?','<p>다른 프로젝트에 원래 요청을 보내지 않도록 새 입력창을 열어요. 지금 초안은 원래 위치에 남아요.</p><div class="actions">'+btn('close','취소','secondary')+btn('openP'+n,'새 프로젝트 열기','primary')+'</div>')
 }
 if(isPR(pending)&&!sources(n).includes(2))return modal('코드 변경 내역이 없어요','<p>이 예시 프로젝트에는 검토할 코드가 없어요. 요청은 보내지 않았어요.</p>'+btn('other','다른 프로젝트 찾기','primary'))
 pending.p=n;pending.source=isPR(pending)?2:selected(n);mode='route';return draw('title')}
if(k.startsWith('openP'))return home('p'+n,{...blank(),p:n,b:3})
if(k.startsWith('setB')||k.startsWith('openB')||k.startsWith('reply')){
 const g=k.startsWith('reply')
 if(pending){pending.g=g;pending.b=n;if(pending.p!==null)mode='route';return draw('title')}
 const p=mode==='home'&&current.startsWith('p')?x.p:null
 return home((p===null?'':'p'+p+'-')+(g?'g':'b')+n,{...blank(),b:n,g,p})
}
if(k==='unset')return home()
if(k==='keep')return draw('draft')
if(k==='append')return insert(picked,true)
if(k.startsWith('idea')){
 if(x.p===null&&x.b===null&&n===2)return linked?projectList():modal('프로젝트 연결','<p>프로젝트를 연결하면 최근 자료를 이어서 볼 수 있어요.</p>'+btn('connect','예시 프로젝트 연결','primary'))
 return insert(suggested(x)[n][2])
}
if(k==='source')return recent(x)
if(k.startsWith('src')){
 if(x.text||x.file)return modal('작성 중인 요청이 있어요','<p>초안과 첨부를 지우거나 요청을 마친 뒤 자료를 바꿔 주세요.</p>'+btn('close','확인','secondary'))
 recently[x.p]=n;return draw('source')
}
if(k==='edit')return insert($('.note').innerText)
if(k==='plan')return insert('PR #918의 알림 중복을 해결할 계획을 세워 줘.')
if(k==='summary')return insert('핵심만 세 줄로 요약해 줘.')
if(k==='send')return submit()
if(k==='confirm'&&mode==='route'&&pending&&(pending.p!==null||!needs(pending)))return dispatch(pending)
})
document.addEventListener('input',e=>{
if(e.target.matches('textarea')){st().text=e.target.value;resizeComposer()}
if(e.target.matches('input[type=search]')){let count=0;for(const el of dlg.querySelectorAll('.row')){el.hidden=!el.textContent.includes(e.target.value.trim());if(!el.hidden)count++}$('#empty').hidden=count>0}
if(e.target.dataset.item!==undefined)last.done[Number(e.target.dataset.item)]=e.target.checked
})
document.addEventListener('keydown',e=>{
if(e.isComposing||e.keyCode===229||dlg.open||mode==='wait')return
if(e.key==='Escape'){if(detail)idBtn('shut').click();else if(pending)idBtn('cancel').click()}
if(e.target.matches('textarea')&&e.key==='Enter'&&(e.ctrlKey||e.metaKey)){e.preventDefault();submit()}
if(e.key==='k'&&(e.ctrlKey||e.metaKey)){e.preventDefault();historyList()}
})
window.addEventListener('resize',()=>{resizeComposer();if(detail&&innerWidth<1080){detail=false;draw();modal('실행 기록',proof())}})
const presets={writing:4,event:5,empty:6,mixed:7}
if(scene in presets){
 const j=presets[scene];current='p'+j;drafts[current]={...blank(),p:j,b:3}
}
if(scene==='scoped'){current='p'+base;drafts[current]={...blank(),p:base,b:3}}
if(['draft','project','route','wrong','long','offline','done','proof','team','text','todo'].includes(scene)){
 const x=st();x.text=scene==='text'?note:scene==='todo'?todo:sample
 if(scene==='long'){x.text+='\n'+('변경대상_'.repeat(65)+'readme.md\n').repeat(2);x.file=true}
 if(['done','proof','text','todo'].includes(scene)){
 last={...x,b:['done','proof'].includes(scene)?1:null,p:['done','proof'].includes(scene)?base:null,uid:++serial,done:[false,false,false]};records.push(last)
 drafts.home=blank();current='chat'+last.uid;drafts[current]={...last,text:''};mode='result'
 }else if(scene!=='draft'){
 pending={...x,p:scene==='project'?null:base,b:wrong?2:1,g:scene==='team'};mode=scene==='project'?'project':'route';online=scene!=='offline'
 }
}
draw()
document.addEventListener('toggle',e=>{if(e.target.matches('.bubble details'))e.target.querySelector('b').textContent=e.target.open?'접기':'요청 전문 보기'},true)
if(scene==='proof')idBtn('proof').click()
