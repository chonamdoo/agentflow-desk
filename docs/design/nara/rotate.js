const APV=[CL,CX,AG,'새로 더한 곳'],ART='구독 한도 시 자동 전환',ARS=['0% 도달 시','잔여 10%','잔여 15%','잔여 20%']
const APA={[CL]:[['내 계정','이번 주',62],['가게 계정','이번 주',96]],[CX]:[['내 계정','이번 주',0,untl(LIM.codex[2])],['회사 계정','5시간',81,'2시간 3분'],['예비 계정','','bill']],[AG]:[['내 계정','오늘',88]],'새로 더한 곳':[['내 계정','이번 주',40],['둘째 계정','이번 주',73]]}
const apl=p=>(APA[p]||[]).map(x=>S.az==p&&x[2]!='bill'?[x[0],x[1],0,x[3]||'3시간 10분']:x)
const apon=p=>!!val(`apv/${p}//${ART}`,false)
const apr=p=>[logo(p),wn(p),`계정 ${APA[p].length}개`,apon(p)?'켜짐':'꺼짐','apv:'+p]
const ARG=()=>G(ART,APV.map(p=>R(...apr(p)).replace('<button ',`<button aria-current="${(!ph()&&S.setOpen?S.setPage:S.at)=='acauto'&&S.apv==p}" `)))
const TRM=t=>sh('msg','작은 글',t,'a-t trm','p')
const apk=(n,w,q,at,zero,on)=>{const bill=q=='bill';return`<div class="rw"><i class="ld"><b>${n[0]}</b></i><span class="tx"><b>${n}</b><small class="num">${bill?on?'자동 전환에서 제외됨'+(zero?'':' · 남은 계정으로 실행'):'결제가 멈춰 쓸 수 없어요':`${w} · ${q}% 남음${at?` · ${at} 뒤 초기화`:''}`}</small></span>${bill?`<em class="bdg ${zero?'bad':''}">결제 중단</em>`:q?'':`<em class="${zero?'wn':''}">한도 도달</em>`}</div>`}
const apz=p=>{const L=apl(p);return L.length&&!L.some(x=>x[2]!='bill'&&x[2]>0)}
const APB=()=>{const p=S.apv,L=apl(p),z=apz(p),on=apon(p);return(z?C.note(`쓸 수 있는 ${wn(p)} 계정이 없어요`,'하던 일은 멈췄고 그대로 남아 있어요. 가장 먼저 풀리는 계정은 2시간 3분 뒤에 초기화돼요.','','','bad'):'')
+FS('',[[ART,false,0,'한도가 차면 내 다른 계정으로 이어서 실행해요'],...(on?[['미리 바꾸기',ARS[0],ARS,'남은 사용량 기준']]:[])],{k:'apv/'+p})
+TRM('구독 약관 허용 범위 내에서 소유자 본인 계정만 자동 전환합니다')+(ph()?CP('휴대폰에서 시작한 일은 자동으로 전환하지 않아요. 한도가 차면 멈춰요.'):'')
+sec(on?'이어 쓸 계정':'계정',sh('row','버튼 달린 줄',L.map(([n,w,q,at])=>apk(n,w,q,at,z,on)).join(''),'rws'))
+(L.length<2?CP('계정이 하나뿐이에요. 같은 AI의 계정을 하나 더 넣으면 전환할 수 있어요.'):CP(`남은 양은 ${LIMT}에 잰 값이에요. 다른 회사의 AI로는 바꾸지 않아요.`))}
DK('acauto',ART,'acct',APB)
const ro0=w=>{const c=(w.match(/[가-힣](?=[^가-힣]*$)/)||[])[0],z=c&&/[가-힣]$/.test(w)?(c.charCodeAt(0)-44032)%28:0;return z&&z!=8?'으로':'로'}
const FLW={usage_limit:'한도 도달',proactive_quota:'한도 임박'}
const FLO=(a,b,why='usage_limit')=>sh('run','계정 전환 한 줄',`${i('refresh',16)}<span><b title="${esq(a)}">${esc(a)}</b><i> ${FLW[why]} → </i><b title="${esq(b)}">${esc(b)}</b><i>${ro0(b)} 이어서 실행</i></span>`,'flo','p')
const ARHN={apv:p=>{S.apv=p;to('acauto')}}
