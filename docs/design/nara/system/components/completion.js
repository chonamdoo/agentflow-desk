const CompletionEvidence = (() => {
  const data = {
    setup:["처음 · 프로젝트 꺼짐"],
    remoteProject:["원격 프로젝트 · 켤 수 없음"],
    remoteEnabled:["원격 프로젝트 · 기존 승인 해제"],
    unsupported:["사용할 수 없는 설정"],
    loadingConfig:["설정 불러오는 중"],
    configOffline:["설정 불러오기 실패"],
    configSaveFailed:["승인 저장 실패"],
    removalFailed:["끄기 저장 실패"],
    configDeleted:["프로젝트 없음"],
    configSessionExpired:["연결 만료"],
    configDisabled:["저장 중 서버에서 꺼짐","projectHidden"],
    projectHidden:["서버에서 비활성 · 프로젝트"],
    hidden:["서버에서 비활성 · 대화"],
    manualOnly:["직접 확인만 사용 가능"],
    behaviorHidden:["직접 확인 미지원","passed"],
    deliveryUpdate:["같은 카드에 검사 진행과 결과 갱신"],
    automatic:["대화별 자동 수정 · 최대 3회"],
    automaticOff:["대화별 자동 수정 끔"],
    automaticOne:["대화별 자동 수정 · 최대 1회"],
    automaticInvalid:["저장한 횟수를 읽지 못함"],
    automaticFailed:["저장 실패 · 이전 횟수"],
    automaticLate:["이미 시작한 자동 수정"],
    automaticBranch:["갈라진 대화의 자동 수정"],
    automaticReadOnly:["읽기 전용 · 자동 수정 제외"],
    automaticHidden:["검사 명령 없음 · 자동 수정 제외"],
    otherSession:["다른 대화에서 수정","passed",null,"같은 작업 폴더의 다른 대화에서 코드가 바뀌었어요."],
    nestedProject:["하위 저장소 변경 미확인","passed",null,"하위 저장소의 변경을 확인하지 못했어요."],
    latestSkip:["코드 정보 없이 건너뜀","passed",null,"가장 최근에 건너뛴 항목이 있어요."],
    missingVersion:["버전 확인 불가"],
    oneQuestion:["한 항목 · 방법 안내 없음"],
    tenQuestions:["열 항목 · 기기와 조작 안내"],
    unknownState:["검사 상태 미지원","unknown",null,"검사 상태를 확인할 수 없어요."],
    unknownReason:["중단 이유 미지원","unknown",null,"검사 결과의 사유를 확인할 수 없어요."],
    duplicate:["검사 중복 경고"],
    enabled:["승인하고 켬"],
    disabled:["승인 취소 뒤 꺼짐"],
    member:["소유자 권한 없음"],
    viewer:["보기 전용"],
    configChanged:["승인하면 명령 변경","changed"],
    configEmpty:["승인하면 빈 명령","empty"],
    configInvalid:["승인하면 설정 오류","invalid"],
    configDenied:["승인하면 권한 거절","ownerOnly"],
    changed:["재조회 · 달라진 명령"],
    empty:["명령 없음"],
    invalid:["설정 오류"],
    ownerOnly:["승인 거절"],
    revoked:["승인 이후 명령 변경"],
    pending:["검사 대기","검사를 기다리고 있어요"],
    running:["검사 실행 중","명령을 검사하고 있어요"],
    queued:["자동 수정 대기","자동 수정 순서를 기다리고 있어요"],
    retry:["자동 수정 중","실패한 검사를 다시 확인하고 있어요"],
    runningAgain:["수정 후 재검사","수정한 코드에서 검사 중이에요"],
    passed:["명령 통과 · 확인 전","passed"],
    confirmed:["명령 통과 · 동작 확인","passed","confirmed"],
    failed:["검사 실패","failed",null,"검색 조건을 저장한 뒤 목록이 사라졌어요."],
    failedButConfirmed:["명령 실패 · 동작 확인","failed","confirmed","자동 검사 하나가 실패했어요. 사람이 확인한 두 항목은 모두 맞아요."],
    notRun:["실행하지 못함","not_run"],
    unknown:["알 수 없는 검사 결과","unknown",null,"검사 결과를 읽을 수 없어요."],
    unknownBehavior:["알 수 없는 확인 값","passed","other"],
    oldServer:["이전 서버 · 확인 값 없음","passed",null],
    limit:["자동 반환 상한","failed",null,"세 번 수정을 요청해 자동 수정을 멈췄어요."],
    noProgress:["같은 실패 반복","failed",null,"수정 뒤에도 같은 오류가 나서 멈췄어요."],
    cannotRetry:["자동 턴 사용 불가","failed",null,"이 대화에서는 자동 수정을 실행할 수 없어요."],
    interrupted:["서버 재시작","not_run",null,"서버가 다시 켜져 검사를 멈췄어요. 작업을 이어 가도 이 검사는 다시 실행되지 않아요."],
    needApproval:["명령 재승인 필요","not_run",null,"명령이 바뀌었어요. 프로젝트 설정에서 다시 확인하세요."],
    remote:["다른 컴퓨터","not_run",null,"연결된 다른 컴퓨터에서는 이 검사를 실행할 수 없어요."],
    error:["명령 실행 오류","not_run",null,"검사 도구를 열지 못했어요."],
    userMessage:["새 지시로 중단","not_run",null,"새 지시가 도착해 멈췄어요."],
    cancelled:["사용자가 취소","not_run",null,"직접 취소한 검사예요."],
    emergency:["자동 작업 잠김으로 중단","not_run",null,"자동 작업 잠김으로 검사를 멈췄어요."],
    paused:["프로젝트 정지","not_run",null,"프로젝트가 멈춰 검사도 멈췄어요."],
    providerOff:["제공자 중지","not_run",null,"모델 제공자와의 연결을 껐어요."],
    usageLimit:["계정 한도","not_run",null,"사용 한도에 도달해 자동 수정을 멈췄어요."],
    policy:["제한된 실행","not_run",null,"허용된 범위를 벗어나 검사를 중단했어요."],
    changedApproval:["승인 취소","not_run",null,"검사 승인이 바뀌어 멈췄어요."],
    featureOff:["검사 도중 비활성화","not_run",null,"검사 설정이 꺼져 멈췄어요."],
    stopUnknown:["중단 주체 확인 불가","unknown",null,"중단 이유를 확인할 수 없어요."],
    usageKnown:["자동 사용량 · 전체","passed"],
    usagePartial:["자동 사용량 · 일부","failed"],
    usageUnknown:["자동 사용량 · 모름","failed"],
    manualRetryOff:["자동 수정 꺼짐 · 검사만 실행","failed",null,"이 대화에서 자동 수정을 꺼서 검사 결과만 남겼어요."],
    lowerLimit:["이미 두 번 수정 · 상한 낮춤","failed",null,"이미 두 번 수정을 요청했어요. 다음 검사부터 최대 한 번씩 요청해요."],
    noAutomatic:["자동 턴 없음","passed"],
    stale:["확인 뒤 코드 변경","passed",null,"코드가 바뀌었어요. 현재 화면을 다시 확인하세요."],
    commitOnly:["커밋 뒤 다시 확인","passed",null,"검사한 뒤 새 커밋이 생겼어요."],
    fingerprintMissing:["코드를 읽지 못함","passed",null,"지금 코드를 확인하지 못했어요."],
    staleAnswer:["다른 코드에서 확인","passed",null,"확인 당시 화면이 현재 버전과 달라요."],
    allPrevious:["새 확인 목록으로 변경","passed",null,"이전 목록을 확인했어요. 지금 목록은 확인 전이에요."],
    newerConflict:["다른 목록의 다름","passed",null,"같은 코드에서 다른 결과가 보고됐어요."],
    unboundDifference:["코드가 없는 다름","passed",null,"버전을 확인하지 못한 다른 결과가 있어요."],
    noTree:["검사 중 코드 변경","passed",null,"검사 중에 코드가 바뀌어 결과를 대조할 수 없어요."],
    ask:["직접 확인 전"],
    waiting:["목록 대기"],
    invalidList:["목록을 읽지 못함"],
    ready:["목록 도착"],
    firstMatch:["한 항목만 확인"],
    skipped:["건너뛴 항목"],
    differs:["예상과 다른 결과"],
    matched:["직접 확인 두 건"],
    noAccess:["직접 확인 권한 없음"],
    previousList:["지난 확인 결과 조회"],
    photo:["의견과 사진 첨부"],
    noteTooLong:["의견이 너무 김"],
    invalidPhoto:["사진 한도 초과"],
    saveFailed:["저장 실패"],
    requestFix:["다시 시키기 전 확인"],
    fixQueued:["수정 요청 접수"],
    fixChanged:["최근 결과 변경됨"],
  };
  const h=(...args)=>React.createElement(...args);
  const settings=["remoteProject","remoteEnabled","unsupported","loadingConfig","configOffline","configSaveFailed","removalFailed","configDeleted","configSessionExpired","configDisabled","projectHidden","setup","duplicate","enabled","disabled","member","viewer","configChanged","configEmpty","configInvalid","configDenied","changed","empty","invalid","ownerOnly","revoked"];
  const progress=["pending","running","queued","retry","runningAgain"];
  const human=["manualOnly","missingVersion","oneQuestion","tenQuestions","ask","waiting","invalidList","ready","firstMatch","skipped","differs","matched","noAccess","previousList","photo","noteTooLong","invalidPhoto","saveFailed","requestFix","fixQueued","fixChanged"];
  const cases=Object.fromEntries(Object.entries(data).map(([key,[label,badge,behavior,reason]])=>[key,{
    label,badge,behavior,reason,step:settings.includes(key)?854:undefined,
    request:settings.includes(key)||key.startsWith("automatic")?"":"검색 필터를 저장하고 다시 열 수 있게 고쳐 줘.",
  }]));
  const status={passed:"검사 명령 통과",failed:"검사 실패",not_run:"실행하지 못함"};
  const values={matches:"맞아요",differs:"달라요",skipped:"건너뜀"};
  const usage={
    known:"입력 1,240 · 출력 310 · 캐시 480",
    partial:"입력 820 · 출력 130 · 캐시 150 · 2회 중 1회는 모름",
    unknown:"모름",
  };
  const settingNotes={
    remoteProject:"다른 컴퓨터의 프로젝트에서는 검사를 켤 수 없어요.",
    remoteEnabled:"다른 컴퓨터의 프로젝트여서 검사를 실행하지 않아요. 이전 승인을 취소할 수 있어요.",
    unsupported:"지금은 이 프로젝트에서 검사를 사용할 수 없어요.",
    loadingConfig:"검사 설정을 불러오고 있어요.",
    configOffline:"연결이 끊겨 검사 설정을 가져오지 못했어요.",
    configDeleted:"프로젝트를 찾을 수 없어요.",
    configSessionExpired:"연결이 만료됐어요. 다시 연결한 뒤 설정을 확인하세요.",
    changed:"명령이 바뀌어 다시 불러왔어요. 바뀐 명령을 확인하고 승인하세요.",
    revoked:"승인한 명령이 바뀌었어요. 다시 승인할 때까지 실행하지 않아요.",
    empty:"사용할 검사 명령이 없어요. 프로젝트에 명령을 추가한 뒤 다시 확인하세요.",
    invalid:"프로젝트 설정을 읽지 못했어요. 설정을 고친 뒤 다시 확인하세요.",
    ownerOnly:"소유자 권한이 필요해요. 설정을 변경하지 않았어요.",
    member:"소유자만 명령 실행을 승인할 수 있어요.",
    viewer:"보기 전용으로 연결했어요. 소유자만 설정을 바꿀 수 있어요.",
  };
  function Configuration({model}) {
    const {current,go,sample}=model;
    const [checked,check]=React.useState(false);
    const [error,warn]=React.useState("");
    const onWeb=location.pathname.endsWith("/design-system.html")
      ?["web","mobileWeb"].includes(urlParams.get("platform") || "web")
      :urlParams.has("web")||urlParams.get("phone")==="web";
    if(current==="projectHidden")return h("div",{className:"flowBody","data-part":"project-options","data-case":current},
      h(SettingRow,{title:"프로젝트",sub:"검색 개선"}),
      h(SettingRow,{title:"작업 폴더",sub:"search-ui"}));
    const on=["enabled","remoteEnabled","removalFailed"].includes(current);
    const approved=on||current==="revoked";
    const blocked=["member","viewer","ownerOnly","invalid","empty","remoteProject","remoteEnabled","unsupported"].includes(current);
    const unavailable=["configDeleted","configOffline","configSessionExpired","loadingConfig"].includes(current);
    const canChange=onWeb&&!urlParams.has("readOnly")&&!["member","viewer","ownerOnly"].includes(current);
    const commands=["invalid","empty","remoteProject","remoteEnabled","unsupported"].includes(current)||unavailable?[]:["npm run typecheck","npm test"];
    const submit=key=>{
      if(current==="configSaveFailed")return warn("승인을 저장하지 못했어요. 검사는 꺼져 있어요.");
      if(current==="removalFailed")return warn("승인을 취소하지 못했어요. 설정을 다시 확인하세요.");
      go(key);
    };
    if(["changed","revoked"].includes(current))commands.push("npm run lint");
    const listed=commands.length>0&&h("div",{className:"flowCommands"},commands.map(cmd=>h("code",{key:cmd},cmd)));
    return h("section",{className:"flowBody flowPanel","data-part":"check-config","data-case":current},
      h("div",{className:"between"},h("h3",null,"완료 검사"),!unavailable&&h("span",null,current==="remoteEnabled"?"승인됨 · 실행 불가":on?"승인됨 · 켜짐":"꺼짐")),
      !unavailable&&h("p",null,"코드를 수정하면 검사해요. 자동 수정에 모델 사용료가 들 수 있어요."),
      current==="revoked"&&!onWeb?h("details",{className:"flowDetails"},h("summary",null,"변경된 명령 보기"),listed):listed,
      current==="duplicate"&&h("p",{role:"status"},"검사가 두 번 돌 수 있어요."),
      settingNotes[current]&&h("p",{role:"status"},settingNotes[current]),
      !onWeb&&h("p",{className:"flowNote"},"웹의 프로젝트 설정에서 소유자가 관리해요."),
      onWeb&&urlParams.has("readOnly")&&h("p",{className:"flowNote"},"보기 전용으로 연결했어요."),
      error&&h("p",{role:"alert"},error),
      current==="configOffline"&&h(NaraFlows.Actions,{items:[["다시 시도","setup"]],go}),
      canChange&&!on && commands.length>0&&h(NaraControls.Label,{className:"flowOption"},
        h(NaraControls.Input,{type:"checkbox",checked,disabled:blocked,onChange:e=>check(e.target.checked)}),
        h("span",null,"실행할 명령을 확인했어요")),
      !unavailable&&canChange&&h(NaraFlows.Actions,{items:[
        ...(approved?[[on?"검사 끄기":"이전 승인 취소",current==="remoteEnabled"?"remoteProject":"disabled"]]:[]),
        ...(!on?[["승인하고 켜기",sample.badge||"enabled",blocked||!checked]]:[])],go:submit}));
  }
  function Session({variant="automatic"}) {
    const initialOn=!["automaticOff","automaticInvalid"].includes(variant);
    const [enabled,change]=React.useState(initialOn);
    const [count,choose]=React.useState(["automaticInvalid","automaticOne"].includes(variant)?1:variant==="automaticBranch"?2:3);
    const [message,say]=React.useState(variant==="automaticInvalid"?"저장한 설정을 읽을 수 없어 자동 수정을 껐어요.":"");
    const update=(apply,value)=>{
      if(variant==="automaticFailed")return say("저장할 수 없어 이전 설정을 유지했어요.");
      apply(value);
      say(variant==="automaticLate"?"진행 중인 수정은 계속해요. 다음 검사부터 적용해요.":variant==="automaticBranch"?"이 대화에만 적용했어요. 원래 대화는 최대 2회예요.":"이 대화에 적용했어요.");
    };
    const hidden=["automaticHidden","automaticReadOnly"].includes(variant);
    if(hidden)return h("div",{className:"flowBody","data-part":"session-options","data-case":variant},
      h(SettingRow,{title:"대화 권한",sub:variant==="automaticReadOnly"?"읽기 전용":"편집 허용"}));
    return h("section",{className:"flowBody flowPanel","data-part":"session-checks","data-case":variant,"data-testid":"checks-menu"},
      h("h3",null,"이 대화에서"),
      h(SwitchRow,{label:"통과할 때까지 계속 진행",on:enabled,update:v=>update(change,v),
        sub:"검사에 실패하면 자동으로 수정을 요청해요. 끄면 검사 결과만 남겨요."}),
      h("div",{className:"flowCount"},h("span",null,"자동 수정 횟수"),
        h(SegmentControl,{labels:["1회","2회","3회"],active:count-1,disabled:!enabled,set:i=>update(choose,i+1)})),
      h("small",{className:"flowNote"},"최대 3회까지 모델 사용량이 늘어날 수 있어요."),
      h("details",{className:"flowDetails"},h("summary",null,"승인된 명령 2개"),
        h("div",{className:"flowCommands"},h("code",null,"npm run typecheck"),h("code",null,"npm test"))),
      message&&h("p",{role:"status",className:"flowNote"},message));
  }
  const deliveries=["pending","running","queued","retry","runningAgain","passed","confirmed","stale"];
  function Updates({model}) {
    const [index,show]=React.useState(0);
    React.useEffect(()=>{
      const advance=()=>show(n=>(n+1)%deliveries.length);
      window.addEventListener("nara-next-check",advance);
      return ()=>window.removeEventListener("nara-next-check",advance);
    },[]);
    const current=deliveries[index];
    return h("div",{"data-part":"check-history","data-case":model.current},
      h(Result,{model:{...model,current,sample:cases[current]},hideLink:true}));
  }
  function Result({model,report,hideLink=false}) {
    const {current,sample,go}=model;
    const pending=progress.includes(current);
    const shown=report || sample;
    const verdict=shown.badge;
    const state=pending?shown.badge:status[verdict] || status.not_run;
    const checked=shown.behavior==="confirmed";
    const count=["manualRetryOff","noAutomatic","needApproval","remote","error","notRun"].includes(current)?0:
      current==="limit"?3:verdict==="failed"?2:pending?Number(!["pending","running"].includes(current)):1;
    const summary=count===0||current==="queued"?null:usage[current==="usagePartial"?"partial":current==="usageUnknown"?"unknown":"known"];
    return h("section",{className:"flowBody flowPanel","data-part":"check-result","data-case":current,"data-chain":"example-1"},
      h("div",{className:"flowLines",role:"status","aria-live":"polite"},
        h("h3",{"data-result":pending?"waiting":verdict},state),
        !pending&&h("div",{"data-part":"behavior-check"},checked?"동작 확인":"동작 확인 안 됨"),
        checked&&h("small",{className:"flowNote"},"편집기에서 직접 바꾼 내용은 다음 대화나 결과 저장 전까지 반영되지 않을 수 있어요."),
        !pending&&shown.reason&&h("small",{className:"flowNote"},shown.reason)),
      h("div",{className:"flowBar"},
      h("details",{className:"flowDetails"},
        h("summary",null,"검사 기록"),
        h(NaraFlows.Facts,{rows:[
          ...(verdict==="failed"?[["실패 명령",shown.command||"npm run typecheck"]]:[]),
          ["자동 반환",(shown.returns ?? count)+" / "+(current==="lowerLimit"?2:3)+"회"],
          ["자동 턴",(shown.turns ?? (current==="queued"?0:count))+"회"],
          ...((shown.summary ?? summary)?[["대화 전체 자동 턴 사용량",shown.summary ?? summary]]:[]),
        ]})),
      !pending&&!hideLink&&!["oldServer","unknown","stopUnknown","unknownReason","unknownState","behaviorHidden"].includes(current)&&
        h(NaraFlows.Actions,{items:[[checked?"확인 기록 보기":"직접 확인하기",checked?"matched":"ask"]],go})));
  }
  const baseQuestions=[
    ["저장한 필터가 다시 보이나요?","검색에서 필터를 저장한 뒤 대화를 다시 열어 보세요."],
    ["필터를 지우면 전체 목록이 보이나요?","저장한 필터를 선택하고 지우기를 누르세요."],
  ];
  function Manual({model}) {
    const {current,go}=model;
    const questions=current==="oneQuestion"?[[baseQuestions[0][0]]]:current==="tenQuestions"?[
      ...baseQuestions,
      ["새로 만든 필터에 이름을 붙일 수 있나요?","필터를 만든 뒤 이름을 변경하세요.","iPhone"],
      ["앱을 다시 열어도 이름이 보이나요?","앱을 닫았다가 다시 여세요.","Android"],
      ["검색어 없이도 필터가 적용되나요?","검색어만 지우고 목록을 보세요."],
      ["오프라인일 때 입력이 남아 있나요?","연결이 끊긴 상태에서 검색어를 입력하세요."],
      ["다른 창에도 이름이 바뀌나요?","같은 서버에 연결된 창을 확인하세요.","웹"],
      ["키보드로 필터를 열 수 있나요?","Tab으로 이동해서 Enter를 누르세요.","Mac"],
      ["결과가 없는 상태를 확인할 수 있나요?","목록에 없는 이름을 검색하세요."],
      ["대화에 돌아왔을 때 입력하던 글이 그대로 있나요?","검색을 닫고 입력창을 확인하세요."],
    ]:baseQuestions;
    const standalone=current==="manualOnly";
    const start={firstMatch:["matches",""],skipped:["matches","skipped"],differs:["matches","differs"],
      matched:["matches","matches"],previousList:["matches","matches"],photo:["matches",""],requestFix:["matches","differs"]};
    const initial=start[current]||questions.map(()=>"");
    const [results,record]=React.useState(initial);
    const [item,open]=React.useState(initial[0]?1:0);
    const [selection,pick]=React.useState(initial[item]);
    const [notes,saveNotes]=React.useState(initial.map(value=>value==="differs"?"목록이 비어요.":""));
    const [memo,write]=React.useState(current==="noteTooLong"?"가".repeat(401):current==="photo"?"필터 아래 목록이 비어요.":notes[item]);
    const [message,tell]=React.useState(current==="invalidPhoto"?"사진만 4장까지 추가하세요. 한 장 8MiB, 합계 12MiB까지예요.":"");
    const [pictures,attach]=React.useState(initial.map((_,i)=>current==="photo"&&i===1?[{name:"검색 결과.png",size:180000}]:[]));
    const [files,stage]=React.useState(pictures[item]);
    const [sent,send]=React.useState(initial.map(()=>false));
    const asked=sent[item];
    const ask=v=>send(old=>old.map((s,i)=>i===item?v:s));
    const drafts=React.useRef({});
    const [review,present]=React.useState(current==="requestFix");
    const locked=current==="noAccess"||current==="previousList";
    const long=Array.from(memo).length>400;
    const changed=notes[item]!==memo || results[item]!==selection || files!==pictures[item];
    const confirmed=results.every(v=>v==="matches")&&current!=="previousList";
    const cycle=index=>{
      if(index===item)return;
      drafts.current[item]={selection,memo,files};
      const draft=drafts.current[index];
      open(index);pick(draft?.selection??results[index]);write(draft?.memo??notes[index]);stage(draft?.files??pictures[index]);tell("");present(false);
    };
    const save=()=>{
      if(!selection || long || locked)return;
      if(current==="saveFailed")return tell("저장하지 못했어요. 입력한 내용은 남아 있어요.");
      record(old=>old.map((v,i)=>item===i?selection:v));
      saveNotes(old=>old.map((v,i)=>item===i?memo:v));
      attach(old=>old.map((v,i)=>item===i?files:v));
      ask(false);present(false);tell("저장했어요. 본인 · 오후 1:16");
    };
    const add=e=>{
      const list=Array.from(e.target.files||[]);
      if(!list.length)return;
      if(files.length+list.length>4||list.some(f=>!f.type.startsWith("image/")||f.size>8388608)||list.reduce((t,f)=>t+f.size,0)+files.reduce((sum,f)=>sum+f.size,0)>12582912){
        tell("사진만 4장까지 추가하세요. 한 장 8MiB, 합계 12MiB까지예요.");e.target.value="";return;
      }
      const picked=list.map(({name,size})=>({name,size}));
      stage([...files,...picked]);tell("");e.target.value="";
    };
    const waiting=current==="waiting"||current==="fixQueued";
    const startCase=["ask","waiting","invalidList","fixQueued","fixChanged"].includes(current);
    const original=model.origin && !human.includes(model.origin)?cases[model.origin]:cases.passed;
    const recheck=current==="missingVersion"||!["passed","failed"].includes(original.badge)||["otherSession","nestedProject","latestSkip","noTree","commitOnly","stale","fingerprintMissing","staleAnswer","newerConflict","unboundDifference"].includes(model.origin);
    const messageFor={
      ask:"이 대화에서 직접 해 볼 일을 목록으로 받을 수 있어요.",
      waiting:"확인 목록을 기다리고 있어요.",
      invalidList:"확인할 목록을 읽지 못했어요.",
      fixQueued:"수정 요청을 보냈어요. 이 대화에서 이어 갈게요.",
      fixChanged:"최근 확인 결과가 바뀌어 요청을 보내지 않았어요.",
    };
    if(startCase)return h("div",{"data-part":"manual-check","data-case":current},
      h(Result,{model,report:original,hideLink:true}),
      h(NaraFlows.Notice,{title:messageFor[current],tone:current==="invalidList"||current==="fixChanged"?"warning":undefined,
        actions:waiting?[]:current==="fixChanged"?[["최신 목록 보기","ready"]]:[[current==="ask"?"목록 요청":"다시 요청","waiting"]],go}));
    return h("section",{className:"flowBody flowChecks","data-part":"manual-check","data-case":current},
      !standalone&&h(Result,{model,hideLink:true,report:{...original,behavior:confirmed&&!recheck?"confirmed":"unconfirmed"}}),
      h("div",{className:"flowPanel"},
        h("div",{className:"between"},h("h3",null,current==="previousList"?"지난 확인 목록":"직접 확인"),h("span",null,(item+1)+" / "+questions.length)),
        h("p",{className:"flowNote"},current==="missingVersion"?"코드 확인 불가 · 결과를 남겨도 이 코드의 동작 확인으로 표시하지 않아요.":current==="previousList"?"이전 코드에서 확인한 결과예요.":current==="noAccess"?"보기 전용으로 연결했어요.":"내 기기에서 직접 해 보고 결과를 남겨 주세요."),
        h("div",{className:"flowLinks"},questions.map(([label],index)=>
          h(SettingRow,{key:index,title:label,sub:values[results[index]]||"아직 확인하지 않음",
            titlePolicy:"body",trigger:{"aria-current":item===index?"step":undefined},onClick:()=>cycle(index)}))),
        questions[item][2]&&h("small",{className:"flowNote"},"확인할 기기 · "+questions[item][2]),
        questions[item][1]&&h("p",null,questions[item][1]),
        results[item]&&h("small",{className:"flowNote"},"본인 · 오후 1:16 · "+values[results[item]],notes[item]&&" · "+notes[item]),
        !locked&&h("fieldset",{className:"flowOptions"},
          h("legend",null,"확인 결과"),
          Object.entries(values).map(([key,label])=>h(NaraControls.Label,{key,className:"flowOption"},
            h(NaraControls.Input,{type:"radio",name:"manualCheck",checked:selection===key,onChange:()=>{pick(key);tell("")}}),h("span",null,label)))),
        !locked&&h(NaraControls.Label,{className:"flowField"},
          "의견 (선택)",h(NaraControls.Input,{type:"text",value:memo,onChange:e=>write(e.target.value),"aria-invalid":long}),
          long&&h("small",{role:"alert"},"한 줄에 400자까지 적을 수 있어요.")),
        !locked&&h(NaraControls.Label,{className:"flowFile"},"사진 추가",
          h(NaraControls.Input,{type:"file",accept:"image/*",multiple:true,onChange:add})),
        files.length>0&&h("div",{className:"flowFiles"},
          files.map((file,index)=>h("div",{key:index},file.name,
            !locked&&h(Button,{className:"textAction",onClick:()=>stage(files.filter((_,i)=>i!==index)),"aria-label":file.name+" 삭제"},"삭제")))),
        message&&h("p",{role:"status",className:"flowNote"},message),
        asked&&h("p",{role:"status",className:"flowNote"},"수정 요청을 보냈어요. 이 대화에서 답을 기다리고 있어요."),
        !locked&&h(NaraFlows.Actions,{items:[
          ...(results[item]==="differs"&&!changed&&!asked?[["다시 시키기","fix"]]:[]),
          ["결과 저장","save",!changed||long||!selection],
        ],go:key=>key==="save"?save():present(true)}),
        review&&!changed&&!asked&&h("div",{className:"flowReview"},
          h("strong",null,"이 대화에 수정 요청을 보낼까요?"),
          h("p",null,questions[item][0],notes[item]?" · "+notes[item]:""),
          h("p",{className:"flowNote"},"확인한 항목과 의견, 첨부한 사진, 코드 버전을 함께 보내요."),
          h(NaraFlows.Actions,{items:[["취소","cancel"],["보내기","send"]],go:key=>{present(false);if(key==="send")ask(true)}}))),
    );
  }
  function View({model}) {
    if(model.current==="hidden")return h("p",{"data-part":"conversation-answer","data-case":"hidden"},"저장한 검색 필터를 대화에서 다시 열 수 있게 바꿨어요.");
    if(model.current==="deliveryUpdate")return h(Updates,{model});
    if(model.current.startsWith("automatic"))return h(Session,{variant:model.current});
    return h(settings.includes(model.current)?Configuration:human.includes(model.current)?Manual:Result,{model});
  }
  return NaraFlows.register({screen:"verification",param:"proofCase",initial:"passed",name:"완료 검사와 직접 확인",
    group:"작업",description:"검사 명령의 결과와 사람이 화면에서 확인한 결과를 구분해요. 기능을 열어도 프로젝트마다 처음에는 꺼져 있어요.",
    subject:"검색 필터 저장",cases,View,Configuration,Result,Session});
})();