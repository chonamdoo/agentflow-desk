const WEEK=604800,USP=[{p:CL,usage:1,gap:60},{p:CX,usage:1,gap:60},{p:AG,usage:1,gap:300},{p:OW,usage:0,why:'한도가 없어요. 전기만 써요'}]
const USA=[
{h:'mac',p:CL,a:'내 계정',at:LIMT,w:[['5시간 세션',LIM.claude5[1],LIM.claude5[2],18000],['이번 주',LIM.claude[1],LIM.claude[2],WEEK],['Opus 5.6 이번 주',74,LIM.claude[2],WEEK]]},
{h:'mac',p:CL,a:'가게 계정',at:LIMT,w:[['이번 주',96,273600,WEEK]]},
{h:'mini',p:CL,a:'사무실 계정',at:'어제 18:20',w:[['이번 주',9,205200,WEEK]]},
{h:'mac',p:CX,a:'내 계정',at:LIMT,w:[['이번 주',LIM.codex[1],LIM.codex[2],WEEK]]},
{h:'mac',p:CX,a:'회사 계정',at:LIMT,w:[['5시간 세션',81,7380,18000],['이번 주',90,273600,WEEK]]},
{h:'mac',p:CX,a:'예비 계정',bill:1,w:[]},
{h:'mac',p:AG,a:'내 계정',at:LIMT,w:[['Gemini 4 Neon 오늘',LIM.agy[1],LIM.agy[2],86400],['Gemini 4 Helium 오늘',95,LIM.agy[2],86400]]}]
const USC=[
{h:'mac',p:CL,m:'Opus 5.6',k:200,w:[150,170,160,190,0,20,180,200,170,160,210,30,0,190,220,180,200,170,40,0,300,260,310,200]},
{h:'mini',p:CL,m:'Sonnet 5.6',k:300,w:[60,50,70,40,0,0,60,50,80,60,40,0,0,50,70,60,50,40,0,0,60,40,50,0]},
{h:'mac',p:CX,m:'GPT-6.3 Astra',k:200,w:[90,110,80,100,0,0,120,90,100,110,80,0,0,130,100,90,120,100,0,0,180,150,140,0]},
{h:'mac',p:AG,m:'Gemini 4 Neon',k:250,w:[50,60,40,50,0,10,60,70,50,60,40,10,0,60,50,70,60,50,10,0,90,60,80,90]},
{h:'mac',p:AG,m:'Gemini 4 Helium',k:470,w:[30,40,30,40,0,10,40,50,40,40,50,10,0,50,40,60,50,50,20,0,20,30,20,30]},
{h:'mac',p:OW,m:'Local 32B',k:0,w:Array(24).fill(0),t:[20,0,30,25,0,0,40,30,20,35,25,0,0,30,45,20,35,30,10,0,90,80,100,40]}]
const UST=[['lim','한도'],['won','비용'],['tok','토큰']],USD={day:['오늘',24,'어제',23,23],week:['이번 주',21,'지난주',14,20],month:['이번 달',1]}
const usO=h=>!S.uh||S.uh==h,usL=()=>USP.filter(x=>!S.up||S.up==x.p),usN=p=>esc(wn(p))
const won=n=>`${Math.round(n).toLocaleString()}원`,tkn=n=>n<1e4?n.toLocaleString():`${(n/1e4).toFixed(n<1e6?1:0).replace(/\.0$/,'')}만`
const usW=()=>parseInt(val('budget//경고','20% 남으면'))||0
const usAt=x=>S.us[x.h+'/'+x.p]?'방금 전':x.at+'에 잼'
const usLo=(q,c='')=>q>0&&q<=usW()?`<span class="${c}">${i('warn',16)}곧 차요</span>`:''
const usTm=(s,len)=>s!=null&&len?Math.round(Math.min(1,s/len)*1000)/10:null
const usPc=(q,t)=>q==null||t==null?'':q-t>5?'여유 있음':t-q>5?'빠른 소진':'적정 속도'
const usBr=(n,q,t)=>q==null?'':`<div class="ubr" role="img" aria-label="${esq(n)} 한도는 ${q}%${t==null?'':`, 시간은 ${Math.round(t)}%`} 남음"><div class="br ${q?'':'out'}"><i style="width:${q}%"></i></div>${t==null?'':`<s style="left:${t}%"></s>`}</div>`
const usRw=([n,q,s,len])=>{const t=usTm(s,len),pc=usPc(q,t);return sh('num','한도 줄',`<div class="uch"><b>${esc(n)}</b>${usLo(q,'uw')}<strong class="num ${q===0?'wn':''}">${q==null?'아직 몰라요':`${q}% 남음`}</strong></div>${usBr(n,q,t)}${s==null?'':`<div class="ucm"><em class="num">${untl(s)} 뒤 초기화</em>${pc?`<span>${pc}</span>`:''}</div>`}`,'ul')}
const usM=(x,[n,q,s,len])=>{const t=usTm(s,len);return sh('num','한도 카드',`<div class="uch"><b>${esc(n)}</b><time class="num">${usAt(x)}</time></div><div class="ucv"><strong class="num ${q===0?'wn':''}">${q==null?'아직 몰라요':`${q}% 남음`}</strong>${usLo(q)}${s==null?'':`<em class="num">${untl(s)} 뒤 초기화</em>`}</div>${usBr(n,q,t)}`,'uc')}
const usG=({p,usage,why})=>{const L=USA.filter(x=>x.p==p&&usO(x.h));if(usage?!L.length:!usO(HL[0].id))return'';const at=x=>S.uh?'':hne(x.h),off=x=>hmo(x.h)!='normal'?HMT[hmo(x.h)]:'',s0=x=>[at(x),off(x)].filter(Boolean).join(' · '),cards=x=>`<div class="ucs">${x.w.map(w=>ph()?usRw(w):usM(x,w)).join('')}</div>`
return sh('row','묶음',`<h3>${logo(p)}<span>${usN(p)}</span></h3>${usage?L.map((x,n)=>{const k=['us',x.h,x.p,x.a].join('_'),op=!!S.open[k],s=[s0(x),ph()&&!x.bill&&(!n||op)?usAt(x):''].filter(Boolean).join(' · '),m=x.w.filter(w=>w[1]!=null).sort((a,b)=>a[1]-b[1])[0],tx=`<span class="tx"><b>${esc(x.a)}</b>${s?`<small>${s}</small>`:''}</span>`;if(x.bill)return`<div class="rw ua">${tx}<em class="bdg">결제 중단</em></div>`;if(!n)return`${ph()?`<p class="uan num">${[esc(x.a),s].join(' · ')}</p>`:`<div class="rw ua">${tx}</div>`}${cards(x)}`;return`<button class="rw ua" data-part="row" data-shape="펼치는 줄" data-a="open:${esq(k)}" aria-expanded="${op}">${tx}${op||!m?'':`${usLo(m[1],'uw')}<em class="num ${m[1]?'':'wn'}">${m[1]}% 남음</em>`}${i('d',16)}</button>${op?cards(x):''}`}).join(''):CP(why)}`,ph()?'ug ugc':'ug','section')}
const usT=(x,d)=>x.t?x.t[d-1]*1000:x.w[d-1]*x.k,usV=(x,d,k)=>k=='tok'?usT(x,d):x.w?x.w[d-1]:0
const usR=(k,a,b,L=USC.filter(x=>usO(x.h)&&(!S.up||S.up==x.p)))=>{let n=0;for(const x of L)for(let d=a;d<=b;d++)n+=usV(x,d,k);return n}
const usX=(k,a)=>{const f=k=='tok'?tkn:won,L=Array.from({length:25-a},(_,n)=>[a+n,usR(k,a+n,a+n)]),m=Math.max(...L.map(x=>x[1])),top=L.find(x=>x[1]==m),wk=a==21;return sh('num','날마다 막대',`<div class="ubx" role="img" aria-label="${L.map(([d,v])=>`12월 ${d}일 ${f(v)}`).join(', ')}">${L.map(([d,v])=>`<span title="12월 ${d}일 ${f(v)}"><i style="height:${m?v/m*100:0}%"></i></span>`).join('')}</div><div class="ubl num ${wk?'wk':''}">${(wk?['월','화','수','목']:['12월 1일','12월 24일']).map(x=>`<span>${x}</span>`).join('')}</div>${m?CP(`가장 많은 날은 12월 ${top[0]}일, ${f(m)}이에요.`):''}`,'ubd')}
const usK=n=>{const a=Math.round(n*.24),b=Math.round(n*.06);return[['입력',a],['출력',b],['캐시',n-a-b]]}
const usB2=k=>{const f=k=='tok'?tkn:won,r=S.ur,[nm,a,pn0,pa,pb]=USD[r],R0=USC.filter(x=>usO(x.h)&&(!S.up||S.up==x.p)),sum=usR(k,a,24),pre=pa?usR(k,pa,pb):0,unk=k=='won'?R0.filter(x=>!x.w):[],off=[...new Set(R0.map(x=>x.h))].filter(h=>hmo(h)!='normal')
const top=sh('pick','나눠 보기',Object.entries(USD).map(([v,x])=>`<button data-a="usr:${v}" aria-pressed="${r==v}">${x[0]}</button>`).join(''),'sgm')
if(!R0.length)return `<div class="utp">${top}</div>`+none('여기에는 아직 사용 기록이 없어요.')
const all=unk.length==R0.length,G2=usL().map(x=>[x.p,R0.filter(y=>y.p==x.p)]).filter(x=>x[1].length).map(([p,L])=>{const v=usR(k,a,24,L),no=k=='won'&&L.every(y=>!y.w);return sh('num',k=='tok'?'토큰 카드':'비용 카드',`<div class="uch"><b>${logo(p)}<span>${usN(p)}</span></b></div><div class="ucv"><strong class="num">${no?'가격을 몰라요':f(v)}</strong></div>${no?'':`<div class="br"><i style="width:${sum?v/sum*100:0}%"></i></div>`}${kv(L.map(y=>[esc(y.m),k=='won'&&!y.w?'가격 모름':f(usR(k,a,24,[y]))]))}`,'uc')}).join('')
return `<div class="utp">${top}`+sh('num','합계',`<strong class="num">${all?'가격을 몰라요':f(sum)}</strong>${all&&pn0?'':`<small class="num">${pn0?`${pn0} ${f(pre)}`:'12월 1일부터 24일까지'}</small>`}`,'uts')+'</div>'+(k=='tok'?FCT(usK(sum).map(([l,n])=>[l,tkn(n)])):'')+(r=='day'||all?'':usX(k,a))+`<div class="ucs">${G2}</div>`+(unk.length?CP('가격을 모르는 모델은 합계에서 뺐어요.'):'')+(k=='won'?CP('구독은 API 값으로 셈했어요.'):CP('캐시는 앞에서 읽은 글을 다시 쓴 양이에요.'))+off.map(h=>CP(`${hne(h)} 값은 어제 18:20까지예요.`)).join('')}
const usSt=()=>{const L=[...new Set(USA.filter(x=>!x.bill&&usO(x.h)&&(!S.up||S.up==x.p)&&hmo(x.h)!='normal').map(x=>x.h))];return dis()||!L.length?'':sh('note','마지막 값 알림',`${i('warn',16)}<span>${L.map(hne).join(', ')} 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요.</span>`,'unt','p')}
const usLm=()=>{const h=usL().map(usG).join('');return(h||none(...(S.uh?['이 컴퓨터에는 한도를 볼 계정이 없어요.']:EMP.use)))+(h.includes('<s style')?CP('세로 눈금은 초기화까지 남은 시간이에요. 막대가 눈금보다 길면 여유가 있어요.'):'')+usSt()+FS('',[['남은 양이 많은 AI부터 쓰기',true]],{k:'use'})}
const usRe=()=>pt('row',`<i class="ld">${S.ub?SPN:i('refresh',20)}</i><span class="tx"><b>${S.ub?'다시 재는 중':'다시 재기'}</b></span>`,'rw','button',`data-a="usg" aria-busy="${!!S.ub}"`)
const usWarnCount=()=>USA.filter(x=>!x.bill&&x.w.some(w=>w[1]!=null&&w[1]<=usW())).length
const usWarnLabel=()=>{const n=usWarnCount();return n>0?`${n}개 임박`:''}
const usB=()=>{const c=S.cd;if(c=='load')return sh('row','불러오는 중',bones(boneRow('58%')+boneRow('44%')+boneRow('52%')));if(c=='fail')return sh('note','다시 하기',fail('사용량을 불러오지 못했어요','다시 불러오기','cdx'));if(c=='empty')return sh('note','비었을 때',none(...EMP.use))
return(S.ut=='lim'?usLm():usB2(S.ut))+G('',[...(ph()?[usRe()]:[]),['chart','어디에 썼나요','대화, 프로젝트, 봇','','go:useby'],['bell','한도와 경고','한 달 50,000원','','go:budget'],['ok','작업 성과','한 번에 맞은 답 82%','','go:quality']])}
const USF={h:()=>[['','전체 컴퓨터'],...hls().map(h=>[h.id,hn(h.id)])],p:()=>[['','전체 AI'],...USP.map(x=>[x.p,wn(x.p)])]}
const usF=k=>{const o=S.um==k,v=k=='h'?S.uh:S.up,L=USF[k](),c=L.find(x=>x[0]==v)||L[0];return`<div class="uf ${k}"><button class="ufb" data-part="pick" data-shape="거르기" data-a="usm:${k}" aria-haspopup="true" aria-expanded="${o}" aria-label="${k=='h'?'컴퓨터':'AI'} 고르기, 지금 ${esq(c[1])}"><b title="${esq(c[1])}">${esc(c[1])}</b>${i('d',16)}</button>${o?sh('pick','작은 메뉴',L.map(([id,t])=>pt('row',`<i class="ld">${id?k=='h'?i(hof(id).ic,16):logo(id):''}</i><span class="tx"><b>${esc(t)}</b></span>${id==v?i('ok',16):''}`,'rw','button',`data-a="usf:${k}:${esq(id)}" aria-current="${id==v}"`)).join(''),'mmn'):''}</div>`}
const usFx=()=>{const n=k=>USF[k]().find(x=>x[0]==(k=='h'?S.uh:S.up))[1];return`<button class="ib ufx ${S.uh||S.up?'on':''}" data-a="usx" aria-expanded="${!!S.uo}" aria-label="거르기, 지금 ${esq(n('h'))}, ${esq(n('p'))}">${i('filter',20)}</button>`}
const usPageControls=()=>{const f=usF('h')+usF('p'),g=sh('pick','나눠 보기',UST.map(([v,l])=>`<button data-a="ust:${v}" aria-pressed="${S.ut==v}">${l}</button>`).join(''),'sgm');return`<div class="uhd">${g}${usFx()}</div>${S.uo?`<div class="uhd uh2">${f}</div>`:''}`}
const usH=()=>{const t='<h2>사용량</h2>',f=usF('h')+usF('p'),g=sh('pick','나눠 보기',UST.map(([v,l])=>`<button data-a="ust:${v}" aria-pressed="${S.ut==v}">${l}</button>`).join(''),'sgm'),x=`<button class="ib" data-a="close" aria-label="닫기">${i('x',20)}</button>`;if(ph())return`<div class="uhd">${land()?t:''}${g}${usFx()}${x}</div>${S.uo?`<div class="uhd uh2">${f}</div>`:''}`;return`<div class="uhd">${t}${f}${g}<button class="ib" data-a="usg" aria-label="${S.ub?'다시 재는 중':'다시 재기'}" aria-busy="${!!S.ub}">${S.ub?SPN:i('refresh',20)}</button>${x}</div>`}
const usSheet=()=>`<div class="scrim" data-a="close"></div>${pt('sheet',`<div class="grab"></div>${usH()}${topNotice()==='use'?cnl():''}<div class="list ulb">${usB()}</div>`,`sheet usg ${ph()?'':'win'}`,'div','role="dialog" aria-modal="true" aria-label="사용량" data-shape="사용량"')}`
const usEnd=()=>{if(S.sheet!='n_use'&&S.at!='use'){S.um='';S.uo=0}}
const USHN={usx:()=>{S.uo=S.uo?0:1},ust:v=>{S.ut=v},usr:v=>{S.ur=v},usm:v=>{S.um=S.um==v?'':v},usf:(k,v='')=>{S[k=='h'?'uh':'up']=v},usg:()=>{if(S.ub)return;const now=Date.now(),L=[...new Set(USA.filter(x=>!x.bill&&usO(x.h)&&(!S.up||S.up==x.p)&&hmo(x.h)=='normal').map(x=>x.h+'/'+x.p))],lf=k=>USP.find(x=>x.p==k.slice(k.indexOf('/')+1)).gap*1000-(now-(S.us[k]||0)),ok=L.filter(k=>lf(k)<=0);if(!L.length)return toast('지금 다시 잴 수 있는 AI가 없어요');if(!ok.length)return toast(`${elt(Math.ceil(Math.min(...L.map(lf))/1000))} 뒤에 다시 잴 수 있어요`);S.ub=1;aft('us',900,()=>S.ub,()=>{S.ub=0;S.us={...S.us,...Object.fromEntries(ok.map(k=>[k,Date.now()]))}})}}
X.use={t:'사용량',p:'chat',b:usB}
