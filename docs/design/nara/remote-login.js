const KM='Kimi',LGL=[CL,CX,AG,KM,OW]
const LGP={
[CL]:{officialLogin:true,identityVerification:true,isolatedMultiProfile:true,individualLogout:true,apiKey:true,interaction:'host_browser',authorizationUrl:'https://claude.example.com/oauth/authorize',by:'구독 또는 API 키',loginCommand:'claude login'},
[CX]:{officialLogin:true,identityVerification:true,isolatedMultiProfile:true,individualLogout:true,apiKey:true,interaction:'device_code',deviceUserCode:'WXYZ-1234',deviceVerificationUrl:'https://codex.example.com/device',by:'구독 또는 API 키',loginCommand:'codex login'},
[AG]:{officialLogin:true,identityVerification:true,isolatedMultiProfile:false,individualLogout:false,apiKey:false,interaction:'host_browser',authorizationUrl:'https://agy.example.com/oauth/authorize',by:'Google 계정',loginCommand:'agy login'},
[KM]:{officialLogin:true,identityVerification:true,isolatedMultiProfile:true,individualLogout:true,apiKey:true,interaction:'device_code',deviceUserCode:'KQ7M-52RD',deviceVerificationUrl:'https://kimi.example.com/device',by:'구독 또는 API 키',loginCommand:'kimi login'},
[OW]:{officialLogin:false,identityVerification:false,isolatedMultiProfile:false,individualLogout:false,by:'주소만 넣으면 돼요',add:'sheet:n_acctown'}}
const lgM=d=>!!(d.officialLogin&&d.identityVerification&&d.isolatedMultiProfile),lgO=d=>!!(d.isolatedMultiProfile&&d.individualLogout)
const HL=[{id:'mac',n:'이 Mac',pn:'집 Mac',ic:'pc',m:'normal',ok:1,ac:{[CL]:1,[CX]:1,[AG]:1,[OW]:1}},{id:'seoul',n:'서울 클라우드',ic:'cld',m:'normal',ac:{}},{id:'mini',n:'사무실 Mac Mini',ic:'pc',m:'offline',ok:1,ac:{[CL]:1}}]
const HMT={normal:'연결됨',connecting:'연결하는 중',adopting:'옮기는 중이에요','boot-hold':'멈춰 있어요',quarantine:'읽기만 돼요',offline:'끊김'}
const hls=()=>[...HL,...S.hl],hof=id=>hls().find(h=>h.id==id)||HL[0],hn=(id=S.host)=>{const h=hof(id);return ph()&&h.pn||h.n},hne=id=>esc(hn(id)),hmo=id=>S.hm[id]||hof(id).m
const acn=(h,p)=>(hof(h).ac[p]||0)+(S.lga[h+'/'+p]||0),acL=()=>LGL.filter(p=>acn(S.host,p))
const {limit:LG_MAX,normalize:lgNorm,mark:lgMark}=NaraAccountName
const lgPage=()=>!ph()&&S.setOpen?S.setPage:S.at
const lgRecs=(h,p)=>Z.v['lg/accts/'+h+'/'+p]||[]
const lgAddRec=(h,p,name)=>{const k='lg/accts/'+h+'/'+p,cur=lgRecs(h,p);if(!cur.some(x=>lgNorm(x).toLowerCase()==lgNorm(name).toLowerCase()))Z.v[k]=[...cur,name]}
const lgNames=(h,p)=>{if(!p)return[];const base=[];if(hof(h).ac[p]>0&&LGP[p]?.officialLogin){if(h==HL[0].id&&typeof APA!='undefined'&&APA[p])base.push(...APA[p].map(x=>x[0]));else base.push('내 계정')}return[...base,...lgRecs(h,p)]}
const lgVal=(raw,h=S.host,p=null)=>NaraAccountName.validate(raw,lgNames(h,p))
const lgHint=(raw,h,p,tried)=>{const r=lgVal(raw,h,p);if(!r.ok){if(r.reason=='empty'&&!tried)return{role:'status',bad:0,msg:'이 계정을 구분할 이름을 14자 이내로 입력해 주세요.'};return{role:'alert',bad:1,msg:r.msg}}const mk=lgMark(r.name),same=p?lgNames(h,p).filter(x=>lgMark(x)==mk).length:0;return{role:'status',bad:0,msg:same?`앞 글자가 같은 계정이 있어 입력창 배지에 번호를 붙여 구분해요. (${mk}${same+1})`:`모델 선택기에서 '${r.name}' 이름으로 표시돼요.`}}
const lgKeyProv=()=>LGP[S.ac]?.apiKey?S.ac:LGL.find(p=>LGP[p].apiKey)||CL
const lgCmdProv=()=>LGP[S.ac]?.loginCommand?S.ac:LGL.find(p=>LGP[p].loginCommand)||CL
const lgIsNewSheet=()=>S.lgFlow=='new'||!S.lgFlow&&lgPage()=='acctadd'
const lgNameFld=(key,p,scope,inSh=0)=>{const raw=val(key,''),tried=S.lgTried==scope,tp=p||S.lgProv||null,ht=lgHint(raw,S.host,tp,tried),id='lgh-'+scope;return sh('form','적는 칸',`<span>계정 이름 (필수)</span><input required data-z="${key}" data-lg-name="${esc(p||'')}" data-lg-scope="${scope}" maxlength="${LG_MAX}" placeholder="예) 업무용" value="${esq(raw)}" autocomplete="off" autocapitalize="off" spellcheck="false" aria-required="true" aria-invalid="${ht.bad?'true':'false'}" aria-describedby="${id}"><p id="${id}" class="a-t caption" data-lg-hint="${scope}" role="${ht.role}" style="padding:${inSh?'4px 0 0':'4px 8px 0'};color:${ht.bad?'var(--red)':'var(--fg3)'}">${esc(ht.msg)}</p>`,'a-f','label')}
const lgGate=ok=>ok?'':'disabled'
const lgClearDraft=(add=0)=>{delete Z.v['lg/name'];S.lgFlow='';if(add){delete Z.v['lg/name/add'];S.lgTried='';S.lgProv=''}}
const lgFocus=scope=>setTimeout(()=>{const el=document.querySelector(`[data-lg-scope="${scope}"]`);el?.focus({preventScroll:true})},0)
const lgPendKey=(h,p,adding)=>h+'/'+p+'/'+(adding?'add':'login')
const lgSyncInp=el=>{const key=el.dataset.z,scope=el.dataset.lgScope,p=el.dataset.lgName||null;Z.v[key]=el.value;if(scope=='add')S.lgProv='';const ht=lgHint(el.value,S.host,p||S.lgProv||null,S.lgTried==scope);el.setAttribute('aria-invalid',ht.bad?'true':'false');const h=document.querySelector(`[data-lg-hint="${scope}"]`);if(h){h.textContent=ht.msg;h.setAttribute('role',ht.role);h.style.color=ht.bad?'var(--red)':'var(--fg3)'}if(scope=='sheet'){const ok=lgVal(el.value,S.host,p).ok;for(const b of document.querySelectorAll('.sheet [data-lg-gate="1"]'))b.disabled=!ok}}
document.addEventListener('input',e=>{if(e.target?.dataset?.lgScope)lgSyncInp(e.target)})
const lgNeed=o=>!!o.isNew||acn(o.h,o.p)==0
document.addEventListener('click',e=>{if(S.tab!='job'||dis()||lgPage()!='acctadd'||S.sheet)return;const b=e.target.closest('[data-a]');if(!b||b.disabled)return;const a=b.dataset.a;let p=null,isSheet=0;if(a.startsWith('lgo:')){p=a.slice(4);if(lgon(p))return}else if(a=='sheet:n_acctown'){p=OW;isSheet=1}else if(a=='sheet:n_ac_key'){p=lgKeyProv();isSheet=1}else if(a=='sheet:n_ac_cmd'){p=lgCmdProv();isSheet=1}else return;const r=lgVal(val('lg/name/add',''),S.host,p);if(!r.ok){e.preventDefault();e.stopImmediatePropagation();S.lgTried='add';S.lgProv=p;toast(r.msg);draw();lgFocus('add');return}Z.v['lg/name']=r.name;if(isSheet)S.lgFlow='new'},true)
const far=()=>S.host!=HL[0].id,fjk=()=>'@'+S.host,fch=()=>!!S.said[fjk()]?.length,chx=()=>far()&&!fch()?'new':'chat'
const FJ={k:'chat',t:'새 대화',kind:'새 대화',who:'',ph:'이어서 시키기',mo:['처음'],flow:[],cur:[],bad:[],ask:{},add:[()=>''],rows:{},p:'프로젝트 없음',get w(){const m=Z.v['mdl/'+fjk()];return(m?LGL.find(p=>p==m.split(':')[0]):lgp0())||acL()[0]||CL}}
const fsy=()=>{if(far()){if(S.at=='chat'&&S.job!=fjk()){if(S.job[0]!='@')S.fj=[S.job,S.mo];S.job=fjk();S.mo=0}}else if(S.job[0]=='@'){[S.job,S.mo]=S.fj||['J05',1]}}
const rlt={},aft=(k,ms,ok,f)=>{clearTimeout(rlt[k]);rlt[k]=setTimeout(()=>{if(ok()){f();draw()}},ms)}
const LGD=['start','wait','check'],LGC=()=>S.lg||{p:CL,h:'seoul',st:'terms',fr:''},lgw=()=>!!S.lg&&LGD.includes(S.lg.st),lgon=p=>lgw()&&S.lg.p==p&&S.lg.h==S.host,frn=()=>(ph()||!S.setOpen)&&['new','chat'].includes(S.at)?S.at:''
const LUF='직접 주소 붙여넣기',luk=()=>openKey(LUF,'n_login')
const lgc=(o,v)=>{const key=lgPendKey(o.h,o.p,o.isNew);S.lgc={...S.lgc,[key]:v?{state:v,name:o.name||''}:null}},lgm=o=>{if([...LGD,'expired','recheck'].includes(o.st))lgc(o,o.br||o.st=='recheck'&&!o.cx?2:1)}
const lgs=st=>{const o=S.lg={...LGC(),st};delete Z.v['lg/url'];if(st=='terms'||st=='name'||st=='pick')return;const needN=lgNeed(o);if(needN)o.isNew=true;if(needN&&['start','check','ok'].includes(st)){const r=lgVal(o.name,o.h,o.p);if(!r.ok){o.st=(hof(o.h).ok||S.lgt[o.h])?'name':'terms';S.lgTried='sheet';toast(r.msg);return}o.name=r.name}S.lgt={...S.lgt,[o.h]:1};if(st=='start'){o.br=o.cx=0;delete S.open[luk()]}if(['start','ok','fail'].includes(st))lgc(o,0);if(st=='ok'){const pn=o.isNew?o.name:'';if(o.isNew)S.lga={...S.lga,[o.h+'/'+o.p]:(S.lga[o.h+'/'+o.p]||0)+1};if(o.isNew&&pn){lgAddRec(o.h,o.p,pn);lgClearDraft(1)}if(S.sheet!='n_login'){S.lg=null;toast(`${hne(o.h)}에 ${wn(o.p)}${pn?` (${pn})`:''} 계정을 연결했어요`)}}
if(st=='start')aft('lg',900,()=>S.lg===o,()=>lgs('wait'));if(st=='check')aft('lg',1400,()=>S.lg===o,()=>lgs(o.cx&&!o.br?'fail':'ok'))}
const opn1=h=>!!(S.xall||S.open[openKey(h)])
const LGF={fail:['로그인하지 못했어요','브라우저에서 로그인을 허용하지 않았어요. 다시 시도하면 새로 시작해요.','bad'],recheck:['로그인됐는지 확인하지 못했어요','로그인을 마쳤다면 다시 확인해 주세요.',''],expired:['시간이 지나 로그인이 끝났어요','5분 안에 마치면 돼요. 다시 시도하면 새 코드나 주소를 받아요.','']}
const LGB=(o,pv)=>{const d=LGP[o.p],no=act('lgx','취소'),needN=!pv&&lgNeed(o),nmOk=!needN||lgVal(val('lg/name',o.name||''),o.h,o.p).ok,nmTag=o.isNew&&o.name?`'${esc(o.name)}' 계정`:'',more=CP(nmTag?`${nmTag}으로 진행 중이에요. 로그인을 마치면 여기서 자동으로 이어져요.`:'로그인을 마치면 여기서 자동으로 이어져요.')
if(!pv&&!amo())return NEED('로그인은 컴퓨터에서 해요.')
if(o.st=='pick')return(needN?lgNameFld('lg/name',null,'sheet',1):'')+G('',LGL.filter(p=>LGP[p].officialLogin).map(p=>[logo(p),wn(p),LGP[p].by,'','lgp:'+p]))
if(o.st=='name')return say('새 계정 이름을 먼저 정해 주세요.')+lgNameFld('lg/name',o.p,'sheet',1)+AC(act('lgt','다음','p',`data-lg-gate="1" ${lgGate(nmOk)}`),no)
if(o.st=='terms')return say('내 구독을 이 컴퓨터에서 써도 되는지 약관을 확인해 주세요.')+(needN?lgNameFld('lg/name',o.p,'sheet',1):'')+CP(`${hne(o.h)}에서는 처음 한 번만 물어요.`)+AC(act('lgt','확인하고 로그인','p',needN?`data-lg-gate="1" ${lgGate(nmOk)}`:''),act(T('브라우저에서 약관을 열었어요'),'약관 보기'),no)
if(o.st=='start')return C.run(o.p,nmTag?`${nmTag} 로그인을 준비하는 중`:'로그인을 준비하는 중','2초','run')+AC(no)
if(o.st=='check')return C.run(o.p,nmTag?`${nmTag}을 확인하는 중`:'계정을 확인하는 중','3초','run')+AC(no)
if(o.st=='ok')return C.note('연결됐어요',`이제 ${hne(o.h)}에서 ${wn(o.p)}${o.name?` (${esc(o.name)})`:''} 계정을 써요.`,'','','ok')+AC(act('lgx',o.fr?'대화로 돌아가기':'닫기','p'))
if(LGF[o.st]){const[t,b,k]=LGF[o.st],pfx=nmTag?`${nmTag}: `:'';return C.note(t,o.st=='fail'&&o.cx?`${pfx}로그인이 끝나지 않았어요. 다시 시도하면 새로 시작해요.`:pfx+b,'','',k)+AC(o.st=='recheck'?act('lgv','다시 확인','p'):act('lgr','다시 시도','p'),act('lgx','닫기'))}
if(d.deviceUserCode)return say('브라우저에서 이 코드를 넣어 주세요.')+C.num([['기기 코드',d.deviceUserCode,'4분 12초 남음']])+more+AC(act('lgb','코드 복사하고 열기','p'),act(T('코드를 복사했어요'),'코드만 복사'),no)
const op=opn1(LUF);return say('브라우저에서 로그인해 주세요.')+more+sec(LUF,FI('주소',`<input data-z="lg/url" placeholder="http://127.0.0.1:…" value="${esq(val('lg/url',''))}" autocomplete="off" autocapitalize="off" spellcheck="false">`)+CP('자동으로 이어지지 않을 때만 써요. 로그인한 뒤 브라우저 주소창의 주소를 그대로 붙여 주세요.'))+(op?AC(act('lgu','주소 보내기','p'),act('lgb','브라우저에서 로그인'),no):AC(act('lgb','브라우저에서 로그인','p'),no))}
const LGV=o=>{const q=S.open;S.open={...q,[openKey(LUF)]:!!o.op};try{return LGB(o,1)}finally{S.open=q}}
X.login={get t(){const o=LGC();return o.st=='pick'?'어떤 AI에 로그인할까요?':`${wn(o.p)} 로그인`},p:'acct',sh:1,b:()=>LGB(LGC())}
const LGA=()=>G('쓰는 순서',LGL.filter(p=>LGP[p].officialLogin||acn(S.host,p)).map(p=>{const n=acn(S.host,p),rc=lgRecs(S.host,p),nm=[...(hof(S.host).ac[p]>0?['내 계정']:[]),...rc].join(', ');return n?R(logo(p),wn(p),!LGP[p].officialLogin?(rc.length?`${esc(rc.join(', '))} · 로그인 없이 써요`:'로그인 없이 써요'):`${nm?`${esc(nm)} · `:''}`+(LIM[p]&&S.host==HL[0].id?limS(p):'연결됨'),n>1?`${n}개`:'','ac1:'+p).replace('<button ',`<button aria-current="${(!ph()&&S.setOpen?S.setPage:S.at)=='acct1'&&S.ac==p}" `):li0(`<i class="ld">${logo(p)}</i>`,wn(p),lgon(p)?'로그인하는 중':'로그인이 필요해요','',lgon(p)?amo()?lk('lgo:'+p,'이어 하기'):'':lk('lgo:'+p,'로그인'))}))
const _lgAddB=X.acctadd.b,_lgKeyB=X.ac_key.b,_lgCmdB=X.ac_cmd.b
X.acctadd.b=()=>lgNameFld('lg/name/add',null,'add',0)+_lgAddB()
X.acctown.b=()=>{const ok=lgVal(val('lg/name',''),S.host,OW).ok;return lgNameFld('lg/name',OW,'sheet',1)+fld('주소','http://192.168.0.12:11434')+AC(act('own','연결하기','p',`data-lg-gate="1" ${lgGate(ok)}`))}
X.ac_key.b=()=>{if(!lgIsNewSheet())return _lgKeyB();const p=lgKeyProv(),ok=lgVal(val('lg/name',''),S.host,p).ok;return lgNameFld('lg/name',p,'sheet',1)+fld('키','sk-…','ack')+fld('접속 주소','기본 주소를 써요','acu')+CP('저장에 실패하면 기존 키를 그대로 써요.')+AC(act('lgk','저장','p',`data-lg-gate="1" ${lgGate(ok)}`))}
X.ac_cmd.b=()=>{if(!lgIsNewSheet())return _lgCmdB();const p=lgCmdProv(),ok=lgVal(val('lg/name',''),S.host,p).ok;return lgNameFld('lg/name',p,'sheet',1)+V.code([LGP[p].loginCommand])+AC(act('lgcp','복사','p',`data-lg-gate="1" ${lgGate(ok)}`),act('lgd','다시 확인','',`data-lg-gate="1" ${lgGate(ok)}`))}
const LGN=()=>G('어떤 AI인가요?',LGL.map(p=>{const d=LGP[p],n=acn(S.host,p);return n&&d.officialLogin&&!lgM(d)?li0(`<i class="ld">${logo(p)}</i>`,wn(p),'이 AI는 계정을 하나만 쓸 수 있어요','연결됨'):[logo(p),wn(p),n&&d.officialLogin?'계정을 하나 더 로그인해요':d.by,'',d.add||'lgo:'+p]}))
const lgp0=()=>{const m=Z.v['mdl/new'];return m?LGL.find(p=>p==m.split(':')[0]):LGL.find(p=>wn(p)==val('new//누구에게',''))},acz=()=>{const p=lgp0();return p?!acn(S.host,p):!acL().length}
const newx=()=>S.at=='new'&&(hmo(S.host)!='normal'||acz())
const LGI=()=>{if(hmo(S.host)!='normal')return C.note(`이 컴퓨터는 ${hmo(S.host)=='quarantine'?'지금 읽기만 돼요':'지금 쓸 수 없어요'}`,'다른 컴퓨터를 고르면 시작할 수 있어요.','컴퓨터 바꾸기','sheet:n_host').replace('class="b "','class="b p"');if(!acz())return'';const p=lgp0();if(p&&!LGP[p].officialLogin)return C.note(`이 컴퓨터에 연결된 ${wn(p)}${josa(wn(p))} 없어요`,ph()?`${wn(p)} 연결은 컴퓨터에서 해요.`:'주소를 넣으면 바로 시작할 수 있어요.',ph()?'컴퓨터 바꾸기':wn(p)+' 연결',ph()?'sheet:n_host':LGP[p].add).replace('class="b "','class="b p"');const t=`이 컴퓨터에 로그인된 ${p?wn(p):'AI'} 계정이 없어요`;return amo()?C.note(t,'로그인하면 바로 시작할 수 있어요.','지금 로그인','lgn').replace('class="b "','class="b p"'):C.note(t,'로그인은 컴퓨터에서 해요.')}
const hkn=()=>`${far()?'원격':'로컬'} · ${hn()}`,hnow=()=>pt('row',`<i class="ld">${i(hof(S.host).ic,16)}</i><span class="tx"><b title="${esq(hkn())}">${esc(hkn())}</b><small>${['실행 컴퓨터',hmo(S.host)=='normal'?'':HMT[hmo(S.host)]].filter(Boolean).join(' · ')}</small></span>${i('r',16)}`,'rw ovi hnw','button',`data-shape="실행 컴퓨터 줄" data-a="sheet:n_host" aria-label="실행 컴퓨터: ${esq(hkn())}"`)
const hrow=h=>{const m=hmo(h.id),cur=S.host==h.id,fix={offline:['hrc:','다시 연결'],'boot-hold':['hrc:','다시 시작']}[m];return fix||cur||['connecting','adopting'].includes(m)?li0(`<i class="ld">${m=='connecting'?SPN:i(h.ic,20)}</i>`,hne(h.id),m=='normal'?'':HMT[m],cur?'사용 중':'',fix?lk(fix[0]+h.id,fix[1]):'').replace('class="rw"',`class="rw" aria-current="${cur}"`):R(h.ic,hne(h.id),m=='normal'?'':HMT[m],m=='normal'?HMT[m]:'','hsw:'+h.id)}
const HNO='컴퓨터 추가는 Mac 앱에서 해요.',hno=()=>ph()?NEED(HNO):''
SHT('host','어디서 실행할까요?','dev',()=>G('',[...hls().map(hrow),...(ph()?[]:[['plus','실행 컴퓨터 추가','','',N('hadd')]])])+CP('바꾸면 그 컴퓨터의 프로젝트와 대화가 보여요.')+hno())
SHT('hadd','실행 컴퓨터 추가','dev',()=>G('',[['pc','이미 있는 컴퓨터 연결','주소 한 줄이면 돼요','',N('hadd_ex')],['cld','새 클라우드 만들기','GCP, AWS, Linux 미니서버','',N('hadd_new')]])+hno())
const HAF=['컴퓨터 찾기','일회용 코드 받기','연결 열기','같은 서버인지 확인'].map(x=>[x,[]])
const HFP=['SHA256:9fQ2xV7mLk3TzRw8Yc1NdPb6','SHA256:Jr5uHs0aEo4GiKq2Wm7XyBt9']
const HAR={key:[1,'이 컴퓨터의 키가 아직 등록되지 않았어요','공개 키를 그 컴퓨터에 등록한 뒤 다시 시도해 주세요.'],none:[0,'컴퓨터를 찾지 못했어요','주소가 맞는지, 그 컴퓨터가 켜져 있는지 확인해 주세요.'],changed:[0,'전에 연결한 컴퓨터와 달라요','연결을 멈췄어요. 그 컴퓨터를 관리하는 사람에게 먼저 확인해 주세요.']}
const has=(st,n=0)=>{const o=S.ha={...S.ha,st,n};if(st=='run')aft('ha',700,()=>S.ha===o,()=>n==3?has('ok'):n==0&&!o.ok?has('first'):has('run',n+1))}
const HAB=o=>{const no=act('hax','취소'),z=o?.st,e=HAR[z]
if(!z)return fld('주소','afdesk@100.64.0.12','ha/addr')+sec('더 정하기',fld('키 파일','~/.ssh/id_ed25519','ha/key')+fld('포트','4327','ha/port'))+AC(act('hag','연결하기','p'),no)
if(z=='run')return TR(HAF,o.n)+AC(no)
if(z=='first')return C.note('처음 보는 컴퓨터예요','그 컴퓨터에서 본 지문과 같은지 확인해 주세요.')+FCT([['SSH 지문',HFP[0]]])+AC(act('hay','맞아요','p'),no)
if(z=='ok')return C.note('연결됐어요','이 컴퓨터에서 실행할 수 있어요.','','','ok')+TR(HAF,4)+AC(act('hsv:1','저장하고 바꾸기','p'),act('hsv:0','저장만'))
return C.note(e[1],e[2],'','','bad')+(z=='changed'?FCT([['전에 본 지문',HFP[0]],['지금 지문',HFP[1]]]):TR(HAF,e[0],1))+(z=='changed'?AC(act('hax','닫기','p')):z=='key'?AC(act(T('공개 키를 복사했어요'),'공개 키 복사','p'),act('hat','다시 시도')):AC(act('hat','다시 시도','p'),act('hax','닫기')))}
SHT('hadd_ex','이미 있는 컴퓨터 연결','dev',()=>HAB(S.ha)+hno())
const HCN=[{k:'gcp',n:'GCP',ic:'cld',pm:1,pay:1},{k:'aws',n:'AWS',ic:'cld',pay:1},{k:'linux',n:'Linux 미니서버',ic:'pc'}]
SHT('hadd_new','새 클라우드 만들기','dev',()=>{const c=HCN.find(x=>x.k==S.hc)||HCN[0],g=act(D('브라우저에서 안내를 열었어요'),'안내 보기',c.pm?'':'p');return G('어디에 만들까요?',HCN.map(x=>R(x.ic,x.n,x.pm?'PM이 대신 만들 수 있어요':'안내를 보고 직접 만들어요','','hcn:'+x.k).replace('<button ',`<button aria-current="${x==c}" `)))+G('미리 준비할 것',[...(c.pay?[['card','클라우드 계정과 결제']]:[]),['globe','Tailscale 로그인'],['folder','데이터를 둘 디스크']].map(([k,t])=>li0(`<i class="ld">${i(k,20)}</i>`,t)))+(c.pm?CP('만들기 전에 비용을 알려 드리고 한 번 더 물어요.')+AC(act('hpm:'+c.n,'PM에게 맡기기','p'),g):AC(g))+hno()})
const rlk=()=>{fsy();const inReg=['n_login','n_acctown','n_ac_key','n_ac_cmd'].includes(S.sheet),inAdd=lgPage()=='acctadd';if(!inReg&&!inAdd)lgClearDraft(1);else if(!inReg&&S.lgFlow)lgClearDraft(0);if(!inAdd&&S.lgWasAdd&&!inReg)lgClearDraft(1);if(inAdd&&!S.lgWasAdd&&!S.lgWasReg){delete Z.v['lg/name/add'];S.lgTried='';S.lgProv=''}S.lgWasAdd=inAdd;S.lgWasReg=inReg;if(S.sheet!='n_login'){delete Z.v['lg/url'];if(S.lg&&!lgw()){lgm(S.lg);if(S.lg.st=='ok'&&S.lg.fr&&S.lg.fr==S.at&&(ph()||!S.setOpen)&&!S.sheet)S.fc=1;S.lg=null}}if(S.sheet!='n_hadd_ex'){S.ha=null;for(const k of['addr','key','port'])delete Z.v['ha/'+k]}}
const svE=e=>{const[k,a,b]=e.split('.');({lg:()=>lgs(a),ha:()=>has(a,+b||0),hm:()=>{S.hm={...S.hm,[a]:b}},am:()=>{S.am=+a;delete Z.v[LGK]}})[k]()}
const lgwt=()=>`${hne(S.lg.h)}에서 하던 ${wn(S.lg.p)} 로그인을 먼저 끝내거나 취소해 주세요`
const lgNameGate=(p,f)=>{const r=lgVal(val('lg/name',''),S.host,p);if(!r.ok){S.lgTried='sheet';toast(r.msg);lgFocus('sheet');return}f(r.name)}
const RLHN={ac1:p=>{S.ac=p;to('acct1')},own:()=>lgNameGate(OW,name=>{const k=S.host+'/'+OW;S.lga={...S.lga,[k]:(S.lga[k]||0)+1};lgAddRec(S.host,OW,name);lgClearDraft(1);S.sheet='';S.shs=[];if(S.at=='new')S.fc=1;toast(`연결했어요 (${name}). 모델 2개를 찾았어요`)}),
lgk:()=>lgNameGate(lgKeyProv(),name=>{const p=lgKeyProv(),k=S.host+'/'+p;S.lga={...S.lga,[k]:(S.lga[k]||0)+1};lgAddRec(S.host,p,name);lgClearDraft(1);S.sheet='';S.shs=[];toast(`저장했어요 (${name})`)}),
lgcp:()=>lgNameGate(lgCmdProv(),()=>{toast('복사했어요')}),
lgd:()=>lgNameGate(lgCmdProv(),name=>{const p=lgCmdProv(),k=S.host+'/'+p;S.lga={...S.lga,[k]:(S.lga[k]||0)+1};lgAddRec(S.host,p,name);lgClearDraft(1);S.sheet='';S.shs=[];toast(`로그인을 확인했어요 (${name})`)}),
lgo:p=>{
const d=LGP[p],fromAdd=lgPage()=='acctadd',isNew=fromAdd||acn(S.host,p)==0
const raw=val(fromAdd?'lg/name/add':'lg/name','')
if(lgon(p)){
S.lg.fr=frn()
S.sheet='n_login'
if(fromAdd&&lgNorm(raw)!=S.lg.name)toast(S.lg.name?`‘${S.lg.name}’ 로그인을 이어 가요. 다른 계정은 끝난 뒤 추가해 주세요.`:'로그인을 이어 가요. 다른 계정은 끝난 뒤 추가해 주세요.')
return
}
if(lgw())return toast(lgwt())
const pending=S.lgc[lgPendKey(S.host,p,isNew)]
let name=''
if(isNew&&(fromAdd||raw)){
const r=lgVal(raw,S.host,p)
if(!r.ok){S.lgTried=fromAdd?'add':'sheet';S.lgProv=p;toast(r.msg);lgFocus(S.lgTried);return}
name=r.name
Z.v['lg/name']=name
}
if(!d.authorizationUrl&&!d.deviceUserCode){S.ac=p;S.lgFlow=isNew?'new':'edit';S.sheet='n_ac_cmd';return}
const c=pending&&(!name||pending.name===name)?pending.state:0
if(c)name=pending.name
delete S.open[luk()]
S.sheet='n_login'
const hasTerms=!!(hof(S.host).ok||S.lgt[S.host])
const st=c?'recheck':isNew&&!name&&hasTerms?'name':'terms'
S.lg={p,h:S.host,st,fr:frn(),cx:c?1:0,br:c==2?1:0,isNew,name}
if(!c&&hasTerms&&(!isNew||name))lgs('start')
},lgp:p=>{const o=S.lg;if(o?.isNew){const r=lgVal(val('lg/name',o.name||''),S.host,p);if(!r.ok){S.lgTried='sheet';S.lgProv=p;toast(r.msg);lgFocus('sheet');return}Z.v['lg/name']=r.name;S.lg=null}HD.lgo(p)},lgn:()=>{const p=lgp0()||lgw()&&S.lg.h==S.host&&S.lg.p;if(p)return HD.lgo(p);if(lgw())return toast(lgwt());lgClearDraft(0);S.lg={p:CL,h:S.host,st:'pick',fr:'new',isNew:true,name:''};S.sheet='n_login'},lgt:()=>{const o=LGC();if(lgNeed(o)){o.isNew=true;const r=lgVal(val('lg/name',o.name||''),o.h,o.p);if(!r.ok){S.lgTried='sheet';toast(r.msg);lgFocus('sheet');return}o.name=r.name;if(o.st=='name'&&!(hof(o.h).ok||S.lgt[o.h])){S.lg={...o,st:'terms'};return}}lgs('start')},lgr:()=>{const o=LGC();if(lgNeed(o)){o.isNew=true;if(!lgVal(o.name,o.h,o.p).ok){S.lg={...o,st:(hof(o.h).ok||S.lgt[o.h])?'name':'terms'};return}}lgs('start')},lgv:()=>lgs('check'),
lgb:()=>{const o=LGC();if(lgNeed(o)&&!lgVal(o.name,o.h,o.p).ok){S.lgTried='sheet';return toast('계정 이름을 먼저 입력해 주세요.')}toast(LGP[o.p].deviceUserCode?'코드를 복사하고 브라우저를 열었어요':'브라우저를 열었어요');const n=S.lg={...o,br:1};aft('lg',3000,()=>S.lg===n,()=>lgs('check'))},lgu:()=>{const u=val('lg/url','').trim();delete Z.v['lg/url'];if(!u)return toast('주소를 먼저 붙여 주세요');if(!/^https?:\/\/\S+$/.test(u))return toast('주소가 맞지 않아요. 다시 붙여 주세요');const o=LGC();if(lgNeed(o)&&!lgVal(o.name,o.h,o.p).ok){S.lgTried='sheet';return toast('계정 이름을 먼저 입력해 주세요.')}S.lg={...o,br:1};lgs('check')},
lgx:()=>{const o=LGC();lgm(o);S.lg=null;lgClearDraft(0);S.sheet='';S.shs=[];if(LGD.includes(o.st))toast('로그인을 취소했어요');if(o.st=='ok'&&o.fr)S.fc=1},
hsw:id=>{S.sheet='';S.shs=[];if(!wid()&&S.ov==2)S.ov=0;if(id==S.host)return;lgClearDraft(1);if(md0()!='new'){delete Z.v['new//누구에게'];delete Z.v['mdl/new']}S.host=id;for(const k of['프로젝트','계정'])delete Z.v['new//'+k];const curAt=!ph()&&S.setOpen?S.setPage:S.at;if(curAt=='acauto'||curAt=='acct1'&&!acn(id,S.ac))to('acct');else if(!isSetPage(curAt)){if(S.at!='new')to('new');S.newUser=0}S.pan='';S.mdv=null;S.hs=S.hs.filter(k=>PG(k).includes('set'));toast(`${hne()}: 바꿨어요`)},hrc:id=>{S.hm={...S.hm,[id]:'connecting'};aft('hm/'+id,1200,()=>S.hm[id]=='connecting',()=>{S.hm={...S.hm,[id]:'normal'}})},hcn:k=>{S.hc=k},hpm:n=>{if(!wid()&&S.ov==2)S.ov=0;HD.eg(n+'에 실행 컴퓨터를 만들어 줘. 만들기 전에 비용을 먼저 알려 줘.')},
hag:()=>{if(!val('ha/addr','').trim())return toast('주소를 먼저 넣어 주세요');has('run')},hay:()=>{S.ha={...S.ha,ok:1};has('run',1)},hat:()=>has('run'),hax:()=>{S.ha=null;S.sheet='';S.shs=[]},
hsv:sw=>{const a=val('ha/addr','').trim()||'afdesk@100.64.0.12',n=a.split('@').pop(),id='h_'+n.replace(/[^\w]/g,'_');if(!hls().some(h=>h.id==id))S.hl=[...S.hl,{id,n,ic:'pc',m:'normal',ac:{}}];S.sheet='';S.shs=[];+sw?HD.hsw(id):toast('저장했어요. 실행 컴퓨터 목록에 있어요')}}
