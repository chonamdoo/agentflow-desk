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
    ["검색 시간 측정", "모아", 2, "진행 중", "3분", "지난주와 같은 조건으로 검색 시간을 재고 있어요."],
    ["색인 갱신 확인", "두리", 6, "대기 중", "1분", "검색 시간 측정이 끝나면 시작해요."],
  ];
  const previousRows = [
    ["검색 기록 비교", "두리", 6, "실패", "12:42", "비교할 기록을 읽을 수 없었어요."],
    ["최근 대화 점검", "모아", 2, "완료", "12:38", "최근 대화 8개를 확인했어요."],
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
  function Agents({model}) {
    const {sample,agents:{history,state,all,selected},update} = model;
    const title = "에이전트";
    if (state === "none") return null;
    if (state) {
      const message = {loading:"목록을 확인하고 있어요.",unsupported:"이 서버에서는 목록을 볼 수 없어요.",
        unobservable:"작업 상태를 불러오지 못했어요."};
      return h("section",{className:"railGroup", "aria-label":title},
        h("b",null,title),h("small",{role:"status"},message[state]),
        state === "unobservable" && h(InlineActions,{kind:"retry",onPrimary:()=>update({state:null})}));
    }
    const agent = ([name,bot,preset,status,time,description],index) => {
      const taskTitle = sample.long && index===0 && status==="진행 중" ? "이전 배포와 현재 버전의 검색 결과 차이와 새로 생긴 문제점 정리" : name;
      const open = name===selected;
      return h(React.Fragment,{key:name},
        h(SettingRow,{title:taskTitle,sub:bot+" · "+status+" "+time,
          art:h(BotFace,{preset}),titlePolicy:"label",next:true,
          trigger:{"aria-expanded":open,"aria-label":taskTitle+" · "+bot+" · "+status+" "+time,"data-status":status},
          onClick:()=>update({selected:open?null:name})}),
        open && h("div",{className:"threadAgentDetail"},
          h("b",null,taskTitle), h("span",null,description)));
    };
    const failures = previousRows.filter(item=>item[3]==="실패").length;
    return h("section",{className:"railGroup threadWorkers","aria-label":title},
      h("div",{className:"threadRule"},h("b",null,title),h("small",null,"진행 ",workerRows.filter(row=>row[3]==="진행 중").length,"명 · 대기 ",workerRows.filter(row=>row[3]==="대기 중").length,"명")),
      workerRows.map(agent),
      h(SettingRow,{title:"이전 작업",trigger:{"aria-expanded":history},
        onClick:()=>update({history:!history,all:false,selected:null})},
        h("small",null,previousRows.length+"건 · ",h("span",{"data-result":"failed"},"실패 "+failures+"건"))),
      history && h("div",{className:"threadPrevious"},
        previousRows.slice(0,all?previousRows.length:2).map(agent),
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
      h(Agents,{model}),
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
      : "2/3 · 실패 1";
    return { schedules: scheduleLabel, agents: agentLabel };
  }
  return { cases, Panel, Schedules, Agents, Settings, Transcript, summary, useExample };
})();
