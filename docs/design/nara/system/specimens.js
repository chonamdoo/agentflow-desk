const NaraSpecimens = (() => {
  const h = React.createElement;
  const mobile = platform => ["ios", "android", "mobileWeb"].includes(platform);
  const destinations = {
    chat: ["paired"], paired: ["chat"], thread: ["mirrorThread"], noti: ["prefs", "alerts"],
    voiceSettings: ["prefs", "alerts"], conversation: ["prefs", "look"], bots: ["prefs", "bots"],
    prefs: ["conversation"], device: ["prefs","device"], look: ["prefs","look"], keys: ["prefs","keys"],
  };
  function route(screen, platform, theme, extra = {}) {
    if (platform === "mobileWeb" && ["conversation","noti","voiceSettings","look","keys","bots"].includes(screen))
      return NaraScreens.route("prefs",platform,{ theme, pref:screen === "voiceSettings" ? "voice" : screen, ...extra });
    if (screen === "conversation" && ["ios", "android"].includes(platform)) return null;
    const [alt, pref] = destinations[screen] || [];
    const direct = NaraScreens.route(screen, platform, { theme, ...extra });
    if (direct) return direct;
    if (alt) {
      const second = NaraScreens.route(alt,platform,{ theme, ...(pref ? { pref } : {}), ...extra });
      if (second) return second;
    }
    return null;
  }
  function Link({ id, platform, theme, label, extra, ...props }) {
    const href = route(id,platform,theme,extra);
    const fallback = NaraScreens.surfaces.get(id)?.available?.[0];
    if (!href && !fallback) return h("span", props, label);
    return h("a",{...props, href:href || route(id,fallback,theme,extra), target:"_top"},
      label, !href && h("small",null,NaraScreens.platforms[fallback][0]));
  }
  function LiveSwitch({ demo, label, initial, disabled }) {
    const [on,set] = React.useState(initial);
    const [w,hg] = {
      small: ["switch-min-width", "switch-min-height"],
      medium: ["control-md", "20px"],
      large: ["switch-max-width", "switch-max-height"],
    }[demo];
    return h("div",{className:"dsLiveSwitch", "data-scale": demo},
      h(ToggleSwitch,{label, on, update:set, disabled}),
      h("div",null,h("b",null,label),h("span",null,NaraPartSizes.value(w)+" × "+NaraPartSizes.value(hg))));
  }
  function Bounds({ platform, theme, Case }) {
    const [family, choose] = React.useState("controls");
    const [query, search] = React.useState("");
    const lower = query.trim().toLowerCase();
    const results = NaraPartSizes.rules.filter(([group,id,title,,,state,note]) =>
      lower ? [title,id,state,note,NaraPartSizes.families[group]].join(" ").toLowerCase().includes(lower) : family === group);
    return h(React.Fragment,null,
      h(Case,{full:true, title:"스위치의 표시 크기", code:"bounds-switch",
        url:route("prefs","android",theme,{pref:"alerts",size:"320x480"}),
        description:"그림을 눌러 상태를 바꿔 보세요. 손가락으로 누르는 영역은 iPhone 44×44px, Android와 모바일 웹 48×48px입니다."},
        h("div",{className:"dsScaleList"},
          h(LiveSwitch,{demo:"small",label:"작은 창",initial:true}),
          h(LiveSwitch,{demo:"medium",label:"일반 휴대폰",initial:true}),
          h(LiveSwitch,{demo:"large",label:"넓은 창",initial:true}))),
      h("div",{className:"dsLimits"},
        h("div",{className:"dsRuleFilters"},
          h("nav",{"aria-label":"부품 종류"},
            Object.entries(NaraPartSizes.families).map(([id,label])=>h(Button,{key:id,"aria-pressed":!lower&&family===id,onClick:()=>{search("");choose(id)}},label))),
          h(SearchInput,{value:query,set:search,hint:"부품 또는 상태 찾기"})),
        h("div",{className:"dsRuleHeader","aria-hidden":true},["부품","너비","높이","상태와 크기 규칙"].map(t=>h("b",{key:t},t))),
        results.map(([,id,name,width,height,states,note,destination])=>h("section",{className:"dsRule",key:id,"data-rule":id},
          h("h3",null,h(Link,{id:destination,platform,theme,label:name+" ↗"})),
          h("span",{"data-label":"너비"},NaraPartSizes.range(width)),
          h("span",{"data-label":"높이"},NaraPartSizes.range(height)),
          h("div",null,h("p",null,states),h("p",null,note)))),
        !results.length && h("p",{role:"status"},"맞는 부품이 없어요. 다른 이름으로 찾아보세요.")));
  }
  function Settings({ platform, theme, Case }) {
    const touch=mobile(platform);
    const [mute,setMute]=React.useState(false);
    const [all,setAll]=React.useState(true);
    const [state,setState]=React.useState("default");
    const [q,search]=React.useState("");
    const [values,save]=React.useState({});
    const set=(k,v)=>save(prev=>({...prev,[k]:v}));
    const [mode,select]=React.useState(0);
    const [preset,selectPreset]=React.useState(0);
    const names=Object.values(ConversationSettings.servers);
    const presets=Object.values(ConversationSettings.presets);
    const server=Object.keys(ConversationSettings.servers)[mode];
    const previous=Object.keys(ConversationSettings.presets)[preset];
    const sample=ConversationSettings.sample(new URLSearchParams({server,preset:previous}));
    const choices = {default:"일반",busy:"저장 중",disabled:"잠김",denied:"저장 거절"};
    const locked=state==="busy"||state==="disabled";
    const apply=setter=>value=>{if(!locked&&state!=="denied")setter(value)};
    const prefs = touch ? PreferenceHub.groups(platform==="mobileWeb" ? "web" : platform) : settingsGroups;
    const toSettings = key=>touch ? route("prefs",platform,theme,{pref:key}) :
      route(({voice:"voiceSettings",updates:"updateApp",about:"aboutVersions"})[key]||key,platform,theme);
    const links=prefs.flatMap(([group,...items])=>items.map(([id,label])=>({group,label,id}))).filter(({label,group})=>
      (label+" "+group).includes(q.trim()));
    return h(React.Fragment,null,
      h("div",{className:"dsOptions"},h(SelectField,{label:"저장 상태",list:Object.values(choices),index:Object.keys(choices).indexOf(state),set:n=>setState(Object.keys(choices)[n])})),
      h(Case,{title:"알림",code:"preference-row",url:toSettings(touch&&platform!=="mobileWeb"?"alerts":"noti")},
        h("div",{className:"setcontent dsSettingsSample"},
          h("section",null,
            h(SwitchRow,{label:"알림 잠시 끄기",on:mute,update:apply(setMute),disabled:locked}),
            h(SwitchRow,{label:"확인이 필요한 요청",on:all,update:apply(setAll),disabled:locked}),
            h(SwitchRow,{label:"대화 완료",on:!!values.complete,update:apply(v=>set("complete",v)),disabled:locked})),
          state!=="default"&&h("p",{role:"status",className:"dsHint"},
            {busy:"선택을 저장하고 있어요.",disabled:"이 기기에서는 설정을 볼 수만 있어요.",denied:"변경을 저장하지 못했어요. 이전 설정을 유지했어요."}[state]))),
      h(PrivacySettings.Cases,{platform,theme,Case}),
      h(Case,{title:"설정 목록 · "+links.length+"개",code:"preference-navigation",url:toSettings("look")},
        h(SearchInput,{value:q,set:search,hint:"설정 검색"}),
        h("div",{className:"dsSettingLinks"},links.map(({label,id,group})=>h("a",{href:toSettings(id),target:"_top",key:id},
          h("span",null,label),h("small",null,group+" ↗"))),!links.length&&h("p",{role:"status"},"일치하는 설정이 없어요."))),
      h("div",{className:"dsOptions"},
        h(SelectField,{label:"서버 연결",list:names,index:mode,set:n=>{save({});select(n)}}),
        h(SelectField,{label:"이전 설정",list:presets.map(([name])=>name),index:preset,set:n=>{save({});selectPreset(n)}})),
      h(Case,{title:"대화 · 한도에 도달했을 때",full:true,code:"conversation-policy",
        url:route("limitPolicy",touch?"web":platform,theme,{server,preset:previous}),
        description:touch?"대화 설정의 웹 기준 예시입니다. 휴대폰은 위 설정 목록에서 항목별 지원 여부를 확인하세요.":undefined},
        h("div",{className:"setcontent dsSettingsSample"},
          h(ConversationSettings.Panel,{server:sample,values,set,detail:()=>{parent.location.href=route("suggestFollowup",touch?"web":platform,theme)}}))));
  }
  function TextExamples({platform,theme,Case}) {
    const [length, change] = React.useState("long");
    const [width, resize] = React.useState("320");
    const [mute, setMute] = React.useState(false);
    const [needs, setNeeds] = React.useState(true);
    const [open, setOpen] = React.useState(false);
    const [full, setFull] = React.useState(false);
    const [status, setStatus] = React.useState("failed");
    const [choice, setChoice] = React.useState(0);
    const widthStyle = {maxWidth: "min(100%, " + (Number(width) - 32) + "px)"};
    const changeLabel = name => NaraText.example(name, length);
    const url = route("prefs","android",theme,{pref:"alerts",size:width+"x"+(width==="320"?"480":"844"),labelExample:length});
    const overview = "확인이 필요한 요청 3개와 기기 연결이 끊겼을 때 보낸 알림 2개가 있습니다. 잠금 화면에 표시할 내용과 대화별 알림을 확인해 주세요.";
    const values = ["주로 사용하는 회사 계정 · 서울 디자인 팀 · 개발 작업", "개인 계정", "회의록 정리용 보조 계정"];
    const policies = NaraText.policies;
    return h(React.Fragment,null,
      h("div",{className:"dsOptions dsWide"},
        h(SelectField,{label:"문구",list:Object.values(SettingsCases.definitions.labelExample[1]),index:Object.keys(SettingsCases.definitions.labelExample[1]).indexOf(length),set:i=>change(Object.keys(SettingsCases.definitions.labelExample[1])[i])}),
        h(SelectField,{label:"화면 너비",list:["320px","390px","480px","610px"],index:["320","390","480","610"].indexOf(width),set:i=>resize(["320","390","480","610"][i])})),
      h(Case,{title:"한 줄 제목과 고정된 조작",code:"label",url,description:policies.label[2]},
        h("div",{className:"setcontent dsSettingsSample labelSample",style:widthStyle},
          h("section",null,
            h(SwitchRow,{label:changeLabel("알림 잠시 끄기"),on:mute,update:setMute}),
            h(SwitchRow,{label:changeLabel("확인이 필요한 요청"),on:needs,update:setNeeds}),
            h(SettingRow,{title:changeLabel("기기 알림 권한"),onClick:()=>setOpen(true)})),
          open && h("p",{className:"dsFullLabel",role:"status"},changeLabel("기기 알림 권한")))),
      h(Case,{title:"제목과 상태",code:"status-list-button",url:route("action843",platform,theme),description:policies.fixed[2]},
        h("div",{className:"labelSample",style:widthStyle},
          h(StatusListButton,{prefix:"PR #482",title:"결제 응답 지연 수정 및 재시도 횟수 조정",status:status==="failed"?"실패":"확인 중",active:status==="failed",onSelect:()=>setStatus(status==="failed"?"pending":"failed")}),
          h("p",{className:"dsFullLabel"},"PR #482 · 결제 응답 지연 수정 및 재시도 횟수 조정"))),
      h(Case,{title:"목록 요약과 원문",code:"preview",description:policies.preview[2]},
        h("div",{className:"setcontent dsSettingsSample labelSample",style:widthStyle},h("section",null,
          h(SettingRow,{title:"기기에서 받은 알림",sub:overview,descriptionPolicy:full?"body":"preview",onClick:()=>setFull(!full)})))),
      h(Case,{title:"선택값과 화살표",code:"value",description:policies.value[2]},
        h("div",{className:"setcontent dsSettingsSample labelSample",style:widthStyle},
          h("section",null,h(SettingRow,{title:"기본 계정"},h(SelectField,{label:"기본 계정",list:values,index:choice,set:setChoice}))))),
      h(Case,{title:"권한과 실패 이유",code:"body",description:policies.body[2],url:route("action483",platform,theme)},
        h("div",{className:"setcontent dsSettingsSample labelSample",style:widthStyle},h("section",null,
          h(SwitchRow,{label:"페이지 조작",sub:"페이지를 조작할 때마다 확인해요.",on:false,disabled:true}),
          h(SettingRow,{title:"마이크 권한이 필요해요",sub:"기기 설정에서 마이크를 허용한 후 다시 시도해 주세요. 작성한 메시지는 그대로 남아 있어요."})))),
      h(Case,{title:"긴 버튼 두 개",code:"action",description:policies.action[2],url:route("modelHandoff",platform,theme,{handoff:"failed"})},
        h("div",{className:"labelSample",style:widthStyle},h(InlineActions,{kind:"retryWithModel",value:"이전에 선택한 보조 작업용 모델",onSecondary:()=>setStatus("pending"),onPrimary:()=>setStatus("failed")}))));
  }
  function Assist({platform,theme,Case}) {
    const target = ["mac","web","mobileWeb"].includes(platform) ? platform : "web";
    const voiceTarget = platform === "mobileWeb" ? platform : "web";
    const demo=AssistantExamples;
    const [provider,pick]=React.useState("supported");
    const [present,show]=React.useState(true);
    const [job,allow]=React.useState(true);
    const [instant,agree]=React.useState(false);
    const [status,result]=React.useState("ready");
    const [sent,send]=React.useState(false);
    const [draft,type]=React.useState("");
    const [engine,choose]=React.useState("browser");
    const [long,length]=React.useState(true);
    const [summary,excerpt]=React.useState(true);
    const [name,rename]=React.useState("");
    const [late,finish]=React.useState(false);
    const settings={ _assistantMode:provider, _showFollowups:present, _jobFollowups:job, _sendFollowups:instant, _readLength:summary?"summary":"full", _readEngine:engine };
    const [heading,note]=demo.summary(settings);
    const count=demo.counts(settings,status);
    const data=demo.payload(settings,long?demo.SAMPLE_LONG_MD:demo.SAMPLE_SHORT);
    const toggle=(text,value,update)=>h(SwitchRow,{label:text,on:value,update:v=>{update(v);send(false);type("")}});
    const follow={ assistantMode:provider, suggestions:present?"on":"off", suggestJob:job?"on":"off",suggestSend:instant?"send":"draft",suggestState:status };
    const read={ readText:long?"long":"short",readLength:settings._readLength,readEngine:engine };
    const select=(label,choices,value,update)=>h(SelectField,{list:Object.values(choices),label,index:Object.keys(choices).indexOf(value),set:i=>{update(Object.keys(choices)[i]);send(false);type("")}});
    return h(React.Fragment,null,
      h(Case,{title:"제안 표시와 보조 요청",code:"assist-jobs",url:route("suggestFollowup",target,theme,follow),description:"세 가지 모델 경로에서 표시와 추가 요청 여부를 바꿔 네 조합을 대조합니다."},
        h("div",{className:"dsOptions"},select("모델",demo.modes,provider,pick),select("결과",SettingsCases.definitions.suggestState[1],status,result)),
        h("div",{className:"dsSettingsSample setcontent"},h("section",null,
          toggle("다음 질문 제안 표시",present,show),toggle("추가 요청 허용",job,allow),toggle("제안을 누르면 바로 보내기",instant,agree),
          h(SettingRow,{title:heading,sub:note})))),
      h(Case,{title:"한 답변에서 일어난 일",code:"assist-counts",url:route("suggestFollowup",target,theme,{...follow,assistView:"chat"}),description:"시안 예시 수치입니다. 이미 받은 제안은 다시 요청하지 않아요."},
        h("div",{className:"dsSettingsSample setcontent"},h("section",null,
          [["새 보조 요청",count.requests+"건"],["받은 제안",count.suggestions+"개"],["실제 전송 예시",Number(sent)+"건"]].map(([key,n])=>h(SettingRow,{key,title:key},n)),
          present&&count.suggestions>0&&!sent?h(Button,{className:"textAction",onClick:()=>instant?send(true):type("검색 속도는 얼마나 빨라졌어?")},"검색 속도는 얼마나 빨라졌어?"):null,
          draft&&h(SettingRow,{title:"입력 초안",sub:draft}),sent&&h("p",{role:"status"},"한 번 보냈어요.")))),
      h(Case,{title:"직접 고친 제목 유지",code:"title-source",description:"사람이 수정한 뒤에 도착한 자동 제목으로 덮어쓰지 않아요."},
        h("div",{className:"dsOptions"},h(NaraControls.Input,{value:name,"aria-label":"직접 정한 제목",placeholder:"제목을 적어 보세요",onChange:ev=>rename(ev.target.value)}),
          h(Button,{onClick:()=>finish(!late)},late?"자동 제목 대기":"자동 제목 도착")),
        h("p",{role:"status",className:"dsFullLabel"},name|| (late?"검색 지연 개선":"첫 대화"))),
      h(Case,{title:"답변 한 번 읽기와 정지",code:"one-off-speech",url:route("readReply",voiceTarget,theme,{...read,assistView:"chat"}),description:"웹에서 한 번 읽을 때 자동 읽기 선택은 그대로예요. 시안에서 음성 생성과 전송은 하지 않아요."},
        h("div",{className:"dsOptions"},select("음성",SettingsCases.definitions.readEngine[1],engine,choose)),
        h("div",{className:"dsSettingsSample setcontent"},h("section",null,toggle("긴 글",long,length),toggle("요약",summary,excerpt))),
        h("div",{className:"dsList"},Object.entries(SettingsCases.definitions.speechState[1]).map(([value,label])=>
          h(Link,{key:value,id:"readReply",platform:voiceTarget,theme,label:label+" ↗",extra:{...read,assistView:"chat",speechState:value}})))),
      h(Case,{title:"연결 서버의 문장 추출",code:"speech-input",description:"긴 글을 요약할 때만 원문을 전달합니다. 앞에서 두 문장, 최대 220자를 추리고 모델은 부르지 않습니다."},
        h("p",{className:"dsPayload"},data.original||"서버로 보내지 않음")),
      h(Case,{title:"음성 합성에 쓰는 글",code:"speech-output",description:engine==="external"?"외부 음성 서비스를 선택하면 이 글을 보내요. 정지해도 이미 전달한 요청은 비용이 들 수 있어요.":"브라우저 음성으로 읽어요. 외부 합성 요청은 없어요."},
        h("p",{className:"dsPayload"},data.selected)));
  }
  return { route, Link, Bounds, Settings, TextExamples, Assist };
})();
