const SRQ={
one:{t:'스토어 배포 키를 넣어 주세요',why:'5% 배포를 실행하려면 스토어 계정의 API 키가 필요해요.',url:'https://store.example.com/settings/api-keys',f:[['key','API 키',1,0,'발급받은 키'],['mail','결과를 받을 이메일',0,1,'예: me@example.com']]},
many:{t:'스토어 배포와 오류 보고, 결제 확인에 함께 쓸 비밀 값 여덟 개를 넣어 주세요',why:'배포를 끝까지 실행하는 데 필요한 값이에요. 한 번에 저장해요.',f:[['m1','스토어 API 키',1,0,'발급받은 키'],['m2','서명 키 비밀번호',1,0,'비밀번호'],['m3','서명 키 별칭',0,0,'예: release'],['m4','오류 보고 토큰',1,0,'발급받은 토큰'],['m5','결제 확인 키',1,0,'발급받은 키'],['m6','팀 ID',0,0,'예: TEAM01'],['m7','알림 웹훅 주소',1,1,'https://'],['m8','키 관리 메모',0,1,'예: 매년 1월 교체']]}}
const SRE={saved:['ok','보안 저장됨 · 원문 비공개'],declined:['x','거절됨'],cancelled:['stop','요청 종료됨'],timed_out:['bell','시간 초과']}
const srv0=k=>val('sr/'+k,'')
const srok=(q,pv)=>!pv&&!dis()&&SRQ[q].f.every(([k,,,o])=>o||srv0(k).trim())
const srf=([k,l,s,o,p],pv)=>{const on=!pv&&!!S.sre?.[k],id=(pv?'pv-':'sr-')+k;return sh('form','비밀 값 칸',`<label for="${id}">${l}${o?' <small>(선택)</small>':''}</label><div><input id="${id}" ${pv?'':`data-z="sr/${k}"`} type="${s&&!on?'password':'text'}" placeholder="${esq(p)}" value="${pv?'':esq(srv0(k))}" autocomplete="off" autocapitalize="off" spellcheck="false" ${o?'':'aria-required="true"'}>${s?`<button class="ib" data-a="sre:${k}" aria-label="${l} 보기" aria-pressed="${on}">${i(on?'eyex':'eye',20)}</button>`:''}</div>`,'srf')}
const srh=q=>`<div class="srh"><i class="ld">${i('lock',20)}</i><h2>${q.t}</h2></div>`
const SRC=(k,st='pending',no='',pv)=>{const q=SRQ[k];if(SRE[st])return sh('ask','비밀 값 결과',`${ld(st=='saved'?'ok':'',i(SRE[st][0],16))}<span>${SRE[st][1]}</span>`,'adn','p','role="status"');if(no)return sh('ask','비밀 값 카드',`${srh(q)}<p>${SRL[no]}</p>`,'ask srq','section','aria-label="비밀 값 요청"')
const sv=`<button class="b p" data-a="srs" ${srok(k,pv)?'':'disabled'}>보안 저장</button>`,dc=act('srd','거절','no')
return sh('ask','비밀 값 카드',`${srh(q)}<p>${q.why}</p>${q.url?LK(al('설정 페이지를 열까요?',`브라우저에서 ${q.url} 주소를 열어요.`,'열기','브라우저에서 열었어요'),`${i('globe',16)}설정 페이지 열기`):''}<div class="srs">${q.f.map(x=>srf(x,pv)).join('')}</div><p class="trm">24시간 후 자동 만료 · 암호화 저장</p><div class="acts">${ph()?sv+dc:dc+sv}</div>`,'ask srq '+(ph()?'v':''),'section',`${pv?'':`data-q="${k}"`} aria-label="비밀 값 요청"`)}
const srk=()=>{for(const e of document.querySelectorAll('.srq[data-q]')){const b=e.querySelector('[data-a=srs]');if(b)b.disabled=!srok(e.dataset.q)}}
const srend=st=>{for(const k of Object.keys(Z.v))if(k.startsWith('sr/'))delete Z.v[k];S.sre={};S.sr=st}
const SRHN={sre:k=>{S.sre={...S.sre,[k]:!S.sre?.[k]}},srs:()=>srend('saved'),srd:()=>srend('declined')}
const SRLG=()=>C.me('5%에게 먼저 배포해 줘.')+C.msg('claude','<p>배포에 쓸 값이 필요해요. 아래 칸에 넣으면 저장소로 바로 가고, 저는 원문을 볼 수 없어요.</p>')
