const TeamWork = (() => {
  const status = {
    not_started:{ label:"시작 전", tone:"neutral" },
    waiting:{ label:"대기", tone:"neutral" },
    blocked:{ label:"막힘", tone:"needs" },
    expired:{ label:"기한 만료", tone:"neutral" },
    running:{ label:"진행 중", tone:"running" },
    needs_review:{ label:"확인 필요", tone:"needs" },
    paused:{ label:"멈춤", tone:"neutral" },
    done:{ label:"완료", tone:"done" },
    failed:{ label:"실패", tone:"failed" },
    deferred:{ label:"보류", tone:"needs" },
    missing:{ label:"누락", tone:"needs" },
    unknown:{ label:"미확인", tone:"needs" },
    arrived:{ label:"결과 도착", tone:"neutral" },
    ended:{ label:"작업 종료", tone:"neutral" },
    childApproval:{label:"승인 대기",tone:"needs"},
    childLimit:{label:"한도 대기",tone:"needs"},
    childTurn:{label:"차례 대기",tone:"neutral"},
    childDone:{label:"작업 종료",tone:"neutral"},
    childCancel:{label:"취소됨",tone:"neutral"},
    childDenied:{label:"거절됨",tone:"failed"},
    unconfirmed:{label:"확인할 수 없음",tone:"needs"},
    stopping:{label:"중단 중",tone:"needs"},
    result:{label:"결과 확인",tone:"needs"},
    stopped:{ label:"중단됨", tone:"neutral" },
  };
  const { subjects,work,limit,costs,cases,mail,edits,actions,alternatives }=NaraTeamCases;
  const initial = key => Object.hasOwn(cases,key)?key:"plan";
  const topic = key => subjects[cases[initial(key)].subject || "mixed"];
  const h = (...args) => React.createElement(...args);
  function useExample(key) {
    const [present,setPresent] = React.useState(()=>new URLSearchParams(window.naraParams).get("teamView")!=="chat");
    const [answers,reply]=React.useState({});
    const [previous,remember]=React.useState("");
    const [candidate,mark] = React.useState("");
    const [current,change] = React.useState(initial(key));
    const [selection,choose] = React.useState(["selected","officeDone"].includes(current)?"A":"");
    const [note,write] = React.useState("");
    const [reason,show] = React.useState("");
    const [expanded,setExpanded] = React.useState("");
    const original=cases[current];
    const sample=NaraApproval.after(original,answers);
    const respond=(id,ok)=>reply(prev=>prev[id]?prev:{...prev,[id]:ok?"allowed":"denied"});
    const go = (next,answer) => {
      if (!Object.hasOwn(cases,next)) return;
      if (answer) choose(answer);
      if (next==="choice") choose("");
      if (sample.edit) {
        show(next===edits[current][1]?note.trim():"");
        write("");
      }
      mark("");
      reply({});
      if(["stopTeam","teamRevise","sendNow"].includes(next))remember(current);
      if(previous && ((current==="stopTeam" && next==="native")||(current==="teamRevise"&&next==="teamReview")||(current==="sendNow"&&next==="keepWaiting")))next=previous;
      change(next);
      setExpanded("");
    };
    const reset = next => {
      choose(["selected","officeDone"].includes(next)?"A":"");
      change(initial(next)); write(""); show(""); mark(""); remember(""); reply({}); setExpanded("");
    };
    return { current,sample,go,reset,selection,note,write,reason,expanded,setExpanded,present,setPresent,candidate,mark,answers,respond };
  }
  function Label({ value }) {
    return h("span",{className:"teamState","data-tone":status[value].tone},status[value].label);
  }
  function reveal(element) {
    if (!element) return;
    const scroll=element.closest(".teamBoard[data-footer=true] > .teamBody, .naraPmSheetScroll, .rail, .phonebody");
    if(!scroll)return;
    const box=element.getBoundingClientRect(), bounds=scroll.getBoundingClientRect();
    if(box.bottom>bounds.bottom)scroll.scrollTop+=Math.min(box.bottom-bounds.bottom,box.top-bounds.top);
    else if(box.top<bounds.top)scroll.scrollTop-=bounds.top-box.top;
  }
  const formatted = n => n.toLocaleString("ko-KR");
  function Budget({ type, plan }) {
    const [amount,text,prefix]=costs[type];
    const headline = amount==null ? (type==="duplicate"?"다시 집계 중":"집계 중") :
      (prefix?prefix+" ":"")+formatted(amount)+" / "+formatted(limit);
    return h("details",{className:"teamBudget","data-part":"team-budget","data-level":type,
        onToggle:e=>{if(e.currentTarget.open)reveal(e.currentTarget)}},
      h("summary",null,h("span",null,"팀 사용량"),h("strong",null,headline)),
      h("p",null,text),
      amount!=null && h(NaraControls.Progress,{value:Math.min(amount,limit),max:limit,"aria-label":"팀의 환산 토큰 사용량","aria-valuetext":headline+"토큰"}),
      h("small",null,"팀 한도는 환산 100만 토큰이에요. 새 입력, 캐시 쓰기, 출력은 전부 세고 캐시에서 읽은 양은 10분의 1만 세요."),
      h("small",null,plan?"같은 계획에 속한 작업과 그 안의 팀을 합쳐요. 별도로 실행하는 개발 작업은 제외해요.":"리더와 팀원을 합친 양이에요. 계정의 구독 한도와는 별개예요."));
  }
  const supporting = key => key==="monitor"||key==="narrator";
  const childFields={running:"진행",waiting:"대기",blocked:"한도 대기",done:"종료",failed:"실패",cancelled:"취소",unconfirmed:"확인할 수 없음"};
  const childBucket={running:"running",childTurn:"waiting",childApproval:"waiting",childLimit:"blocked",childDone:"done",failed:"failed",childDenied:"failed",expired:"cancelled",childCancel:"cancelled"};
  const countSource={list:"작업 목록",summary:"PM 요약",notification:"알림"};
  function aggregate(sample){
    const value={};
    const result=sample.parent==="task"?{pm:{},tasks:[value]}:{pm:value,tasks:[]};
    if(sample.legacyFields)return result;
    if(sample.unobserved)value.unobserved=sample.unobserved.map(field=>({"팀원":"children","할 일":"todo","변경 파일":"changedFiles"})[field]);
    if(!value.unobserved?.includes("children")){
      value.children=Object.fromEntries(Object.keys(childFields).map(name=>[name,0]));
      for(const [id,state] of sample.rows){
        if(!supporting(id))value.children[childBucket[state]||"unconfirmed"]++;
      }
    }
    if(sample.cost){
      const [amount,,estimate]=costs[sample.cost];
      const state=["stopped","stopping"].includes(sample.state)?sample.state:"running";
      value.team={state,stopReason:state==="stopped"?"budget":null,usedTokens:amount,limitTokens:limit,usageComplete:!estimate&&amount!=null};
    }else value.team=null;
    return result;
  }
  function Summary({sample}){
    const {pm,tasks}=aggregate(sample);
    const children=(tasks[0]||pm).children;
    const total=children?Object.values(children).reduce((sum,value)=>sum+value,0):null;
    const visible=children?Object.entries(children).filter(([,n])=>n>0):[];
    return h("div",{className:"teamGroupCounts","data-part":"team-summary","data-source":sample.counts,"aria-label":countSource[sample.counts]},
      h("div",{className:"teamParent"},
        h("strong",null,countSource[sample.counts]),
        h("span",null,"작업 "+tasks.length+"건 · 팀원 "+(total==null?"확인할 수 없음":total+"명"))),
      !!visible.length&&h("div",{className:"teamNumbers"},
        visible.map(([name,count])=>h("span",{"data-count":name,key:name},childFields[name]+" "+count))));
  }
  function ProcessNote({pid}){
    return h("details",{className:"teamBudget","data-part":"team-process"},
      h("summary",null,"남은 실행 확인 방법"),
      h("p",null,"연결한 컴퓨터 · 실행 번호(PID) "+pid),
      h("p",null,"해당 컴퓨터의 활동 모니터나 작업 관리자에서 번호와 실행 이름, 사용자와 시작 시각을 대조하세요."),
      h("p",null,"내가 시작한 작업이 맞을 때만 해당 앱에서 종료하세요. 같은 번호가 다른 작업에 다시 쓰일 수 있어요. 확실하지 않으면 종료하지 마세요."),
      h("small",null,"다시 확인하기는 종료 요청을 보내지 않아요."));
  }
  function Original({ kind, task }) {
    const [open,setOpen]=React.useState(false);
    const ref=React.useRef(null);
    const id=React.useId();
    React.useLayoutEffect(()=>{if(open)reveal(ref.current)},[open]);
    return h("div",{className:"teamReport",ref,"data-part":"team-output"},
      h(Button,{className:"textAction","aria-expanded":open,"aria-controls":id,onClick:()=>setOpen(!open)},open?"원문 닫기":"원문 보기"),
      h("div",{id,hidden:!open,role:"status"},kind==="missing"?"기록이 지워져 원문을 볼 수 없어요.":kind==="denied"?"원문을 볼 권한이 없어요.":
        h(React.Fragment,null,
          h("strong",null,"개인 정보를 가린 원문"),
          h("p",null,task==="countedDone"?"여섯 지역으로 나눠 보니 네 곳에서 검색 필터 저장을 요청했어요. 다른 두 곳은 정렬 순서를 기억해 달라고 했어요.":task==="ux"?"의견 12건 중 7건에서 같은 검색을 반복했어요. 다음에 다시 쓸 수 있도록 필터를 저장해 달라는 요청이에요.":"제안 5건을 살펴봤어요. 3건은 검색 필터 저장, 2건은 정렬 순서 유지에 관한 제안이에요."),
          h("small",null,"연락처 ••••"))));
  }
  function Member({ entry, model, child }) {
    const [key,state,detail]=entry;
    const [label,owner,rule,scope]=work[key];
    const { sample,current,selection,expanded,setExpanded }=model;
    const open=expanded===key, ref=React.useRef(null);
    React.useLayoutEffect(()=>{if(open)reveal(ref.current)},[open]);
    const confirmed=key==="design"||key==="copy";
    const evidence = confirmed && selection && state==="done" ? selection+"안 선택" :
      rule.startsWith("개발") && state==="done" ? "run.done 확인" :
      current==="retry" && key==="search" ? "첫 검사 실패 · 두 번째 검사 진행 중" : "";
    const id=React.useId();
    const known=state!=="unconfirmed" && state!=="unknown";
    const counted=known&&["ux","demand"].includes(key)&&!["partial","duplicate","estimate","gathering","cleared","unfinished","recovered","cumRecovered","cumCommand","cumRepeatedLoss"].includes(sample.cost);
    const finished=["childCancel","childDone","childDenied","expired","failed"].includes(state);
    const info=child ? [
      ["역할",key==="ux"?"불편 사항 조사":key==="demand"?"기능 요청 분류":label],
      ["모델",providerModels[sample.modelIndex]?.[0] || "확인할 수 없음"],
      ["시작",!known?"확인할 수 없음":key==="ux"?"오후 1:09":"오후 1:10"],
      ["종료",!known?"확인할 수 없음":finished?"오후 1:12":status[state].label],
      ["토큰",!counted?"확인할 수 없음":key==="ux"?"38,420":"26,905"],
      ["요약",!known?"확인할 수 없음":key==="countedDone"?"여섯 지역 중 네 곳에서 검색 필터를 저장해 달라고 요청했어요.":state==="childDone"?(key==="ux"?"필터를 저장하자는 의견이 가장 많았어요.":"검토한 제안 5건 중 3건이 검색 필터에 관한 내용이에요."):detail],
      ...(state==="childDone"?[["위치","고객 의견 조사 › "+owner+" › 마지막 답"]]:[]),
    ] : [["범위",scope],["기준",rule],...(evidence?[["기록",evidence]]:[])];
    return h("div",{ref,className:"teamMember","data-part":child?"team-child":"team-member","data-member":key,"data-status":state},
      h(SettingRow,{title:label,sub:owner+" · "+detail,descriptionPolicy:"preview",titlePolicy:"label",
        onClick:()=>setExpanded(open?"":key),trigger:{"aria-expanded":open,"aria-controls":id}},
        h(Label,{value:state})),
      h("div",{id,hidden:!open,className:"teamFacts"},
        h("strong",null,label),h("p",null,owner+" · "+detail),
        h("dl",null,info.map(([term,value])=>h(React.Fragment,{key:term},h("dt",null,term),h("dd",null,value)))),
        open && child && state==="childDone" && h(Original,{kind:sample.output,task:key})));
  }
  function Roster({ model }) {
    const { sample }=model;
    const child=["team","pm","chat","queue"].includes(sample.scope);
    const list=sample.rows;
    const parent={team:"고객 의견 조사",pm:"PM 대화",chat:"현재 대화",queue:"고객 의견 조사"}[sample.scope];
    const count=sample.unobserved?.includes("팀원")?"확인할 수 없음":
      sample.observe==="pending"?"확인 중":formatted(list.filter(row=>!supporting(row[0])).length)+"명";
    return h(React.Fragment,null,
      sample.counts&&h(Summary,{sample}),
      child && !sample.notice && !sample.counts && !sample.legacyFields && h("div",{className:"teamParent","data-part":"team-parent"},
        h("strong",null,sample.scope==="team"||sample.scope==="queue"?sample.source:parent),h("span",null,"팀원 "+count)),
      list.length>0 && h("div",{className:"teamRows","data-child-list":child},
        list.map(row=>h(Member,{key:row[0],entry:row,model,child}))),
      sample.unobserved && h("dl",{className:"naraPmKv teamUnknown"},sample.unobserved.filter(x=>x!=="팀원").map(term=>
        h(React.Fragment,{key:term},h("dt",null,term),h("dd",null,"확인할 수 없음")))));
  }
  function PendingApprovals({model}) {
    const { sample,answers,respond }=model;
    const requests=NaraApproval.teamRequests(sample);
    const [amount,more]=React.useState(2);
    const count=requests.filter(item=>item.state==="pending"&&!answers[item.id]).length;
    const previous=React.useRef(null);
    React.useLayoutEffect(()=>{
      const last=previous.current;
      if(last) {
        const next=last.querySelector(".approvalOutcome");
        if(next) {
          next.tabIndex=-1;
          next.focus({preventScroll:true});
          reveal(next);
        }
        previous.current=null;
      }
    },[answers]);
    const make=(tag,props,...children)=>h(tag==="button"?NaraControls.Button:tag,props,...children);
    return h("section",{className:"teamPrompts","data-part":"team-approvals","aria-label":"팀원 승인"},
      h("div",{className:"between"},h("strong",null,"도구 승인"),h("span",{role:"status"},count?"대기 "+count+"건":"남은 요청 없음")),
      requests.slice(0,amount).map(item=>h(React.Fragment,{key:item.id},
        NaraApproval.card(make,item,answers[item.id],(action,event)=>{
          previous.current=event.currentTarget.closest(".teamPrompt");
          respond(item.id,action==="approve");
        },true))),
      requests.length>amount&&h(Button,{className:"textAction",onClick:()=>more(v=>v+6)},"요청 더 보기 · "+(requests.length-amount)+"건"));
  }
  function Choices({ kind, onSelect, selected, setChoice }) {
    const name=React.useId();
    return h("fieldset",{className:"teamChoices","data-part":"result-choice"},
      h("legend",null,"선택할 결과"),
      alternatives[kind].map(([k,title,text])=>h(NaraControls.Label,{key:k},
        h(NaraControls.Input,{type:"radio",checked:selected===k,name,onChange:()=>setChoice(k)}),
        h("span",null,h("b",null,k+"안 · "+title),h("small",null,text)))),
      h("div",{className:"textActions"},
        h(Button,{className:"textAction",onClick:()=>onSelect(kind==="copy"?"copyRedo":"designRedo")},"수정 요청"),
        h(Button,{className:"textAction","data-priority":"primary",disabled:!selected,
        onClick:()=>onSelect(kind==="copy"?"officeDone":"selected",selected)},selected?selected+"안 확정":"선택 확정")));
  }
  function Actions({ model }) {
    const { sample,current,note,write,go }=model;
    const list=actions[sample.actions] || [];
    if (sample.decision) return h(Choices,{kind:sample.decision,onSelect:go,selected:model.candidate,setChoice:model.mark});
    if (sample.edit) return h("div",{className:"teamFeedback"},
      h(NaraControls.Label,null,current==="confirmOwner"?"확인한 조건":"수정할 내용",h(NaraControls.Multiline,{rows:3,value:note,onChange:e=>write(e.target.value)})),
      h("div",{className:"textActions"},
        h(Button,{className:"textAction",onClick:()=>go(edits[current][0])},"취소"),
        h(Button,{className:"textAction","data-priority":"primary",disabled:!note.trim(),
          onClick:()=>go(edits[current][1])},current==="confirmOwner"?"전달":"수정 요청")));
    return list.length?h("div",{className:"textActions teamActions","data-part":"team-actions"},
      list.map(([text,next],idx)=>h(Button,{key:next,className:"textAction",
        "data-priority":idx===list.length-1?"primary":"secondary","data-team-action":next,onClick:()=>go(next)},text))) : null;
  }
  function Board({ model, inSheet=false }) {
    const { current,sample,selection,reason }=model;
    const fixed = Boolean(inSheet && sample.actions);
    const secondary = sample.mail || sample.queue || sample.approvals || sample.proof;
    const showCost = ["pmAtLimit","planCombined","planContinue","pmFresh"].includes(current)||current.startsWith("cum") || ["near","cap","extra","budgetStopped","estimated","usage","usageUnconfirmed","restartedTeam","budgetQueued","planCarried","extendBudget"].includes(current);
    const budget = sample.cost && h(Budget,{type:sample.cost,plan:sample.source==="우리 팀"||current==="observed",key:current+"-budget"});
    const heading=React.useRef(null);
    const mounted=React.useRef(false);
    React.useLayoutEffect(()=>{
      if (mounted.current) {
        heading.current?.focus({preventScroll:true});
        const region=heading.current?.closest(".teamBoard[data-footer=true] > .teamBody, .naraPmSheetScroll, .rail, .phonebody");
        if(region)region.scrollTop=0;
      }
      mounted.current=true;
    },[current]);
    return h("section",{className:"teamBoard","data-part":"team-board","data-case":current,"data-entry":sample.entry,"data-footer":fixed,"aria-label":"팀 작업"},
      !inSheet && h("div",{className:"between"},h("h3",null,"팀 작업"),h(Label,{value:sample.state})),
      h("div",{className:"teamBody"},
      h("div",{className:"teamHeading",tabIndex:-1,ref:heading},
        h("strong",null,sample.title),
        h("p",{role:"status"},sample.message)),
      sample.source && !sample.scope && !sample.mail && h("div",{className:"teamSource"},h("span",null,"실행 방식"),h("span",null,sample.source)),
      sample.relation && h("p",{className:"teamTransfer"},"안내 시안",selection?" "+selection+"안":"", " → 앱 화면 수정", h("small",null,"선택한 결과를 화면 배치에만 사용해요.")),
      sample.queue && !sample.newStart && h("blockquote",{className:"teamTransfer","data-part":"team-queued-message"},sample.queue),
      sample.approvals && h(PendingApprovals,{model,key:current+"-requests"}),
      sample.pid&&h(ProcessNote,{pid:sample.pid}),
      showCost && budget,
      !secondary && h(Roster,{model}),
      sample.mail && h("div",{className:"teamMail","data-part":"task-recipient"},...deliveryDetails(compose,mail)),
      (sample.proof||selection||reason)&&h("div",{className:"teamProof"},
        sample.proof&&h("p",null,sample.proof),
        selection&&h("p",null,selection+"안 · "+alternatives[sample.subject==="office"?"copy":"design"].find(t=>t[0]===selection)?.[1]),
        reason&&h("p",null,(current==="ownerConfirmed"?"추가 조건":"수정 요청")+" · "+reason)),
      !fixed && h(Actions,{model,key:current}),
      secondary && h(Roster,{model}),
      !showCost && budget),
      fixed && h(Actions,{model,key:current}));
  }
  function Chat({ model, onBoard, messages, models, phone, blocked }) {
    const { current,sample }=model;
    const content=React.useRef(null);
    React.useLayoutEffect(()=>{
      if (messages.length && content.current) content.current.scrollTop=content.current.scrollHeight;
    },[messages.length]);
    const story=h("article",{className:"teamStory","data-part":"team-conversation"},
      h(SentMessage,{text:sample.command || topic(current)[1],sentAt:"13:08"}),
      sample.newStart && h(SentMessage,{text:sample.newStart,sentAt:"13:14"}),
      sample.command || sample.scope==="queue" ? h("div",{className:"speaker teamNotice"},h("strong",null,sample.ordinary?"대화":"팀 작업"),h("time",null,sample.newStart?"오후 1:14":"오후 1:09")) : h("div",{className:"speaker"},h(BotFace,{id:0}),h("strong",null,"한결 · PM"),h("time",null,"오후 1:09")),
      sample.counts==="notification"
        ? h(NaraFlows.Notice,{title:sample.title,sub:sample.message},h(Summary,{sample}))
        : h(React.Fragment,null,h("p",{role:"status"},sample.title),sample.counts==="summary"&&h(Summary,{sample})),
      !phone && h(SettingRow,{title:sample.scope==="pm"?"PM 대화":"팀 작업",titlePolicy:"label",sub:sample.notice?sample.notice+"건 변경":sample.scope==="pm"?"진행 상황 보기":sample.scope==="team"?"고객 의견 조사":sample.source || topic(current)[0],onClick:onBoard},h(Label,{value:sample.state})),
      h(ConversationTail,{messages,models,blocked}));
    return phone?story:h("div",{className:"scroll",ref:content},story);
  }
  const deliveryDetails = (make,request) => [
    make("dl",{className:"naraPmKv"},
      make("dt",null,"보내는 계정"),make("dd",null,request.account),
      request.recipients && make("dt",null,"받는 곳"),request.recipients && make("dd",null,request.recipients),
      request.subject && make("dt",null,"제목"),request.subject && make("dd",null,request.subject)),
    make("div",{className:"naraPmPreviewBox"},request.body),
  ];
  const sheet = (make, title, body, close, header) => make("div",{className:"naraPmSheet","data-part":"task-sheet"},
    make("div",{className:"naraPmSheetGrab","aria-hidden":"true"}),
    make("div",{className:"naraPmSheetHead"},
      make("h2",null,title),header,
      make("button",{className:"naraPmBackBtn",type:"button",onClick:close},"닫기")),
    make("div",{className:"naraPmSheetScroll"},body));
  const line = (make, title, open, press) => make("div",{className:"naraPmMobileLine","data-part":"task-access"},
    make("button",{type:"button",className:"naraPmMobilePill","aria-haspopup":"dialog","aria-expanded":String(open),onClick:press},title));
  const compose = (tag,props,...children) => h(tag==="button"?NaraControls.Button:tag,props,...children);
  function node(tag,props,...children) {
    const n=document.createElement(tag);
    for (const [key,value] of Object.entries(props||{})) {
      if(key==="onClick") n.addEventListener("click",value);
      else n.setAttribute(key==="className"?"class":key,value);
    }
    n.append(...children.filter(value=>value!=null));
    return n;
  }
  function permissionDemo(demo, state) {
    if(!["permission","blocked","allowed"].includes(demo))return null;
    const task = {
      ...state.tasks[0], title:"신청 페이지 확인", waitingFor:[], todos:[], turns:[],
      status:demo==="allowed"?"running":"blocked",
    };
    state.planApproved=demo!=="permission";
    state.tasks=[task];
    state.activeTaskId=null;
    state.pmTurns=[
      {role:"user",text:"신청 페이지 점검을 부탁해.",at:"14:01"},
      {role:"assistant",text:"신청 양식과 입력 오류를 확인하는 작업을 계획했어요.",at:"14:02",links:true},
    ];
    let choosing=false;
    function view(render) {
      if(task.status!=="blocked")return null;
      const toggle=(open,focus)=>{
        choosing=open;
        render();
        requestAnimationFrame(()=>document.querySelector('[data-part="pm-permission"] [data-choice="'+focus+'"]')?.focus());
      };
      const action=(key,label,press)=>node("button",{type:"button",className:"b","data-choice":key,onClick:press},label);
      const before=!state.planApproved;
      const controls=node("div",{className:"naraPmCardActions"});
      if(choosing){
        const confirm=action("auto","자동",()=>{
          choosing=false;
          task.status="running";
          render();
          requestAnimationFrame(()=>document.querySelector(before?'[data-testid="pm-plan-approve-btn"]':'[data-testid="pm-work-task-row-'+task.id+'"]')?.focus());
        });
        controls.append(action("cancel","취소",()=>toggle(false,"open")),confirm);
      }else{
        const open=action("open","프로젝트 권한 열기",()=>toggle(true,"cancel"));
        open.dataset.testid="pm-unblock-project_permission";
        controls.append(open);
      }
      return node("div",{className:"naraPmCard","data-part":"pm-permission",
        "data-testid":before?"swarm-batch-warning-worker_permission":"pm-task-blocked-project_permission"},
        node("p",{className:"naraPmCardDesc",role:"status"},
          choosing?"프로젝트 권한을 ‘자동’으로 바꿀까요?":"프로젝트 권한을 ‘자동’ 이상으로 고르면 이어서 시작해요."),
        controls);
    }
    return {task,view};
  }
  function Phone({model}) {
    const {sample,present,setPresent}=model;
    const opener=React.useRef(null);
    const dismiss=()=>{
      setPresent(false);
      requestAnimationFrame(()=>opener.current?.querySelector("button")?.focus({preventScroll:true}));
    };
    return h("div",{className:"teamEntry",ref:opener},
      line(compose,(sample.scope==="pm"?"PM 대화":sample.scope==="chat"?"팀원":sample.scope==="team"||sample.scope==="queue"?"팀 작업":"작업"+(sample.rows.length?" "+sample.rows.length:""))+" · "+(sample.notice?sample.notice+"건 변경":status[sample.state].label),present,()=>setPresent(true)),
      present&&h(ModalDialog,{label:"팀 작업",cls:"taskSheetFrame",dismiss},
        sheet(compose,"팀 작업",h(Board,{model,inSheet:true}),dismiss,h(Label,{value:sample.state}))));
  }
  return { status, cases, initial, topic, aggregate, useExample, Chat, Board, Phone, sheet, line, node, deliveryDetails, permissionDemo };
})();
