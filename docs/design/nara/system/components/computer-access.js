const NaraComputerAccess = (() => {
  const samples = {
    local:{ label:"이 Mac · 허용됨", local:true, access:"허용됨", screen:"허용됨" },
    missing:{ label:"화면 기록 꺼짐", local:true, access:"허용됨", screen:"허용 필요" },
    denied:{ label:"권한 거절", local:true, access:"거절됨", screen:"거절됨" },
    remote:{ label:"다른 Mac", access:"허용됨", screen:"허용 필요", reason:"연결된 Mac에서만 권한을 바꿀 수 있어요." },
    unsupported:{ label:"다른 운영체제", reason:"이 컴퓨터는 Mac용 권한 설정을 지원하지 않아요." },
    unverified:{ label:"기기 확인 전", reason:"기기 종류를 확인한 뒤 권한을 바꿀 수 있어요." },
    offline:{ label:"연결 끊김", reason:"연결이 끊겼어요. 다시 연결한 뒤 확인하세요." },
    unavailable:{ label:"기능 없음", reason:"연결한 서버에서 컴퓨터 제어를 지원하지 않아요." },
    confirm:{ label:"초기화 전 확인", local:true, access:"허용됨", screen:"허용됨", action:"confirm" },
    resetting:{ label:"초기화 중", local:true, action:"resetting" },
    partial:{ label:"초기화 결과 미확인", local:true, action:"partial" },
    failed:{ label:"설정 열기 실패", local:true, access:"허용 필요", screen:"허용 필요", action:"failed" },
    changed:{ label:"확인 중 연결 변경", local:true, access:"허용됨", screen:"허용됨", action:"confirm", changed:true },
  };
  const cleared = { local:true, access:"허용 필요", screen:"허용 필요" };
  const permissions = [["access","손쉬운 사용","accessibility"],["screen","화면 기록","screen_recording"]];
  const systemNames = ["전체 디스크 접근","자동화","로컬 네트워크","USB 기기","Bluetooth"];
  const webPermissions = {
    prompt:{ label:"알림 요청 전", notifications:"요청 전" },
    granted:{ label:"알림 허용", notifications:"허용됨" },
    denied:{ label:"알림 거절", notifications:"거절됨" },
    unsupported:{ label:"알림 미지원", notifications:"미지원" },
    unknown:{ label:"확인할 수 없음", notifications:"확인 불가" },
    asking:{ label:"요청 중", notifications:"요청 중" },
  };
  const screens = new Set(["server","privacy","permissions"]);
  const h = (...args) => React.createElement(...args);
  const button = (label,id,onClick,props) => h(Button,{ className:"soft", "data-testid":id,onClick,...props },label);
  function Access({ expanded=false, server=false, sample=samples.local, values, set }) {
    const [shown,toggle] = React.useState(server || expanded);
    const [state,change] = React.useState(server && !values.computerSample ? sample.action : "");
    const [note,notify] = React.useState("");
    const current = sample.local && values.computerSample ? (values.computerSample==="reset"?cleared:samples[values.computerSample]) : sample;
    const busy = state === "resetting";
    const readOnly = !current.local;
    const confirming = state === "confirm" && !readOnly;
    const locked = busy || confirming;
    const connect = (id) => {
      set("computerSample",id);
      change("");
    };
    const refresh = () => {
      notify(current.reason || (state==="partial" ? "아직 두 권한을 확인할 수 없어요." : "현재 연결 상태를 확인했어요."));
    };
    const open = name => {
      if (readOnly || locked) return;
      notify(current.action === "failed" ? name+" 설정을 열지 못했어요. 시스템 설정에서 직접 확인하세요." :
        "시스템 설정에서 "+name+" 권한을 확인하세요. 돌아온 뒤 상태를 새로고침하세요.");
    };
    const reset = () => {
      if (readOnly || !confirming) return;
      if (current.changed) {
        connect("unverified");
        notify("연결이 바뀌어 초기화를 취소했어요.");
        return;
      }
      connect("reset");
      notify("두 권한이 꺼진 것을 확인했어요. 다시 허용해야 컴퓨터를 제어할 수 있어요.");
    };
    const text = busy ? "두 권한을 초기화하고 있어요." : note || (state === "partial" ?
      "요청을 보냈지만 결과를 확인하지 못했어요. 권한 상태를 다시 확인하세요." :
      state === "failed" ? "설정을 열지 못했어요. 시스템 설정에서 직접 확인하세요." : "");
    const title = current.local ? "이 Mac의 권한" : "연결된 기기의 권한";
    const rows = shown && h(React.Fragment,null,
      permissions.map(([field,name,id]) => h(SettingRow,{key:id,title:name,
        sub:current[field] || "확인 불가"},
        !readOnly && button("설정 열기",server?"settings-computer-open-"+id.replace("_","-"):"privacy-open-perm-"+id,
          ()=>open(name),{title:name+" 설정 열기",disabled:locked}))),
      server && current.access && h(SettingRow,{title:"제어 도우미",sub:"준비됨"}),
      server && current.local && h(SettingRow,{title:"도우미 권한 초기화",sub:"손쉬운 사용과 화면 기록에만 적용돼요."},
        button("초기화","settings-computer-reset",()=>{notify("");change("confirm")},{disabled:locked})),
      confirming && h("div",{role:"group","aria-label":"권한 초기화 확인",className:"row permissionPrompt"},
        h("strong",null,"두 권한을 초기화할까요?"),
        h("p",null,"다시 허용할 때까지 이 Mac을 제어할 수 없어요."),
        h(InlineActions,{kind:"resetPermissions",onSecondary:()=>change(""),onPrimary:reset})),
      text && h("p",{role:"status",className:"row permissionNote"},text),
      !server && ["알림","마이크","카메라",...systemNames].map(name=>h(SettingRow,{key:name,title:name,sub:"시스템 설정에서 확인"})));
    return SettingsSection(server?"컴퓨터 제어":"기기 권한",h(React.Fragment,null,
      h(SettingRow,{title,sub:current.reason || (server?"연결된 기기를 확인한 뒤 변경할 수 있어요.":"목록을 열어도 권한을 요청하지 않아요.")},
        server ? button("새로고침","settings-computer-refresh",refresh,{disabled:locked}) :
          button(shown?"접기":"보기","privacy-permissions-toggle",()=>toggle(!shown),{"aria-expanded":shown})),
      rows),null,{"data-part":"computer-permissions","aria-busy":busy});
  }
  function Browser({ expanded, sample=webPermissions.prompt }) {
    const [shown,toggle] = React.useState(expanded);
    const [status,update] = React.useState(sample.notifications);
    return SettingsSection("브라우저 권한",h(React.Fragment,null,
      h(SettingRow,{title:"사이트 권한",sub:"현재 브라우저에서 확인해요."},
        button(shown?"접기":"보기","privacy-permissions-toggle",()=>toggle(!shown),{"aria-expanded":shown})),
      shown && h(React.Fragment,null,
        h(SettingRow,{title:"알림",sub:h("span",{role:"status","data-testid":"privacy-perm-state-notifications"},status)},
          status==="요청 전" && button("권한 요청","privacy-perm-request-notifications",()=>update("브라우저에서 응답 대기 중"))),
        h(SettingRow,{title:"마이크",sub:"요청 전"}),
        h(SettingRow,{title:"카메라",sub:"확인 불가 · 사이트 설정에서 확인"}),
        h("details",{className:"row permissionNote"},
          h("summary",null,"브라우저에서 확인할 수 없는 권한"),
          [...permissions.map(item=>item[1]),...systemNames].map(name=>h(SettingRow,{key:name,title:name,sub:"미지원"}))))),
      null,{"data-part":"browser-permissions"});
  }
  return { samples, screens, webPermissions, Access, Browser };
})();

const PrivacySettings = (() => {
  const samples = {
    closed:{ label:"진단 자료 접힘" },
    loading:{ label:"권한 확인 중" },
    preview:{ label:"진단 미리보기" },
    confirm:{ label:"복사 확인" },
    copied:{ label:"복사 완료" },
    failed:{ label:"복사 실패" },
    blocked:{ label:"복사 미지원" },
  };
  const h = (...args) => React.createElement(...args);
  const pick = (items,param,fallback) => Object.hasOwn(items,urlParams.get(param)) ? urlParams.get(param) : fallback;
  function Diagnostics({ web, initial="closed" }) {
    const [state,update] = React.useState(initial);
    const open = state !== "closed";
    const message = {loading:"권한 상태를 확인하고 있어요.",copied:"미리 본 진단 내용만 복사했어요.",failed:"복사하지 못했어요. 다시 시도하거나 위 내용을 직접 선택하세요.",blocked:"이 환경에서는 직접 선택해서 복사하세요."}[state];
    const locked = state === "loading" || state === "blocked";
    return h(React.Fragment,null,
      h(SettingRow,{title:"진단 자료",sub:"계정과 대화 본문을 제외해요. 자동으로 전송하지 않아요."},
        h(Button,{className:"soft","aria-expanded":open,"data-testid":"privacy-diagnostics-"+(web?"preview-":"")+"toggle",
          onClick:()=>update(open?"closed":"preview")},open?"접기":"미리보기")),
      open && h("div",{className:"row permissionPrompt","data-testid":"privacy-diagnostics-preview"},
        state!=="loading" && h("p",{className:"permissionExcerpt","data-testid":"privacy-diagnostics-json"},
          (web?"웹":"Mac")+" · 버전 0.7.14 (6)\n서버 연결됨 · 개인정보 숨김"),
        state === "confirm" ? h(React.Fragment,null,
          h("p",null,"위 내용만 클립보드에 복사할까요?"),
          h(InlineActions,{kind:"copyDiagnostics",onSecondary:()=>update("preview"),
            onPrimary:()=>update(initial==="failed"?"failed":"copied"),
            primaryId:"privacy-diagnostics-copy-confirm",secondaryId:"privacy-diagnostics-copy-cancel"})) :
          !locked && h(Button,{className:"soft","data-testid":"privacy-diagnostics-copy"+(web?"-btn":""),onClick:()=>update("confirm")},
            state==="failed"?"다시 시도":"진단 내용 복사"),
        message && h("p",{role:"status","data-testid":"privacy-diagnostics-copy-status"},message)));
  }
  function Panel({ web, values, set, go, blocked }) {
    const expanded = currentScreen === "permissions";
    const localSample = NaraComputerAccess.samples[blocked?"offline":pick(NaraComputerAccess.samples,"controlCase","local")];
    const browser = NaraComputerAccess.webPermissions[pick(NaraComputerAccess.webPermissions,"browserCase","prompt")];
    return h(React.Fragment,null,
      SettingsSection("개인정보",h(React.Fragment,null,
        h(SettingRow,{title:"익명 사용 통계",sub:"외부로 전송하지 않아요. 기록은 사용량에서 확인하세요.",onClick:()=>go("usage"),
          trigger:{"data-testid":"privacy-telemetry-status"}},h("span",{className:"rowValue"},"사용량 보기")),
        h(Diagnostics,{web,initial:pick(samples,"diagnosticCase","closed")}))),
      web ? h(NaraComputerAccess.Browser,{expanded,sample:browser}) :
        h(NaraComputerAccess.Access,{expanded,sample:localSample,values,set}),
      SettingsSection("대화 검색 범위",h(SettingRow,{title:"연결된 서버",sub:"이 서버에 저장된 대화만 검색해요.",trigger:{"data-testid":"privacy-search-scope-status"}})),
      web && SettingsSection("관련 안내",h(React.Fragment,null,
        h(SettingRow,{title:"정보와 오픈소스 고지",onClick:()=>go("about"),trigger:{"data-testid":"privacy-go-about"}}),
        h(SettingRow,{title:"안전과 장애 기록",onClick:()=>go("incident"),trigger:{"data-testid":"privacy-go-incidents"}}))));
  }
  function Server({ web, blocked, values, set }) {
    if (web) return SettingsSection("컴퓨터 제어", h(SettingRow,{title:"기기 권한",sub:"연결된 컴퓨터의 앱에서 확인하고 변경할 수 있어요."}));
    const sample = NaraComputerAccess.samples[blocked?"offline":pick(NaraComputerAccess.samples,"controlCase","local")];
    return h(NaraComputerAccess.Access,{server:true,sample,values,set});
  }
  function Cases({ platform, theme, Case }) {
    const [accessKey,selectAccess]=React.useState(0);
    const [diagKey,selectDiag]=React.useState(0);
    const [values,save]=React.useState({});
    if (platform==="ios"||platform==="android") return null;
    const mac = platform==="mac";
    const mobile = platform==="mobileWeb";
    const access=mac?NaraComputerAccess.samples:NaraComputerAccess.webPermissions;
    const accessCode=Object.keys(access)[accessKey] || Object.keys(access)[0];
    const diagCode=Object.keys(samples)[diagKey];
    const set = (k,v) => save(prev=>({...prev,[k]:v}));
    const link=(screen,props)=>NaraScreens.route(mobile?"prefs":screen,platform,{theme,...(mobile?{pref:"privacy"}:{}),...props});
    return h(React.Fragment,null,
      h("div",{className:"dsOptions"},
        h(SelectField,{label:"권한 상태",list:Object.values(access).map(t=>t.label),index:Object.keys(access).indexOf(accessCode),set:n=>{save({});selectAccess(n)}}),
        h(SelectField,{label:"진단 자료 상태",list:Object.values(samples).map(t=>t.label),index:diagKey,set:selectDiag})),
      h(Case,{title:mac?"컴퓨터 제어":"브라우저 권한",code:"device-access",full:true,
        url:mac?link("server",{controlCase:accessCode}):link("permissions",{browserCase:accessCode})},
        h("div",{className:"setcontent dsSettingsSample",key:accessCode},mac?
          h(NaraComputerAccess.Access,{server:true,values,set,sample:access[accessCode]}):h(NaraComputerAccess.Browser,{expanded:true,sample:access[accessCode]}))),
      h(Case,{title:"진단 미리보기와 복사",code:"diagnostic-preview",full:true,
        url:link("privacy",{diagnosticCase:diagCode})},
        h("div",{className:"setcontent dsSettingsSample"},h("section",null,h(Diagnostics,{key:diagCode,web:!mac,initial:diagCode})))));
  }
  return { samples, Panel, Diagnostics, Server, Cases };
})();
