const ThreadActivity = (() => {
  const h = (...args) => React.createElement(...args);
  const cases = {
    confirm: { label: "매시간 · 확인 전" },
    once: { label: "30분 뒤 한 번 · 반복 여부 묻기", action: "once" },
    restricted: { label: "PM 대화 · 프로젝트 자동화 안내", action: "restricted" },
    globallyPaused: { label: "전체 자동화 꺼짐", action: "active", suspended: true },
    recheck: { label: "실행 조건 변경 · 다시 확인", action: "active", view: "review" },
    clarify: { label: "주기 되묻기", action: "clarify" },
    canceled: { label: "확인 전 취소", action: "canceled" },
    saving: { label: "확인 응답 대기", action: "saving" },
    active: { label: "다음 실행 · 에이전트 진행", action: "active" },
    editing: { label: "예약 편집", action: "active", view: "edit" },
    paused: { label: "일시정지", action: "paused" },
    running: { label: "지금 실행 중", action: "active", result: "running" },
    failed: { label: "실행 실패와 사유", action: "active", result: "failed" },
    busy: { label: "대화 사용 중 · 정기 회차 건너뜀", action: "active", result: "busy" },
    rejected: { label: "지금 실행 거절", action: "active", result: "rejected" },
    missed: { label: "서버가 꺼져서 건너뜀", action: "active", result: "missed" },
    denied: { label: "권한과 무인 승인", action: "paused", result: "denied" },
    archived: { label: "보관 중 일시정지", action: "paused", locked: "보관한 대화의 예약은 꺼져 있어요." },
    restored: { label: "보관 해제 후 직접 켜기", action: "paused", result: "archived" },
    deletion: { label: "예약이 있는 대화 삭제 확인", action: "active", several: true, deleting: true },
    changedList: { label: "삭제 전 예약 목록 변경", action: "active", several: true, deleting: true, conflict: true },
    conflict: { label: "다른 기기에서 변경", action: "conflict" },
    unknown: { label: "확인 응답 유실", action: "unknown" },
    offline: { label: "연결 끊김 · 직전 상태", action: "active", locked: "연결이 끊겼어요. 마지막으로 확인한 상태예요." },
    readonly: { label: "조회만 가능", action: "active", locked: "이 대화의 예약을 바꿀 권한이 없어요." },
    unsupported: { label: "예약 미지원", action: "unsupported" },
    long: { label: "긴 예약과 작업 이름", action: "active", long: true },
    several: { label: "서로 다른 예약 두 개", action: "active", several: true },
    history: { label: "이전 에이전트 · 실패", action: "active", history: true },
    agents: { label: "에이전트만 있는 대화", action: "empty" },
    schedule: { label: "예약만 있는 대화", action: "active", agents: "none" },
    waiting: { label: "에이전트 목록 읽는 중", action: "empty", agents: "loading" },
    unseen: { label: "에이전트 조회 실패", action: "active", agents: "unobservable" },
    unavailable: { label: "에이전트 미지원", action: "active", agents: "unsupported" },
    empty: { label: "예약과 에이전트가 없는 대화", action: "empty", agents: "none" },
  };
  const times = {
    hourly: { label: "매시간", next: ["14:00", "15:00", "16:00"] },
    daily: { label: "매일 오전 9시", next: ["1월 3일 09:00", "1월 4일 09:00", "1월 5일 09:00"] },
  };
  const results = {
    running: "이 대화에서 실행 중",
    failed: "실행 실패 · 연결이 끊겼어요.",
    busy: "13:00 건너뜀 · 대화에서 다른 작업이 진행 중이었어요.",
    rejected: "지금 실행할 수 없어요. 다른 작업이 끝난 뒤 다시 시도하세요.",
    missed: "13:00 건너뜀 · 서버가 꺼져 있었어요.",
    denied: "승인이 필요한 작업이라 실행하지 않았어요.",
    archived: "대화를 보관할 때 껐어요. 직접 켜야 다시 실행돼요.",
  };
  const task = "검색 속도 점검";
  const prompt = "검색 속도를 확인하고 느려진 구간을 알려 줘.";
  const workerRows = [
    ["검색 시간 측정", "한결", 8, "진행 중", "3분", "지난주와 같은 조건으로 검색 시간을 재고 있어요."],
    ["웹 호환성 검사", "보리", 15, "진행 중", "2분", "이전 버전에서 저장한 대화를 확인해요."],
    ["색인 갱신 확인", "하루", 12, "대기 중", "1분", "검색 시간 측정이 끝나면 시작해요."],
  ];
  const previousRows = [
    ["검색 기록 비교", "두리", 6, "실패", "12:42", "비교할 기록을 읽을 수 없었어요."],
    ["최근 대화 점검", "모아", 2, "완료", "12:38", "최근 대화 8개를 확인했어요."],
    ["제목 검색 점검", "보리", 15, "완료", "12:34", "제목 검색을 확인했어요."],
    ["환경 확인", "단비", 8, "완료", "12:30", "검색할 작업 공간에 연결했어요."],
  ];
  const requestText = sample => sample.action === "once"
    ? "30분 뒤에 한 번만 검색 속도를 확인해 줘."
    : sample.action === "clarify"
      ? "검색 속도를 주기적으로 확인해 줘."
      : "한 시간마다 검색 속도를 확인하고 느려진 구간을 알려 줘.";
  function useExample(key) {
    const [current, reset] = React.useState(Object.hasOwn(cases, key) ? key : "confirm");
    const sample = cases[current];
    const [updates, set] = React.useState({});
    const [agents, setAgents] = React.useState({});
    const [deletion, setDeletion] = React.useState(null);
    const [revised, setRevised] = React.useState(false);
    const row = {
      title: sample.long ? "검색 색인 갱신 속도와 한 달간 새 메시지가 늦게 표시된 구간 비교" : task,
      prompt, frequency: "hourly", suspended:sample.suspended,
      draft:sample.view === "review" ? {title:task,prompt,frequency:"daily"} : null,
      action: sample.action || "confirm", result: sample.result, view:sample.view,
    };
    const rows = [row];
    if (sample.several) rows.push({ title:"아침 요약", prompt:"어제 바뀐 검색 결과를 요약해 줘.", frequency:"daily", action:"paused" });
    if (revised) rows.push({ title:"변경 파일 확인", prompt:"변경된 파일을 알려 줘.", frequency:"daily", action:"active" });
    return {
      current, sample, deletion, setDeletion, setRevised,
      reset: next => { reset(next); set({}); setAgents({}); setDeletion(null); setRevised(false); },
      items: rows.map((value, id) => ({
        id, ...value, ...updates[id],
        change: values => set(old => ({...old, [id]:{...old[id], ...values}})),
      })),
      agents: {history:!!sample.history, state:sample.agents, ...agents},
      update: values => setAgents(old => ({...old,...values})),
    };
  }
  function Transcript({model}) {
    const { sample, items:[row] } = model;
    if (sample.action === "empty" || model.deletion === "deleted") return null;
    const summary = {
      confirm:"스레드에서 예약을 확인해 주세요. 확인하기 전에는 실행하지 않아요.",
      clarify:"얼마나 자주 확인할까요?",
      once:"이 대화에서는 반복 예약만 만들 수 있어요.",
      restricted:"PM 대화는 프로젝트 자동화에서 예약할 수 있어요.",
      canceled:"예약을 취소했어요.",
      removed:"예약을 삭제했어요.",
      saving:"예약을 켜고 있어요.",
      active:sample.suspended ? "전체 자동화를 꺼서 예약이 쉬고 있어요." : "이 대화에서 예약을 켰어요.",
      paused:"예약을 껐어요.",
      unsupported:"연결한 서버에서 대화 예약을 지원하지 않아요.",
      conflict:"예약이 바뀌었어요. 변경된 시간을 확인해 주세요.",
      unknown:"예약이 켜졌는지 아직 확인할 수 없어요.",
    };
    return h(React.Fragment,null,
      h(SentMessage,{text: requestText(sample), sentAt:sample.action === "once" ? "13:15" : "13:00"}),
      h("p",{className:"threadReceipt",role:"status"},summary[row.action]));
  }
  function Glyph({name}) {
    return h("svg",{width:16,height:16,viewBox:"0 0 24 24",fill:"none",stroke:"currentColor",
      strokeWidth:1.7,strokeLinecap:"round",strokeLinejoin:"round","aria-hidden":true},
      h("path",{d:NaraIcons.paths[name]}));
  }
  function Preview({frequency}) {
    const {next} = times[frequency];
    return h("div",{className:"threadTimes"},
      h("small",null,"다음 실행 3회 · 한국 시간"),
      h("ol",null,next.map(value => h("li",{key:value},h("time",null,value)))));
  }
  function Schedule({row, locked}) {
    const { title, action, result, frequency, change, view } = row;
    const { draft } = row;
    const setDraft = value => change({draft:value});
    const held = action === "saving" || action === "unknown";
    const edit = draft || {title,prompt:row.prompt,frequency};
    const active = action === "active";
    const needsReview = active && (edit.frequency !== frequency || edit.prompt.trim() !== row.prompt);
    const enabled = active || action === "paused";
    const viewRef = React.useRef(null);
    const focus = React.useRef(false);
    React.useLayoutEffect(() => {
      if (focus.current && viewRef.current) {
        const container = viewRef.current;
        (container.querySelector("input,button:not(:disabled)") || container).focus({preventScroll:true});
        container.scrollIntoView({block:"nearest"});
      }
      focus.current = false;
    },[action,view]);
    const show = values => { focus.current = true; change(values); };
    function go(next) {
      if (locked) return;
      if (next === "close") { setDraft(null); show({view:null}); }
      if (next === "edit" || next === "delete" || next === "open") show({view:next});
      if (next === "back") show({view:"edit"});
      if (next === "save" && needsReview) return show({view:"review"});
      if (next === "save" || next === "apply") {
        if (!edit.title.trim() || !edit.prompt.trim()) return;
        show({title:edit.title.trim(), prompt:edit.prompt.trim(), frequency:edit.frequency,
          action:enabled ? action : "confirm", view:null});
        setDraft(null);
      }
      if (next === "activate" || next === "reload") show({action:"active",view:null});
      if (next === "clarify") show({action:"clarify"});
      if (next === "cancel") show({action:"canceled"});
      if (next === "remove") show({action:"removed"});
      if (next === "refresh") show({action:"confirm",frequency:"daily",view:null});
      if (Object.hasOwn(times,next)) show({action:"confirm",frequency:next});
    }
    const actions = items => h(NaraFlows.Actions,{items,go,disabled:!!locked});
    let body;
    if (action === "unsupported") {
      body = h("small",null,"연결한 서버에서 대화 예약을 지원하지 않아요.");
    } else if (action === "restricted") {
      body = h("small",null,"PM 대화는 프로젝트 자동화에서 예약해 주세요.");
    } else if (action === "once") {
      body = h(React.Fragment,null,h("b",null,title),h("span",null,"한 번만 실행할 수는 없어요. 반복해서 확인할까요?"),
        actions([["취소","cancel"],["반복 선택","clarify"]]));
    } else if (action === "clarify") {
      body = h(React.Fragment,null,h("b",null,title),h("span",null,"얼마나 자주 확인할까요?"),
        actions([["취소","cancel"],["매일 오전 9시","daily"],["매시간","hourly"]]));
    } else if (action === "conflict") {
      body = h(React.Fragment,null,h("b",null,title),h("span",null,"다른 기기에서 매일 오전 9시로 바꿨어요."),
        h("small",null,"내 초안 · 매시간"),actions([["취소","cancel"],["새 시간 확인","refresh"]]));
    } else if (view === "review") {
      body = h(React.Fragment,null,h("b",null,edit.title.trim()),h("span",null,edit.prompt.trim()),
        h("span",null,times[edit.frequency].label),h(Preview,{frequency:edit.frequency}),
        h("small",null,"실행 권한 · 자동. 승인이 필요한 요청은 거절해요."),
        actions([["돌아가기","back"],["확인하고 변경","apply"]]));
    } else if (view === "edit") {
      const field = key => ({disabled:!!locked,value:edit[key],onChange:value=>setDraft({...edit,[key]:value})});
      body = h(React.Fragment,null,
        h("div",{className:"flowContent threadScheduleForm"},
          h(FormInput,{label:"예약 이름",...field("title")}),
          h(FormInput,{label:"할 일",multiline:true,...field("prompt")}),
          h(FormSelect,{label:"반복",...field("frequency"),
            options:Object.entries(times).map(([value,t])=>({value,label:t.label}))})),
        h(Preview,{frequency:edit.frequency}),
        actions([["취소","close"],[needsReview?"변경 확인":enabled?"변경 저장":"미리 보기","save",!edit.title.trim()||!edit.prompt.trim()]]));
    } else if (view === "delete") {
      body = h(React.Fragment,null,h("b",null,title+" 예약을 삭제할까요?"),
        h("small",null,"이후 실행만 취소돼요. 대화 기록은 남아요."),
        actions([["취소","close"],["예약 삭제","remove"]]));
    } else if (!enabled) {
      body = h(React.Fragment,null,
        h("div",{className:"threadRule"},h("b",null,title),h("span",null,times[frequency].label)),
        h("span",null,row.prompt),h(Preview,{frequency}),
        h("small",null,"실행 권한 · 자동. 승인이 필요한 요청은 거절해요."),
        held ? h("div",{role:"status"},action === "unknown" ? "켜졌는지 확인할 수 없어요." : "응답을 기다리고 있어요.") : null,
        held ? action==="unknown" && actions([["상태 확인","reload"]])
          : actions([["편집","edit"],["취소","cancel"],["확인하고 켜기","activate"]]));
    } else {
      const icon = (name,label,onClick,disabled) => h(Button,{className:"textAction","data-part":"icon-action",
        title: title+" · "+label,onClick,disabled:!!locked||disabled},h(Glyph,{name}));
      body = h(React.Fragment,null,
        h("div",{className:"threadEvent"},
          h(NaraControls.Button,{className:"eventSummary","aria-expanded":view==="open",title,
            onClick:()=>show({view:view==="open"?null:"open"})},
            h(NaraText,{as:"b",policy:"label"},title),
            h("small",null,times[frequency].label," · ",active ? row.suspended ? "전체 자동화 꺼짐" : "다음 "+times[frequency].next[0] : "꺼짐")),
          h("div",{className:"eventTools"},
            icon("edit","편집",()=>go("edit")),
            icon("play","지금 실행",()=>change({result:result==="busy"?"rejected":"running"}),row.suspended||result==="archived"||result==="running"||result==="rejected"),
            h(ToggleSwitch,{label:title+" 예약",on:active,disabled:!!locked,update:on=>change({action:on?"active":"paused",
              result:result==="running" || result==="rejected" || result==="busy" ? result : null})}))),
        result && h("small",{role:"status","data-result":result},results[result]),
        view==="open" && h(React.Fragment,null,h("b",null,title),h("span",null,row.prompt),
          active && !row.suspended && h(Preview,{frequency}),
          active && row.suspended && h("small",null,"전체 자동화를 켜면 다음 회차부터 실행해요."),
          locked ? null : actions([["삭제","delete"],["접기","close"]])));
    }
    return h("div",{ref:viewRef,tabIndex:-1,className:"threadEventBody","data-state":action,
      "data-view":view || "default","aria-busy":action==="saving"},body);
  }
  function AgentDetail({model, row, locked, close}) {
    const [name, bot, preset, status, time, description] = row;
    const [expanded, expand] = React.useState(false);
    const [text, edit] = React.useState("");
    const [elapsed, tick] = React.useState(0);
    const [notice, notify] = React.useState("");
    const minutes = parseInt(time,10) + Math.floor(elapsed/60);
    const running = status === "진행 중";
    const writable = running && !locked;
    const {agents, update} = model;
    const back = () => update({selected:null});
    const commands = agents.commands?.[name] || [];
    React.useEffect(() => {
      if (!running) return;
      const timer = setInterval(() => tick(seconds => seconds + 1), 1000);
      return () => clearInterval(timer);
    }, [running]);
    const lines = name === "검색 시간 측정"
      ? ["검색 기록 12건을 읽었어요.", "새 색인으로 같은 검색어를 다시 실행하고 있어요.", "응답 시간의 중앙값은 86ms예요. 이전 버전과 비교하고 있어요."]
      : ["이전 버전의 대화 8개를 열었어요.", "제목과 날짜 표시를 확인하고 있어요.", "검색 결과에서 원래 대화로 이동하는지 확인하고 있어요."];
    const action = (label, symbol, onClick) => h(NaraControls.Button,{title:label,"aria-label":label,onClick},symbol);
    const body = h("section",{className:"threadAgentDetail","data-part":"agent-detail","aria-label":name},
      h("header",null,action("에이전트 목록으로 돌아가기","←",back),h(BotFace,{preset}),
        h("div",null,h("b",null,name),h("small",null,running ? "실행 중 · "+minutes+"분 "+elapsed%60+"초" : status+" · "+time)),
        writable && action("중지","■",()=>update({stopped:[...(agents.stopped || []),name]})),
        !expanded && action("전체 열기","↗",()=>expand(true)),
        action("닫기","×",expanded ? ()=>expand(false) : ()=>{back();close?.();})),
      h("div",{role:"log","aria-label":"실시간 작업 기록",className:"scroll"},
        h("p",null,description),
        running && lines.slice(0,1+Math.floor(elapsed/3)).map(line=>h("p",{key:line},line)),
        commands.map((command,i)=>h("p",{key:i},"추가 지시 · ",command))),
      writable ? h("div",{className:"agentCommand"},
        notice && h("small",{role:"status"},notice),
        h(NaraComposer,{theme:document.documentElement.dataset.theme,draft:text,write:edit,
          label:"보내기",target:bot+"에게 추가 지시",placeholder:bot+"에게 추가 지시",disabled:!text.trim(),
          open:tool=>notify(tool==="attach"?"이 작업에는 텍스트로 지시해 주세요.":"시안에서는 음성을 녹음하지 않아요."),
          send:()=>{
            update({commands:{...agents.commands,[name]:[...commands,text.trim()]}});
            edit("");
            notify("추가 지시를 보냈어요.");
          }})) : h("small",null,"관찰 전용 · 작업 기록만 볼 수 있어요."));
    return expanded ? h(ModalDialog,{label:name,cls:"agentExpanded",dismiss:()=>expand(false)},body) : body;
  }
  function Agents({model, standalone = false, blocked, close}) {
    const {sample,agents:{history,state,all,selected,stopped=[],tab=history?1:0},update} = model;
    const active = workerRows.filter(row=>!stopped.includes(row[0]));
    const previous = [...workerRows.filter(row=>stopped.includes(row[0])).map(row=>[...row.slice(0,3),"중지",row[4],"작업을 중지했어요."]), ...previousRows];
    const detail = [...active,...previous].find(row=>row[0]===selected);
    if (detail && !state) return h(AgentDetail,{model,row:detail,close,locked:blocked || sample.locked || urlParams.has("readOnly")});
    if (standalone && (!state || state==="unobservable")) {
      const index = state ? 2 : tab;
      const count = (rows,status) => rows.filter(row=>row[3]===status).length;
      return h("section",{className:"threadWorkers agentList","aria-label":"작업 중인 에이전트"},
        h("b",null,"작업 중인 에이전트"),
        h(SegmentControl,{label:"작업 상태",labels:["활성","이전","관측 불가"],active:index,set:tab=>update({tab,state:null})}),
        h("div",{className:"threadRule"},h("small",null,"진행 "+count(active,"진행 중")+" · 대기 "+count(active,"대기 중")),
          h("small",null,"완료 "+count(previous,"완료")+" · ",h("span",{"data-result":"failed"},"실패 "+count(previous,"실패")))),
        index===2 ? h("div",{role:"status"},"작업 상태를 불러오지 못했어요.",h(InlineActions,{kind:"retry",onPrimary:()=>update({state:null,tab:0})}))
          : (index===0?active:previous).map(([name,bot,preset,status,time,description],i)=>h("div",{key:name},
            h(SettingRow,{title:name,sub:[bot,status,time].join(" · "),art:h(BotFace,{preset}),next:true,
              trigger:{"data-status":status},onClick:()=>update({selected:name})}),
            i>0 && index===0 && h("small",null,description))));
    }
    const title = "에이전트";
    if (state === "none") {
      if (!standalone) return null;
      return h("section",{className:"railGroup threadWorkers","aria-label":title,"data-part":"thread-agents-empty"},
        h("b",null,title),
        h("small",{role:"status"},"진행하거나 대기 중인 작업이 없어요."));
    }
    if (state) {
      const message = {loading:"목록을 확인하고 있어요.",unsupported:"이 서버에서는 목록을 볼 수 없어요.",
        unobservable:"작업 상태를 불러오지 못했어요."};
      return h("section",{className:"railGroup", "aria-label":title},
        h("b",null,title),h("small",{role:"status"},message[state]),
        state === "unobservable" && h(InlineActions,{kind:"retry",onPrimary:()=>update({state:null})}));
    }
    const agent = ([name,bot,preset,status,time,description],index) => {
      const taskTitle = sample.long && index===0 && status==="진행 중" ? "이전 배포와 현재 버전의 검색 결과 차이와 새로 생긴 문제점 정리" : name;
      return h(SettingRow,{key:name,title:taskTitle,sub:bot+" · "+status+" "+time,
        art:h(BotFace,{preset}),titlePolicy:"label",next:true,
        trigger:{"aria-label":taskTitle+" · "+bot+" · "+status+" "+time,"data-status":status},
        onClick:()=>update({selected:name})});
    };
    const failures = previous.filter(item=>item[3]==="실패").length;
    return h("section",{className:"railGroup threadWorkers","aria-label":title},
      h("div",{className:"threadRule"},h("b",null,title),h("small",null,"진행 ",active.filter(row=>row[3]==="진행 중").length,"명 · 대기 ",active.filter(row=>row[3]==="대기 중").length,"명")),
      active.map(agent),
      h(SettingRow,{title:"이전 작업",trigger:{"aria-expanded":history},
        onClick:()=>update({history:!history,all:false,selected:null})},
        h("small",null,previous.length+"건 · ",h("span",{"data-result":"failed"},"실패 "+failures+"건"))),
      history && h("div",{className:"threadPrevious"},
        previous.slice(0,all?previous.length:2).map(agent),
        !all && h(NaraFlows.Actions,{items:[["이전 작업 더 보기","more"]],go:()=>update({all:true})})));
  }
  function Panel({model,blocked}) {
    const {sample,items} = model;
    const locked = !!blocked || !!sample.locked;
    if (model.deletion === "deleted") return h("p",{role:"status",className:"threadReceipt"},"대화와 예약을 삭제했어요.");
    const schedules = items.filter(row=>!["empty","removed","canceled"].includes(row.action));
    return h("div",{"data-part":"thread-activity","data-example":model.current},
      schedules.length>0 && h("section",{className:"railGroup threadSchedules","aria-label":"이 대화의 예약"},
        h("div",{className:"threadRule"},h("b",null,"이 대화의 예약"),
          schedules.some(row=>row.action==="confirm") && h("small",null,"확인 전")),
        locked && h("small",{role:"status"},sample.locked || "연결이 끊겨 예약을 바꿀 수 없어요."),
        schedules.map(row=>h(Schedule,{key:row.id,row,locked}))),
      h(Agents,{model,blocked}),
      sample.deleting && !blocked && model.deletion !== "closed" &&
        h(NaraDeviceSettings.Confirm,{key:model.deletion,title:"대화와 예약을 함께 삭제할까요?",danger:true,
          label:"함께 삭제",close:()=>model.setDeletion("closed"),
          act:()=>{
            if (sample.conflict && !model.deletion) {
              model.setRevised(true);
              model.setDeletion("changed");
            } else model.setDeletion("deleted");
          }},
          model.deletion === "changed" && h("p",{role:"alert"},"목록이 바뀌었어요. 다시 확인해 주세요."),
          h("p",null,"켜짐 ",schedules.filter(row=>row.action==="active").length,"개 · 꺼짐 ",schedules.filter(row=>row.action==="paused").length,"개"),
          schedules.map(row=>h("p",{key:row.id},row.title," · ",row.action==="active"?"켜짐":"꺼짐")),
          h("p",null,"프로젝트 자동화와 기존 실행 기록은 남아요.")));
  }
  function Settings({network,blocked}) {
    const [deleting, ask] = React.useState(null);
    const {activityPreview:model, showSchedule} = network;
    const entries = model.items.filter(row=>row.action==="active" || row.action==="paused");
    if (model.deletion === "deleted" || !entries.length) return null;
    const selected = entries.find(row=>row.id===deleting);
    const locked = blocked || !!model.sample.locked;
    return SettingsSection("대화 예약",h(React.Fragment,null,
      entries.map(row=>h(React.Fragment,{key:row.id},
        h(SettingRow,{title:row.title,sub:defaultThreadTitle+" · "+(row.action==="paused"?"꺼짐":
          row.suspended?"전체 자동화 꺼짐":"다음 "+times[row.frequency].next[0]),
          onClick:()=>showSchedule(row.id),next:true,trigger:{"aria-label":row.title+" · 대화로 이동"}}),
        !locked && h(NaraFlows.Actions,{items:row.action==="paused"?[["삭제","remove"]]:[["일시정지","pause"],["삭제","remove"]],
          go:action=>action==="pause"?row.change({action:"paused"}):ask(row.id)}))),
      selected && !locked && h(NaraDeviceSettings.Confirm,{title:"예약을 삭제할까요?",danger:true,
        label:"예약 삭제",close:()=>ask(null),act:()=>{selected.change({action:"removed"});ask(null);}},
        h("p",null,selected.title),h("p",null,"대화와 기존 실행 기록은 남아요."))),
      null,{"data-part":"thread-schedule-settings"});
  }
  function Schedules({model,blocked}) {
    const {sample,items} = model;
    const locked = !!blocked || !!sample.locked;
    if (model.deletion === "deleted") return h("p",{role:"status",className:"threadReceipt"},"대화와 예약을 삭제했어요.");
    const schedules = items.filter(row=>!["empty","removed","canceled"].includes(row.action));
    if (!schedules.length) return h("p",{className:"threadReceipt"},"이 대화에 등록된 예약이 없어요.");
    return h("section",{className:"railGroup threadSchedules","aria-label":"이 대화의 예약","data-part":"thread-activity","data-example":model.current},
      h("div",{className:"threadRule"},h("b",null,"이 대화의 예약"),
        schedules.some(row=>row.action==="confirm") && h("small",null,"확인 전")),
      locked && h("small",{role:"status"},sample.locked || "연결이 끊겨 예약을 바꿀 수 없어요."),
      schedules.map(row=>h(Schedule,{key:row.id,row,locked})));
  }
  function summary(model) {
    if (!model) return { schedules: "1개 활성", agents: "2/3 · 실패 1" };
    const visible = model.items.filter(row=>!["empty","removed","canceled"].includes(row.action));
    const activeCount = visible.filter(row=>row.action==="active").length;
    const draftCount = visible.filter(row=>row.action==="confirm").length;
    const scheduleLabel = visible.some(row=>row.action==="unsupported") ? "미지원"
      : visible.some(row=>row.action==="restricted") ? "프로젝트 자동화"
      : [activeCount + "개 활성", draftCount ? "초안 " + draftCount : ""].filter(Boolean).join(" · ");
    const st = model.agents?.state;
    const agentLabel = st === "unobservable" ? "확인할 수 없음"
      : st === "unsupported" ? "조회 불가"
      : st === "loading" ? "불러오는 중"
      : st === "none" ? "0명"
      : (workerRows.length - (model.agents.stopped?.length || 0))+"명 · 실패 1";
    return { schedules: scheduleLabel, agents: agentLabel };
  }
  function Board() {
    const [preset, setPreset] = React.useState(1);
    const [stepOpen, setStepOpen] = React.useState(false);
    const presets = [
      ["일반 대화", "비어 있는 항목은 숨기고 다른 기기에서 이어보기만 남겨요.", "row · form"],
      ["개발 · 미러링", "작업 흐름, 예약, 에이전트, 서버 1개, 실행 화면 3개를 1줄 리듬으로 묶어요.", "flow · row · cal · run · out · form"],
      ["PM · 에이전트", "작업 흐름과 담당자 진행 상태, 할 일, 결과를 먼저 확인해요.", "flow · run · row · out"],
      ["스레드 자동화", "초안 확인 전에는 실행하지 않고 켜진 예약이 있으면 대화 삭제를 409로 막아요.", "cal · ask · note · form"],
      ["읽기 전용 · 오류", "마지막 상태와 조회 시각을 남기고 확인한 0건과 조회 실패를 구분해요.", "note · row · form"],
    ];
    const rowItem = (label, value, tone) =>
      h("div", { className: "threadBoardRow", key: label },
        h("span", null, label),
        h("small", { className: tone ? "tone-" + tone : undefined }, value));
    const sampleCard = ([titleText, stateText, desc, tone], idx) =>
      h("div", { className: "threadBoardSample", key: titleText + "-" + idx },
        h("div", { className: "threadRule" },
          h("b", null, titleText),
          h("small", { className: tone ? "tone-" + tone : undefined }, stateText)),
        desc && h("small", null, desc));
    const preview = () => {
      if (preset === 0) {
        return h("div", { className: "threadBoardRail", "data-preset": "general" },
          h("div", { className: "threadTop" }, h("b", null, "이번 주 작업 정리"), h("span", { className: "stateTag" }, "대기")),
          h("small", null, "클라우드 · 서울 · main"),
          h("div", { className: "railGroup" }, rowItem("다른 기기에서 이어보기", "연결됨")));
      }
      if (preset === 1) {
        return h("div", { className: "threadBoardRail", "data-preset": "dev-mirror" },
          h("div", { className: "threadTop" }, h("b", null, defaultThreadTitle), h("span", { className: "stateTag active" }, "진행 중")),
          h("small", null, "클라우드 · 서울 · main"),
          h(NaraControls.Button, { className: "flowCard", onClick: () => setStepOpen(v => !v) },
            h("span", { className: "between" }, h("b", null, "호환성 검사"), h("small", null, "3 / 4")),
            h("span", { className: "progressParts" }, [0, 1, 2, 3].map(n => h("i", { key: n, className: n < 2 ? "past" : n === 2 ? "now" : "" })))),
          stepOpen && h("small", { role: "status" }, "진행 중 · 이전 버전 저장 대화로 호환성 확인"),
          h("div", { className: "railGroup" },
            rowItem("스레드 자동화", "1개 활성", "green"),
            rowItem("작업 중인 에이전트", "2/3 · 실패 1", "blue"),
            rowItem("실행 중인 서버", "1개"),
            rowItem("결과", "2개"),
            rowItem("할 일", "2 / 4"),
            rowItem("변경 파일", "+38 −12"),
            rowItem("이슈 · PR", "2개"),
            rowItem("실행 화면", "3개"),
            rowItem("백그라운드 작업", "검색 테스트"),
            rowItem("다른 기기에서 이어보기", "연결됨")));
      }
      if (preset === 2) {
        return h("div", { className: "threadBoardRail", "data-preset": "pm-agents" },
          h("div", { className: "threadTop" }, h("b", null, "검색 개선 작업 분담"), h("span", { className: "stateTag active" }, "진행 중")),
          h("small", null, "클라우드 · 서울 · main"),
          h("div", { className: "flowCard" },
            h("span", { className: "between" }, h("b", null, "호환성 검사"), h("small", null, "3 / 4")),
            h("span", { className: "progressParts" }, [0, 1, 2, 3].map(n => h("i", { key: n, className: n < 2 ? "past" : n === 2 ? "now" : "" })))),
          h("div", { className: "railGroup" },
            rowItem("작업 중인 에이전트", "2/3 · 실패 1", "blue"),
            rowItem("할 일", "2 / 4"),
            rowItem("결과", "2개")));
      }
      if (preset === 3) {
        return h("div", { className: "threadBoardRail", "data-preset": "schedules" },
          h("div", { className: "threadTop" }, h("b", null, "이 대화의 예약"), h("span", { className: "stateTag" }, "초안 확인")),
          sampleCard(["검색 속도 점검", "매시간 · Asia/Seoul", "다음 3회 14:00 · 15:00 · 16:00 · 취소 / 확인 후 켜기", "blue"], 0),
          sampleCard(["조건 누락", "needs_input", "얼마나 자주 확인할까요?", "blue"], 1),
          sampleCard(["대화 삭제 차단", "409", "켜진 예약을 모두 끈 뒤 삭제할 수 있어요.", "red"], 2));
      }
      return h("div", { className: "threadBoardRail", "data-preset": "readonly-error" },
        h("div", { className: "threadTop" }, h("b", null, defaultThreadTitle), h("span", { className: "stateTag" }, "오프라인")),
        h("div", { className: "threadBoardSample" },
          h("b", null, "읽기 전용 · 연결이 끊겼어요."),
          h("small", null, "오후 1:09에 마지막으로 확인한 상태예요. 연결을 복구한 뒤 다시 확인해 주세요.")),
        h("div", { className: "railGroup" },
          rowItem("스레드 자동화", "활성 1 · 마지막 상태"),
          rowItem("에이전트", "확인할 수 없음", "red"),
          rowItem("실행 중인 서버", "0개 · 확인됨")),
        h("div", { className: "threadPresets" },
          h(Button, { disabled: true }, "지금 실행"),
          h(Button, { disabled: true }, "일시정지")));
    };
    const categories = [
      ["1. 작업 흐름", "flow · run · note", [
        ["호환성 검사", "진행 중 · 3 / 4", "현재 단계를 진행하고 있어요.", "blue"],
        ["변경 검토 승인", "사람 확인 대기 · 4 / 4", "승인을 기다리고 있어요.", "blue"],
        ["검색 테스트 실패", "막힘 · 실패 · 2 / 4", "실패 로그를 확인해 주세요.", "red"],
        ["변경 검토 완료", "완료 · 4 / 4", "모든 단계를 통과했어요.", "green"],
      ]],
      ["2. 스레드 자동화 · 이 대화의 예약", "cal · ask · row · note · form", [
        ["검색 속도 점검", "초안 확인", "매시간 · 다음 3회 14:00 · 15:00 · 16:00", "blue"],
        ["조건 누락", "needs_input", "얼마나 자주 확인할까요?", "blue"],
        ["한 번만 요청", "반복 여부 확인", "매시간 · 매일 오전 9시 선택", ""],
        ["아침 요약", "활성", "매일 오전 9시 · 다음 1월 3일 09:00", "green"],
        ["아침 요약", "일시정지", "다음 회차부터 쉬어요.", ""],
        ["최근 실행 실패", "연결 끊김", "마지막 실행 기록을 확인하세요.", "red"],
        ["권한 거절", "실행 안 함", "승인이 필요한 요청이라 실행하지 않았어요.", "red"],
        ["예약 미지원", "사용 불가", "이 서버에서는 예약을 사용할 수 없어요.", ""],
        ["대화 삭제 차단", "409", "켜진 예약을 모두 끈 뒤 삭제할 수 있어요.", "red"],
        ["확인 응답 대기", "저장 중", "응답을 기다리는 동안 다시 보낼 수 없어요.", ""],
        ["응답 유실", "상태 확인", "켜졌는지 확인할 수 없어요.", ""],
        ["초안 취소", "등록 안 됨", "예약을 실행하지 않았어요.", ""],
        ["조건 변경", "다시 확인", "다른 기기에서 바꾼 시간을 확인하세요.", ""],
        ["지금 실행", "실행 중", "현재 대화에서 예약을 실행하고 있어요.", "blue"],
        ["정기 회차", "건너뜀", "다른 작업이 진행 중이었어요.", ""],
        ["지금 실행", "거절", "다른 작업이 끝나면 다시 시도하세요.", ""],
        ["서버 중지", "회차 누락", "지난 회차는 다시 실행하지 않아요.", ""],
        ["보관 · 복원", "꺼짐", "복원해도 직접 켤 때까지 쉬어요.", ""],
        ["읽기 전용", "변경 잠김", "확인한 상태를 유지합니다.", ""],
        ["PM 대화", "프로젝트 자동화", "프로젝트에서 예약을 설정하세요.", ""],
      ]],
      ["3. 작업 중인 에이전트", "run · row · hist · note", [
        ["모아 · 검색 시간 측정", "진행 중", "3분 · 같은 조건으로 측정 중", "blue"],
        ["두리 · 색인 확인", "대기 중", "선행 작업이 끝나면 시작해요.", ""],
        ["단비 · 호환성 검사", "한도 차단", "한도 초기화를 기다려요.", "red"],
        ["모아 · 최근 대화 점검", "이전 · 완료", "대화 8개 확인", ""],
        ["두리 · 검색 기록 비교", "이전 · 실패", "기록을 읽을 수 없었어요.", "red"],
        ["단비 · 웹 테스트", "이전 · 취소", "사용자가 취소했어요.", ""],
        ["관측 불가", "확인할 수 없음", "작업 상태를 불러오지 못했어요. 다시 시도", "red"],
        ["조회 성공", "0명", "진행하거나 대기 중인 작업이 없어요.", ""],
        ["조회 중", "불러오는 중", "", ""],
        ["미지원", "조회 불가", "", ""],
      ]],
      ["4. 실행 중인 서버", "run · row · note", [
        ["대화 검색", "시작 중", "", ""],
        ["localhost:5173", "실행 중", "이 Mac · 웹 서버", "green"],
        ["서버 중지", "0개", "", ""],
        ["실행 실패", "포트 사용 중", "다른 포트로 다시 시작하세요.", "red"],
      ]],
      ["5. 결과", "out · row · note", [
        ["search.html", "산출물", "미리 보기 · 원문", ""],
        ["검색 테스트", "8개 통과", "12초 · 중앙값 86 ms", "green"],
        ["보안 차단", "열기 제한", "권한을 확인하기 전에는 내용을 표시하지 않아요.", "red"],
        ["보고서", "생성 중", "", ""],
      ]],
      ["6. 할 일", "row · form · hist", [
        ["검토 의견 반영", "할 일", "", ""],
        ["호환성 검사", "진행 중", "", "blue"],
        ["색인 갱신", "완료", "", "green"],
        ["중복 확인", "제외", "변경 기록에서 다시 열 수 있어요.", ""],
      ]],
      ["7. 변경 파일", "view · row · note", [
        ["파일 2개", "+38 −12", "search.rs · messages.rs", ""],
        ["변경 없음", "0개", "", ""],
        ["비교 실패", "다시 시도", "파일을 읽을 수 없어요.", "red"],
        ["읽기 전용", "검토만 가능", "", ""],
      ]],
      ["8. 이슈 · PR", "row · hist · note", [
        ["이슈 #124", "열림", "", ""],
        ["PR #128", "검토 요청", "", ""],
        ["검사 실패", "수정 필요", "", "red"],
        ["PR #128", "병합됨", "", "green"],
      ]],
      ["9. 실행 화면", "head · view · note", [
        ["Pixel 10", "내가 제어 중", "뒤로 · 홈 · 키보드 · 화면 캡처 · 확대 · 더 보기", "green"],
        ["iPhone 16 Pro", "AI 제어 중", "제어 넘겨받기", "blue"],
        ["Chrome", "보기 전용", "제어 권한이 없어 입력 도구를 숨겨요.", ""],
        ["연결 끊김", "다시 연결", "오후 1:09 · 마지막 화면 유지", "red"],
      ]],
      ["10. 백그라운드 작업 · 이어보기", "run · row · form", [
        ["검색 테스트", "실행 중", "", "blue"],
        ["검색 테스트", "완료", "", "green"],
        ["검색 테스트", "실패", "", "red"],
        ["다른 기기에서 이어보기", "연결됨", "", ""],
        ["이어보기", "권한 필요", "", ""],
        ["이어보기", "연결 끊김", "", ""],
      ]],
    ];
    return h("div", { className: "threadBoard", "data-part": "thread-board" },
      h("div", { className: "threadPresets" }, presets.map(([label], idx) =>
        h(Button, { key: label, active: preset === idx, "aria-pressed": preset === idx, onClick: () => setPreset(idx) }, (idx + 1) + " · " + label))),
      h("div", { className: "threadBoardTop" },
        h("div", { className: "threadBoardMeta" },
          h("h4", null, presets[preset][0]),
          h("p", null, presets[preset][1]),
          h("code", null, presets[preset][2])),
        preview()),
      h("div", { className: "threadBoardSections", "data-part": "thread-feature-board" },
        categories.map(([heading, tags, items]) =>
          h("section", { className: "threadBoardSection", key: heading },
            h("div", { className: "threadRule" }, h("b", null, heading), h("code", null, tags)),
            h("div", { className: "threadBoardGrid" }, items.map(sampleCard))))));
  }
  return { cases, Panel, Schedules, Agents, Board, Settings, Transcript, summary, useExample };
})();
