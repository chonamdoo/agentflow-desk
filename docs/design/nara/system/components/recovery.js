const RestartStatus = (() => {
  const preferences = {
    settings:{"label":"기본 켜짐 · 팀 4개"},
    off:{"label":"자동 이어 하기 끔","enabled":false},
    readonly:{"label":"소유자만 변경 가능","readonly":true},
    denied:{"label":"변경 거절 · 기존 값 유지","denied":true},
    legacy:{"label":"기능을 지원하지 않는 서버","legacy":true},
    invalid:{"label":"저장된 값 형식 오류","invalid":true,"enabled":false},
    pending:{"label":"설정 읽기 대기","reading":true},
    small:{"label":"팀 최소 1개","slots":1},
    large:{"label":"팀 최대 8개","slots":8},
    turnOnly:{"label":"팀 수 설정만 지원","noRestore":true},
    resumeOnly:{"label":"자동 이어 하기만 지원","noSlots":true},
    saving:{"label":"설정 저장 중","saving":true},
    closeQueue:{"label":"예약 취소 안내","queued":2},
    offline:{"label":"서버 연결 끊김","offline":true},
    badLimit:{"label":"팀 수 변경 실패","badLimit":true},
  };
  const events = {
    continued:["일반 대화 · 자동 재개","서버가 다시 켜져 하던 일을 이어 가요.","done"],
    pm:["PM 대화 · 자동 재개","서버가 다시 켜져 PM이 답변을 이어 가요.","done"],
    worker:["PM 답만 멈춘 경우","PM의 답은 멈췄고, 승인한 작업은 이어 가요.","done"],
    team:["팀 · 리더만 복구","팀 리더가 끝난 조사를 확인하고 남은 일을 이어 가요.","done"],
    attached:["개발 실행 · 다시 연결","실행 중이던 개발 작업에 다시 연결했어요.","done"],
    bot:["봇 답변 · 한 번 재개","서버가 다시 켜져 봇이 작성하던 답을 이어 가요.","done"],
    schedule:["예약 · 진행 중이던 작업","오후 1시에 시작한 예약 작업을 이어 가요.","done"],
    missed:["예약 · 지나간 시각","서버가 꺼져 있을 때 지난 예약은 실행하지 않았어요.","normal"],
    routine:["자동화 · 중복 실행 방지","끊겼던 자료 정리 한 건만 이어 가요.","done"],
    waiting:["실행 자리 대기","서버가 다시 켜졌어요. 실행 순서가 되면 이어 갈게요."],
    checking:["이전 실행 확인 대기","이전 실행이 끝났는지 확인하고 있어요.","normal","confirmStop"],
    retryStop:["다시 멈추기","이전 실행을 다시 멈추고 있어요."],
    checkOnly:["다시 확인하기","중단 요청을 보내지 않고 남은 실행만 확인 중이에요."],
    remaining:["남은 실행이 있음","이전 실행 1개가 아직 멈추지 않았어요.","warning","confirmStop"],
    reading:["서버 설정 조회 실패","자동으로 이어 갈 수 있는지 설정을 확인하고 있어요."],
    manual:["자동 이어 하기 끔","자동 이어 하기가 꺼져 있어요. 끊긴 일을 직접 이어 갈 수 있어요.","normal","resume"],
    presses:["5분 안에 세 번 재시작","5분 안에 세 번 이어 하다 끊겨 멈췄어요.","warning","resume"],
    owner:["사용자가 중단","직접 멈춘 작업이라 다시 시작하지 않았어요."],
    stoppedTeam:["팀 전체 중단","팀 전체를 멈춰서 작업을 다시 시작하지 않았어요."],
    emergency:["자동 작업 잠김","자동 작업이 잠겨 있어 작업을 이어 갈 수 없어요.","warning"],
    project:["프로젝트 멈춤","프로젝트가 멈춰 있어요. 다시 연 뒤 이어 갈 수 있어요."],
    archived:["보관한 대화","보관한 작업이에요. 보관을 해제한 뒤 이어 갈 수 있어요."],
    cleared:["정지 해제 뒤","정지를 풀었어요. 직접 이어 해야 다시 시작해요.","normal","resume"],
    waitingAnswer:["사람의 답 대기","답을 기다리던 요청이 있어요. 답하면 이어 갈게요.","normal","answer"],
    approval:["이전 도구 승인 만료","기다리던 승인이 만료됐어요. 이어 하면 다시 물어봐요.","warning","resume"],
    secret:["비밀 값 대기","입력이 필요해 자동으로 이어 가지 않았어요.","normal","resume"],
    teamApproval:["팀원 한 명의 승인 만료","팀원의 승인이 만료돼 팀 전체가 기다려요.","warning","resume"],
    cost:["사용량 한도에 도달","팀 한도에 도달해 멈췄어요. 100만을 더 쓸 수 있어요.","warning","more"],
    expiry:["팀 진행 시간 초과","한 시간이 지나 팀을 멈췄어요. 끝난 조사 결과는 남겼어요."],
    replaced:["새 메시지 우선","새 요청이 있어 이전 작업을 다시 시작하지 않았어요."],
    queued:["먼저 대기하던 글","기다리던 말부터 보냈어요. 끊긴 요청은 되풀이하지 않아요."],
    removed:["기기 연결 해제","보낸 기기의 연결이 해제돼 자동으로 이어 가지 않았어요.","warning","resume"],
    provider:["제공자 변경","모델 제공자가 바뀌어 자동으로 이어 가지 않았어요.","normal","resume"],
    account:["계정 변경","사용할 계정이 바뀌어 자동으로 이어 가지 않았어요.","normal","resume"],
    blocked:["현재 권한으로 실행 불가","지금 권한으로는 끊긴 작업을 이어 갈 수 없어요.","warning","blocked"],
    missing:["폴더·첨부 확인 불가","첨부를 열 수 없어 자동으로 이어 가지 않았어요.","warning","unavailable"],
    old:["이전 기록","전에 끊긴 작업이 있어요. 직접 이어 갈 수 있어요.","normal","resume"],
    starting:["수동 재개 접수","이어 하기를 접수했어요. 끝난 일부터 확인할게요."],
    renewed:["한도 추가 접수","남은 일만 새 한도로 이어 가요.","done"],
    refused:["재개 요청 거절","작업 권한을 확인한 뒤 다시 시도하세요.","warning","blocked"],
    unavailable:["재개 요청 전 자료 확인","첨부를 다시 연결한 뒤 시도하세요.","warning","unavailable"],
    sendCheck:["발송 결과를 모름","보냈는지 확인할 수 없어 다시 보내지 않았어요.","warning","delivery"],
    noSend:["발송 안 함 확인","발송하지 않은 것으로 기록했어요. 보내려면 새 승인이 필요해요."],
    delivered:["발송 확인됨","이미 보낸 것으로 기록했어요. 다시 보내지 않아요.","done"],
    reply:["대기하던 질문 열기","어떤 기간을 비교할까요?","normal","period"],
    previousWeek:["지난주 선택","지난주를 기준으로 작업을 이어 가요.","done"],
    received:["사람이 답한 뒤","답을 받았어요. 정한 기간으로 작업을 이어 가요.","done"],
    botStop:["봇을 직접 중단","직접 멈춘 봇 답변은 다시 시작하지 않았어요."],
    botWaiting:["이전 봇 실행 확인","끊긴 봇 실행이 끝났는지 확인하고 있어요."],
    botSettled:["응답 도착 후 중단","서비스가 답한 뒤 봇이 멈췄어요. 같은 요청을 다시 보내지 않았어요. 결과를 확인해 주세요.","warning"],
    botReleased:["전송 전 취소 확인","이전 요청이 전송되지 않은 것을 확인했어요. 다른 중단 사유가 없어 봇이 이어 가요.","done"],
    botTurnKey:["답변에만 남은 시도 기록","보내기를 시도한 기록이 이 답변에 남아 있어요. 중복 발송을 막기 위해 다시 보내지 않았어요.","warning"],
    botReserved:["발송을 준비하다 중단","이전 요청을 보냈는지 확인할 수 없어요. 발송 기록을 먼저 확인해 주세요.","warning"],
    routineSent:["전송한 뒤 끊긴 자동화","메시지 전송이 끝난 뒤 자동화가 끊겼어요. 같은 메시지는 다시 보내지 않았어요.","warning"],
    botEffect:["봇의 외부 작업 시작","이미 발송을 시도했어요. 보낸 기록을 확인한 뒤 새로 요청하세요.","warning"],
    botUncertain:["직접 요청의 결과 미확인","외부 작업의 결과를 확인할 수 없어요. 기록을 확인한 뒤 새로 요청하세요.","warning"],
    routineEffect:["변경 도구를 연결한 자동화","자동화가 외부 자료를 바꿨을 수 있어요. 결과를 확인한 뒤 새로 요청하세요.","warning"],
  };
  const actions={
    resume:[["이어 하기","starting"]],
    confirmStop:[["다시 멈추기","retryStop"],["다시 확인하기","checkOnly"]],
    more:[["이어 하기","renewed"]],
    blocked:[["이어 하기","refused"]],
    unavailable:[["이어 하기","unavailable"]],
    delivery:[["안 보냈어요","noSend"],["보냈어요","delivered"]],
    answer:[["요청 보기","reply"]],
    period:[["이번 주","received"],["지난주","previousWeek"]],
  };
  const prompts={
    pm:"검색 개선 작업을 나눠서 진행 상황을 알려 줘.",
    team:"고객이 검색을 불편해한 이유를 두 가지로 나눠서 조사해 줘.",
    bot:"이번 회의에서 정한 내용을 요약해 줘.",
    schedule:"매일 오후 한 시에 지난 하루의 문의를 정리해 줘.",
    delivery:"고객 안내문을 작성해 줘. 보내기 전에는 꼭 물어봐.",
    compare:"방문자 수가 어떻게 달라졌는지 비교해 줘.",
  };
  const prompt=key=>{
    if(key==="schedule"||key==="missed")return prompts.schedule;
    if(key==="waitingAnswer"||key==="reply"||key==="received"||key==="previousWeek")return prompts.compare;
    if(["sendCheck","noSend","delivered","botEffect","botSettled","botReleased","botTurnKey","botReserved","routineSent","botUncertain","routineEffect"].includes(key))return prompts.delivery;
    if(key.startsWith("bot")||key==="routine")return prompts.bot;
    if(key.startsWith("team")||["stoppedTeam","cost","expiry","renewed"].includes(key))return prompts.team;
    if(["pm","worker","attached"].includes(key))return prompts.pm;
  };
  const cases={
    ...Object.fromEntries(Object.entries(events).map(([key,[label,title,tone,action]])=>
      [key,{label,title,tone,action,request:prompt(key)}])),
    ...Object.fromEntries(Object.entries(preferences).map(([key,sample])=>[key,{...sample,settings:"jobs"}])),
  };
  const parallel=Array.from({length:8},(_,i)=>(i+1)+"개");
  const h=(...args)=>React.createElement(...args);
  function Preferences({values,set,example,disconnected=false}) {
    const selected=example ?? urlParams.get("recoveryCase");
    const mode=preferences[selected] || preferences.settings;
    const [saved,show]=React.useState("");
    const [dismissed,close]=React.useState(false);
    const offline=mode.offline||disconnected;
    const locked=Boolean(offline||mode.readonly||mode.saving||mode.reading);
    const on=values._restart ?? mode.enabled ?? true;
    const slots=values._teamSlots ?? mode.slots ?? 4;
    const note=offline?"서버 연결이 끊겼어요. 연결된 뒤 바꿀 수 있어요.":
      mode.saving?"저장 중이에요.":mode.readonly?"소유자만 이 설정을 바꿀 수 있어요.":saved;
    const update=(item,value)=>{
      if(locked)return;
      if(mode.denied||mode.badLimit && item==="_teamSlots"){
        show(mode.denied?"변경할 권한이 없어 이전 설정을 유지했어요.":"팀 수를 저장하지 못했어요. 이전 설정을 유지했어요.");
        return;
      }
      set(item,value);
      if(item==="_restart"&&!value&&mode.queued&&!dismissed){
        close(true);
        show("기다리던 자동 시작 "+mode.queued+"건을 취소했어요. 다시 켜도 직접 이어 해야 해요.");
      } else if(item==="_teamSlots")show("이미 진행 중인 팀은 계속 일해요. 새 팀부터 적용해요.");
      else show("");
    };
    const ref=React.useRef(null);
    React.useLayoutEffect(()=>{
      if(!example&&selected&&ref.current)ref.current.scrollIntoView({block:"nearest"});
    },[example,selected]);
    if(mode.legacy)return null;
    const restartLabel="서버 재시작 뒤 이어 하기";
    const countLabel="동시에 실행할 팀 수";
    return SettingsSection("서버에서 실행",mode.reading?
      h(SettingRow,{title:"설정을 확인하고 있어요",sub:"확인할 때까지 자동으로 시작하지 않아요."}):
      h(React.Fragment,null,
        !mode.noRestore&&h(SettingRow,{title:restartLabel,titlePolicy:"body",
          sub:mode.invalid&&values._restart===undefined?"저장된 값을 읽을 수 없어 자동 실행을 껐어요.":
            !on?"끊긴 작업은 직접 이어 갈 수 있어요.":
            mode.queued&&!dismissed?"끄면 기다리던 자동 시작 "+mode.queued+"건도 취소돼요.":
            "서버가 꺼져 끊긴 일만 이어 가요. 모델 사용료가 들 수 있어요.",
          children:h(ToggleSwitch,{label:restartLabel,on,disabled:locked,update:v=>update("_restart",v)})}),
        !mode.noSlots&&h(SettingRow,{title:countLabel,
          sub:"제공자 팀 "+slots+"개가 실행 중이면 새 팀은 기다려요.",
          children:h(SelectField,{label:countLabel,compact:true,list:parallel,index:slots-1,disabled:locked,set:i=>update("_teamSlots",i+1)})}),
        note&&h("small",{className:"settingWarning",role:"status"},note)),
      null,{ref,"data-part":"restart-settings","data-case":selected||"settings"});
  }
  function DemoSettings({current}) {
    const [values,set]=React.useState({});
    return h("div",{className:"setcontent compactSettings"},h(Preferences,{values,example:current,set:(k,v)=>set(old=>({...old,[k]:v}))}));
  }
  function View({model}) {
    const {sample,current,go}=model;
    const [choice,setChoice]=React.useState("");
    const goTo=next=>{
      if(next===current)setChoice(current==="unavailable"?"파일을 아직 열 수 없어요.":"현재 권한으로는 시작할 수 없어요.");
      else go(next);
    };
    if(sample.settings)return sample.legacy?h("div",{className:"flowNote"},"이 서버에서는 두 설정이 모두 숨겨져요."):h(DemoSettings,{current});
    return h("div",{"data-part":"restart-event","data-case":current},
      h(NaraFlows.Notice,{title:sample.title,tone:sample.tone,actions:actions[sample.action],go:goTo,sub:choice||null}),
      current==="replaced"&&h(SentMessage,{text:"자료 정리부터 해 줘.",sentAt:"13:12"}),
      current==="queued"&&h(SentMessage,{text:"일주일 동안 접수된 것만 확인해 줘.",sentAt:"13:11"}));
  }
  return NaraFlows.register({screen:"recovery",param:"recoveryCase",initial:"continued",
    group:"작업",name:"서버 재시작과 이어 하기",description:"다시 시작한 일과 기다리는 이유를 대화에 표시해요. 멈춘 일의 범위와 권한을 먼저 확인해요.",
    request:"고객이 검색하면서 겪은 문제를 정리해 줘.",cases,View,Preferences});
})();