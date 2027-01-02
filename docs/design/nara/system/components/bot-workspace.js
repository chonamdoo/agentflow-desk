const BotWorkspace = (() => {
  const h=(...args)=>React.createElement(...args);
  const rows = [
  {
    rowId: "b1",
    botId: "bot-fridge",
    bot: "냉장고",
    bucket: "running",
    statusKo: "진행 중",
    statusEn: "Running",
    title: "장보기 목록 동기화",
  },
  {
    rowId: "b2",
    botId: "bot-pay",
    bot: "입금",
    bucket: "waiting",
    statusKo: "대기",
    statusEn: "Waiting",
    title: "이번 주 미납 확인",
  },

  {
    rowId: "b3",
    botId: "bot-fridge",
    bot: "냉장고",
    bucket: "done",
    statusKo: "완료",
    statusEn: "Done",
    title: "유통기한 알림 점검",
  },
  {
    rowId: "b4",
    reviewDraft: true,
    botId: "bot-pay",
    bot: "입금",
    bucket: "running",
    statusKo: "진행 중",
    statusEn: "Running",
    title: "정산 리포트 초안",
  },
];
  const cases = {
    closed:{label:"접은 목록"}, open:{label:"모든 작업"}, empty:{label:"작업 없음"},
    loading:{label:"불러오는 중"}, error:{label:"목록을 열지 못함"},
    more:{label:"다음 쪽을 열지 못함"}, stale:{label:"목록이 바뀜"},
    review:{label:"검토할 초안"}, english:{label:"영어 상태 이름"},
  };
  const labels={all:"전체",running:"진행",waiting:"대기",done:"완료"};
  const list=Object.keys(labels);
  const title={board:"작업 보드",settings:"봇 설정",clone:"봇 복제",folders:"작업 폴더 관리",running:"진행 중인 작업",pending:"확인이 필요한 요청",device:"기기 상태",bots:"봇 목록"};
  const valid=key=>Object.hasOwn(cases,key)?key:"open";
  function Board({ initial="open", onBot, source, panel=false, filter="all", byBot=false }) {
    const sample=valid(urlParams.get("boardCase")||initial);
    const [open,toggle]=React.useState(panel||sample!=="closed");
    const [scope,choose]=React.useState(filter);
    const [draft,setDraft]=React.useState(sample==="review");
    const [bot,select]=React.useState(byBot?"입금":"");
    const [q,search]=React.useState("");
    const [busy,wait]=React.useState(sample==="loading");
    const [error,fail]=React.useState(["error","more"].includes(sample)?sample:"");
    const [count,show]=React.useState(2);
    const [changed,refresh]=React.useState(false);
    const [visited,visit]=React.useState("");
    const timer=React.useRef(null);
    React.useEffect(()=>()=>clearTimeout(timer.current),[]);
    const items=sample==="empty"?[]:source||rows;
    const bots=[...new Set(items.map(row=>row.bot))];
    const all=items.filter(item=>!changed||item.rowId!==items[0]?.rowId);
    const matched=all.filter(item=>
      (scope==="all"||item.bucket===scope)&&(!draft||item.reviewDraft)&&(!bot||item.bot===bot)&&
      [item.bot,item.title].join(" ").toLocaleLowerCase().includes(q.trim().toLocaleLowerCase()));
    const update=(callback,value)=>{callback(value);show(2);if(error==="more")fail("")};
    const reload=(more=false)=>{
      if(timer.current)return;
      wait(true);
      timer.current=setTimeout(()=>{
        timer.current=null;
        fail("");
        if(sample==="stale")refresh(true);
        show(more?count+2:2);
        wait(false);
      },480);
    };
    const full=(busy&&sample==="loading")||error==="error";
    const apply=name=>{visit(name);onBot?.(name)};
    const legacyMore=error==="more"&&matched.length>count;
    const retry=()=>h(InlineActions,{kind:"retry",disabled:busy,primaryId:"work-board-retry",onPrimary:()=>reload(legacyMore)});
    return h("section", {className:"botTasks unit","data-part":"bot-work-board","data-case":sample},
      !panel&&h(Button,{className:"botBoardHead","data-testid":"work-board-toggle","aria-expanded":open,onClick:()=>toggle(!open)},
        h("strong",null,"작업 보드"),!full&&h("span",null,all.length+"건"),h("span",{className:"grow"}),h(open?Eu:Er,{size:16})),
      open&&h(React.Fragment,null,
        !full&&h("div",{className:"botFilters",role:"group","aria-label":"작업 상태"},
          list.map(key=>h(Button,{key,active:key===scope,"aria-pressed":key===scope,disabled:busy,
            "data-testid":"work-board-tab-"+key,onClick:()=>update(choose,key)},labels[key]))),
        !full&&h(SearchInput,{value:q,hint:"작업 검색",disabled:busy,set:value=>update(search,value)}),
        !full&&!source&&h("div",{className:"botFilters",role:"group","aria-label":"봇 필터"},
          h(Button,{active:draft,"data-testid":"work-board-filter-review-draft","aria-pressed":draft,
            onClick:()=>update(setDraft,!draft)},"검토 초안"),
          bots.length>0&&["",...bots].map(name=>h(Button,{key:name,active:name===bot,
            "data-testid":name?undefined:"work-board-bot-all","aria-pressed":bot===name,onClick:()=>update(select,name)},name||"전체 봇"))),
        !full&&h("div",{className:"botBoardList","aria-busy":busy},
          matched.slice(0,count).map(item=>h(SettingRow,{key:item.rowId,trigger:{"data-work":item.rowId},
            title:item.title,titlePolicy:"preview",sub:item.bot+" · "+(sample==="english"?item.statusEn:item.statusKo),
            onClick:()=>apply(item.bot),next:true})),
          !matched.length&&h("p",{role:"status"},items.length?"조건에 맞는 작업이 없어요.":"아직 맡긴 작업이 없어요.")),
        (error||busy||changed)&&h("div",{className:"botBoardNotice",role:"status"},
          h("span",null,busy?"작업을 불러오고 있어요.":error?legacyMore?"다음 작업을 불러오지 못했어요.":"작업 보드를 열지 못했어요.":"최신 목록으로 바꿨어요."),
          error&&retry()),
        !full&&!legacyMore&&matched.length>count&&h(Button,{"data-testid":"work-board-load-more",disabled:busy,onClick:()=>reload(true)},"더 보기"),
        !error&&!busy&&!source&&h(Button,{className:"textAction",onClick:()=>reload()},"새로고침"),
        visited&&!panel&&h("small",{role:"status"},visited+" 봇 대화를 열었어요.")));
  }
  function Body({ page, state, name, dismiss, announce, persist, navigate }) {
    const [value,change]=React.useState(page==="clone"?name+" 복사본":"");
    const [error,say]=React.useState("");
    const [,redraw]=React.useReducer(v=>v+1,0);
    const readonly=state.readOnly||state.archived;
    const trimmed=value.trim();
    if (page==="settings") return h(BotGuidance.Panel,{inspector:true,approval:state.approval,sample:{paused:state.paused,readOnly:readonly}});
    if (["board","running","pending"].includes(page)) {
      const source=Array.from({length:Math.min(state.boardCount,40)},(_,index)=>{
        const pending=index===0?state.pending:index===1&&state.running&&state.pending?false:index%2===1;
        const task=pending?"보고서 발송 승인":"변경 파일 점검";
        return {...rows[pending?1:0],rowId:"task-"+index,bot:name,title:index>1?task+" "+(index+1):task};
      });
      return h(Board,{source,panel:true,filter:page==="running"?"running":page==="pending"?"waiting":"all",onBot:dismiss});
    }
    if(page==="bots")return h(React.Fragment,null,
      [name,...state.copies,"입금","냉장고"].filter((v,i,a)=>a.indexOf(v)===i).map(bot=>
        h(SettingRow,{key:bot,title:bot,sub:bot===name?"이 대화":undefined,onClick:()=>bot===name?dismiss():navigate(bot)})));
    if(page==="device")return h(React.Fragment,null,
      h(SettingRow,{title:"MacBook Pro",sub:"CPU를 96% 사용 중이에요. 작업이 평소보다 오래 걸릴 수 있어요."}),
      h(FormActions,null,h(Button,{onClick:dismiss},"닫기"),h(Button,{className:"primary",onClick:()=>{persist({warning:false});dismiss()}},"이 안내 닫기")));
    const clone=page==="clone";
    const field=clone?"새 봇 이름":"작업 폴더 이름";
    const list=clone?[name,...state.copies]:state.folders;
    const submit=event=>{
      event.preventDefault();
      if(readonly||!trimmed)return;
      if(list.includes(trimmed))return say(clone?"같은 이름의 봇이 있어요.":"이미 추가한 폴더예요.");
      if(clone){persist({copies:[...state.copies,trimmed]});dismiss();announce("새 봇을 추가했어요. "+trimmed);return}
      persist({folders:[...state.folders,trimmed]});change("");say("작업 폴더를 추가했어요.");
    };
    return h(NaraControls.Form,{onSubmit:submit,className:"botFolderForm"},
      !clone&&list.map(folder=>h(SettingRow,{key:folder,title:folder,titlePolicy:"preview",next:false},
        h(Button,{type:"button",disabled:readonly,onClick:()=>{persist({folders:list.filter(v=>v!==folder)});redraw();say("연결을 해제했어요. 원래 폴더는 그대로예요.")}},"연결 해제"))),
      h(NaraControls.Label,null,field,h(NaraControls.Input,{value,maxLength:60,disabled:readonly,onChange:e=>{change(e.target.value);say("")}})),
      h(FormNotice,null,error),
      h(FormActions,null,h(Button,{type:"button",onClick:dismiss},clone?"취소":"닫기"),
        h(Button,{type:"submit",className:"primary",disabled:!trimmed||readonly},clone?"복제":"추가")));
  }
  function open(page,props) {
    const host=document.createElement("div");
    document.body.append(host);
    const root=ReactDOM.createRoot(host);
    const dismiss=()=>{
      root.unmount();
      host.remove();
      props.trigger?.focus({preventScroll:true});
    };
    const label=title[page];
    const persist=values=>{Object.assign(props.state,values);props.sync()};
    root.render(h(ModalDialog,{label,cls:"other botWorkspace",dismiss,trigger:{"data-part":"bot-workspace","data-case":page}},
      h("div",{className:"modalhead"},h("h2",null,label),h("span",{className:"grow"}),
        h(Button,{icon:or,title:"닫기","data-testid":page==="settings"?"inspector-close-btn":"board-close-btn",onClick:dismiss})),
      h("div",{className:"otherbody"},h(Body,{page,...props,persist,dismiss}))));
  }
  return {open,Board,cases,rows};
})();
