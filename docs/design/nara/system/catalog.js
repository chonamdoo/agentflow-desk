const NaraCatalog = (() => {
  const h = React.createElement;
  const platforms = { web: "웹", mac: "Mac", ios: "iPhone", android: "Android", mobileWeb: "모바일 웹" };
  const platform = Object.hasOwn(platforms, urlParams.get("platform")) ? urlParams.get("platform") : "web";
  const phone = ["ios", "android", "mobileWeb"].includes(platform);
  const theme = isLightTheme ? "light" : "dark";
  const device = phone ? "phone" : platform;
  const surface = phone ? "phone " + (platform === "mobileWeb" ? "pweb" : platform) : "desktop";
  const paths = {
    basics: ["기본 규칙", "색과 글자", "색과 글자, 간격, 모서리는 모든 시안에서 같은 값을 사용해요."],
    text: ["기본 규칙", "긴 글과 버튼 크기", "제목이 길어져도 오른쪽 조작을 가리지 않아요. 문구와 너비를 바꿔 보세요."],
    sizes: ["기본 규칙", "부품별 최소·최대 크기", "한 줄 기준과 작은 창에서 접히는 방식을 함께 확인하세요. 이름을 누르면 부품을 사용한 시안이 열립니다."],
    identity: ["기본 규칙", "아이콘과 봇", "같은 봇은 목록과 대화, 설정에서 같은 얼굴로 표시해요."],
    assist: ["대화", "보조 작업과 읽기", "표시·추가 요청·전송은 서로 다른 선택이에요. 요청 횟수는 요금을 뜻하지 않아요."],
    controls: ["공통 부품", "입력과 선택", "직접 입력하거나 선택해서 상태 변화를 확인하세요."],
    actions: ["공통 부품", "글자 버튼", "보조 동작은 왼쪽에, 이어서 할 동작은 오른쪽에 둬요."],
    settings: ["화면 구성", "설정", "목록과 상세 화면에 같은 행을 사용해요. 기기별 항목과 저장 상태를 바꿔 보세요."],
    botBoard: ["화면 구성", "봇 작업 보드", "같은 작업 목록을 봇 메뉴와 작업 화면에서 확인해요. 펼침, 빈 목록과 다시 시도를 바꿔 보세요."],
    shell: ["화면 구성", "목록과 패널", "한 대화를 열고 화면 크기를 바꿔 보세요. 같은 부품의 배치만 바뀌어요."],
    leftPanel: ["화면 구성", "왼쪽 목록과 고정", "프로젝트·일반 대화의 고정과 해제는 우클릭·길게 누르기(⇧⌘P) 메뉴로 일원화하고 고정된 행에 핀을 표시해요."],
    viewerFrame: ["대화", "대화 뷰어 · A2UI", "10종 뷰어 공통 헤더·8개 표시 상태와 A2UI Express v1.0 카드 경계를 확인하세요."],
    usage: ["화면 구성", "사용량", "계정별 남은 양을 모아서 임박과 소진을 따로 알려요."],
    updates: ["화면 구성", "업데이트", "설정에서는 점 하나로 알리고, 업데이트 화면에서 앱과 명령줄 도구(CLI)를 구분해요."],
    messages: ["대화", "보낸 메시지", "보낸 시각은 복사 버튼 왼쪽에 표시해요. 복사하면 본문만 담겨요."],
    composer: ["대화", "입력창과 도구", "입력할 자리가 부족해지면 말하기, 모델 선택 순서로 ＋에 넣어요. 기기와 너비를 바꾸며 빈칸, 초안, 보내기를 확인해 보세요."],
    modelModes: ["대화", "모델별 모드", "입력창과 선택 목록이 같은 값을 표시해요. 지원 여부는 예시이며 실제로는 모델·계정·연결 환경에 따라 달라요."],
    handoff: ["대화", "모델 변경", "다른 프로바이더를 고르면 대화에서 이어받는 시점과 다음 동작을 알려요."],
    ...Object.fromEntries(Object.values(NaraFlows.entries).map(item=>[item.screen,[item.group,item.name,item.description]])),
    threadActivity: ["작업", "우측 스레드 · 예약과 에이전트", "우측 스레드 5종 조합, 10개 기능 상태, 현재 대화의 예약과 에이전트를 확인하세요."],
    orchestration: ["작업", "PM과 작업자", "승인, 담당자별 진행, 결과와 근거를 확인하세요."],
  };
  const requested = urlParams.get("part") === "improve" ? "projectProposals" : urlParams.get("part");
  const section = Object.hasOwn(paths, requested) ? requested : "basics";
  function link(part, overrides = {}) {
    const query = new URLSearchParams({ part, platform, theme, ...overrides });
    return "design-system.html?" + query;
  }
  function screen(id, extra = {}, target = platform) {
    const mobile = ["android", "ios", "mobileWeb"].includes(target);
    const view = mobile ? ({ chat:"paired", pinned:"drawerTop" }[id] ?? id) : id;
    const url = NaraScreens.route(view, target, { theme, ...extra });
    if (!url) throw new Error("지원하지 않는 시안 경로 " + target + " / " + id);
    return url;
  }
  function open(url) { parent.location.href = url; }
  const item = (label, href, props = {}) => h("a", { href, target: "_top", ...props }, label);
  function Case({ title, code, url, children, full = false, description }) {
    return h("section", { className: "dsCase" + (full ? " isFull" : ""), "data-example": code },
      h("div", { className: "dsLabel" },
        h("h3", null, title),
        url && item("시안 열기 ↗", url, { "aria-label": title + " 시안 열기" })),
      h("div", { className: "dsSample " + surface }, children),
      description && h("p", { className: "dsHint" }, description));
  }
  function Basics() {
    const palette = [["bg", "화면"],["s1","패널"],["s2","입력 배경"],["line","경계선"],["fg","본문"],["fg2","보조 문구"],["blue","동작"],["green","완료"],["amb","임박"],["red","오류"]];
    return h(React.Fragment, null,
      h(Case, { title: "의미별 색", code: "colors", full: true }, h("div", { className: "dsChips" },
        palette.map(([token, title]) => h("div", { key: token },
          h("span", { style: { background: "var(--" + token + ")" } }), h("b", null, title), h("code", null, "--" + token))))),
      h(Case, { title: "글자 단계", code: "type" }, ["캡션","보조 문구","본문","소제목","구역 제목","화면 제목"].map((text, i) =>
        h("p", { key: text, style: { fontSize: "var(--t" + (i + 1) + ")" } }, text + "  ·  Nara  " + (i+1)))),
      h(Case, { title: "간격과 모서리", code: "spacing" }, h("div", { className: "dsSpacing" }, [1,2,3,4,5,6,7,8].map(i =>
        h("div", { key: i }, h("code", null, "--s" + i + "u"),h("i", { style: { width: "var(--s" + i + "u)" } })))),
        h("div",{ className:"dsRadii" },[1,2,3,4].map(i => h("span",{ key:i,style:{borderRadius:"var(--r"+i+")"} },"r"+i)))));
  }
  function Identity() {
    const [selected, set] = React.useState(8);
    return h(React.Fragment, null,
      h(Case, { title: "봇 캐릭터 16종", code: "bot-face", full: true }, h(BotPresetPicker, { value: selected, apply: set }),
        h("p", { className: "dsHint" }, "선택한 캐릭터 · " + botPresets[selected][0])),
      h(Case, { title: "앱과 프로바이더", code: "brand" },
        h("div", { className: "dsButtonRow" }, h("img", { src: appLogoSrc, width: 30, alt: "Nara" }),
          providerNames.map((name, i) => h("span", { key: name, title: name }, h(ProviderLogo, { i }))))),
      h(Case, { title: "프로젝트의 봇", code: "pinned-faces" }, h("div", { className: "dsButtonRow" },
        defaultBots.map(([name], id) => h("div", { key: name, className: "dsFace" }, h(BotFace, { id }), name)))),
      h(Case, { title: "아이콘", code: "icons", full: true }, h("div", { className: "dsIconGrid" },
        Object.entries(NaraIcons.paths).map(([name, d]) => h("span", { key: name },
          h("svg", { width: 20, height:20, viewBox:"0 0 24 24", fill:"none", stroke:"currentColor", strokeWidth:1.6, strokeLinecap:"round",strokeLinejoin:"round" },h("path",{d})), name)))));
  }
  function Controls() {
    const [checked, check] = React.useState(true);
    const [value, set] = React.useState("");
    const [selected, choose] = React.useState(0);
    const [dialog, show] = React.useState(false);
    const options = ["일반","고정","숨김"];
    return h(React.Fragment, null,
      h(Case, { title:"동작과 상태", code:"buttons" },h("div",{className:"dsButtonRow"},
        h(Button,{onClick:()=>show(true),className:"primary"},"창 열기"),
        h(Button,{active:checked,onClick:()=>check(!checked),"aria-pressed":checked},"선택"),
        h(Button,{disabled:true},"사용 불가"),
        h(Button,{title:"검색",icon:fd,onClick:()=>show(true)})),
        dialog && h(ModalDialog,{label:"내용 확인",dismiss:()=>show(false)},h("div",{className:"dsDialog"},h("h3",null,"내용 확인"),h(Button,{onClick:()=>show(false)},"닫기")))),
      h(Case,{title:"설정 행과 스위치",code:"switch"},h(SettingRow,{title:"알림 받기"},h(ToggleSwitch,{label:"알림 받기",on:checked,update:check})),h(SettingRow,{title:"변경할 수 없음"},h(ToggleSwitch,{label:"변경할 수 없음",disabled:true,on:false}))),
      h(Case,{title:"선택과 검색",code:"selection"},h(SegmentControl,{labels:options,active:selected,set:choose}),h(SelectField,{list:options,index:selected,set:choose,label:"대화 표시"}),h(SearchInput,{value,set,hint:"대화 검색"})),
      h(Case,{title:"입력과 도움말",code:"field"},h(FormSection,{title:"작업",hint:"예시 데이터를 사용해요."},h(FormInput,{label:"제목",value,onChange:set,placeholder:"작업 제목"}),h(FormSelect,{label:"표시",value:options[selected],onChange:item=>choose(options.indexOf(item)),options}))));
  }
  function Actions() {
    const [disabled, setDisabled] = React.useState(false);
    const [notice, setNotice] = React.useState("");
    return h(React.Fragment,null,
      h("div",{className:"dsOptions"},h(ToggleSwitch,{label:"비활성 상태",on:disabled,update:setDisabled}),"비활성 상태",h("span",{role:"status"},notice)),
      Object.entries(InlineActions.cases).map(([kind, actions]) => {
        const title = actions.primary;
        return h(Case, { key:kind, title, code:kind }, h(InlineActions,{kind,value:providerModels[0][0],disabled,onPrimary:()=>setNotice(title+" 선택"),onSecondary:()=>setNotice("보조 동작 선택")}));
      }));
  }
  function Handoff() {
    const [blocked, setBlocked] = React.useState(false);
    const first = handoffModel({ i: 2, x: providerModels[2][0], badge: "AN" });
    const second = handoffModel({ i: 1, x: providerModels[1][0], badge: "CL" });
    const from = handoffModel({ i: 0, x: providerModels[0][0] });
    const to = handoffModel({ i: 2, x: providerModels[2][0], badge: "AN" });
    const chain = [first, second, from];
    return h(React.Fragment,null,
      h("div",{className:"dsOptions"},h(ToggleSwitch,{label:"연결 끊김",on:blocked,update:setBlocked}),"연결 끊김"),
      h(Case,{code:"single-done",title:"단일 인계 · 전달 완료",url:screen("modelHandoff",{handoff:"done"}),full:!phone},
        h(ModelHandoff,{from,to:handoffModel({ i: 1, x: providerModels[1][0], badge: "CL" }),state:"done",disabled:blocked})),
      Object.entries(ModelHandoff.states).map(([state,title])=>
        h(Case,{key:state,code:state,title:"다중 인계 · "+title,url:screen("modelHandoff",{handoff:state}),full:!phone},
          state==="ready" ? h("p",{className:"dsHint"},"첫 메시지 전, 같은 프로바이더·계정 안에서의 변경, 변경 취소 시 안내가 나타나지 않아요.") :
          h(ModelHandoff,{from,to,chain,state,disabled:blocked,onRestore:()=>open(screen("modelHandoff",{handoff:"ready"})),onRetry:()=>open(screen("modelHandoff",{handoff:"sending"}))}))));
  }
  function Messages() {
    return Object.entries(SentMessage.states).map(([state,title])=>h(Case,{key:state,code:state,title,url:screen("modelHandoff",{handoff:"ready"})},
      h(SentMessage,{sentAt:"13:08",text:"새로 쓴 대화도 바로 검색돼?",initial:state})));
  }
  function Usage() {
    return Object.entries(UsageStatus.samples).map(([key,sample])=>{
      const url=screen("sidebarStatus",{usageState:key,updateState:"current"});
      return h(Case,{key,code:key,title:sample.label,url},
        h("footer",null,h(UsageStatus.Entry,{remaining:sample.remaining,limit:sample.threshold,onOpen:()=>open(url),mobile:phone})),
        h("div",{className:"dsBalances"},sample.remaining.map((remaining,i)=>h("div",{key:i},i?"업무":"개인",h(UsageStatus.Balance,{remaining,limit:sample.threshold})))));
    });
  }
  function Updates() {
    return Object.entries(UpdateStatus.samples).map(([key,sample])=>{
      const url=screen("sidebarStatus",{usageState:"normal",updateState:key});
      const state=UpdateStatus.preview(sample);
      return h(Case,{key,code:key,title:sample.label,url},
        h("footer",null,h(UpdateStatus.Entry,{status:state,onOpen:()=>open(url),mobile:phone})),
        h("p",{className:"dsHint"},UpdateStatus.labels[state]||"알림 점 없음"));
    });
  }
  function Shell() {
    const [w,setWidth]=React.useState(phone?"390x844":"1440x900");
    const [width,height]=w.split("x").map(Number);
    const layouts=NaraLayout.sizesFor(platform);
    const page=screen("modelHandoff",{handoff:"pending",size:w});
    return h(React.Fragment,null,
      h("div",{className:"dsOptions"},h(SelectField,{label:"너비와 높이",list:layouts,index:layouts.indexOf(w),set:i=>setWidth(layouts[i])}),
        NaraLayout.panes(width,height).columns+"단",item("같은 시안 크게 열기 ↗",page)),
      h("div",{className:"dsFrameWrap"},h("iframe",{title:"크기에 따른 실제 시안",src:page})),
      h("div",{className:"dsOptions"},Object.entries({pinned:"고정",updateEntry:"업데이트",reconnect:"연결 끊김",todo:"할 일"}).map(([id,label])=>item(label,screen(id),{key:id}))));
  }
  function ComposerSample({code,title,width,initial="",pm=false,account=false,botReply=false}) {
    const [draft,write]=React.useState(initial);
    const [sent,deliver]=React.useState(null);
    const [replyTarget,setReplyTarget]=React.useState("모든 봇");
    const {accounts,choice}=NaraAccounts.initial();
    const entry=screen(pm?"pmWorkTasks":account?"accountBadge":botReply?"action107":"chat",pm?{pmDemo:"results"}:{});
    return h(Case,{title,code,full:true,url:entry},
      h("div",{className:"dsComposer",style:{maxInlineSize:width}},
        sent&&h(SentMessage,sent),
        h(NaraComposer,{phone,theme,draft,write,placeholder:pm?"대표 PM에게 메시지":"메시지 입력",target:pm?"대표 PM에게 메시지":undefined,
          label:"보내기",disabled:!draft.trim(),send:()=>{if(draft.trim()){deliver(SentMessage.create(draft));write("")}},
          open:id=>open(screen(id)),
          replyTarget:botReply?h(ReplyTargetPicker,{value:replyTarget,onChange:setReplyTarget}):null,
          model:h(ModelModes.Trigger,{phone,choice:account?choice:ModelModes.fixture(pm?"ultraOff":"fast"),
            library:account?[{accounts}]:undefined,bot:pm?"대표 PM":"한결",
            onOpen:()=>open(account?screen("accountBadge",{acctOpen:"1"}):screen("modelModes",{modeCase:"list"}))})})));
  }
  function Composers() {
    const presets=phone?[
      ["essential","320 · 대표 PM에게 메시지",320,"",true],
      ["withModel","390 · 계정과 모델",390,"",false,true],
      ["botReply","390 · 봇 답장 대상(＋ 바로 오른쪽 · 12px)",390,"",false,false,true],
      ["all","480 · 모든 도구",480,"회의 일정을 정리해 줘."],
      ["typing","320 · 문장 작성",320,"일정을 금요일로 바꿔 주세요.",true],
      ["long","320 · 긴 초안",320,"지난주 금요일의 회의 결과와 다음에 결정할 일을 나눠서 각 담당자와 남은 시간을 정리해 줘."]
    ]:[
      ["botReply","봇·그룹 답장 대상(＋ 바로 오른쪽 · 12px)",680,"",false,false,true],
      ["withModel","좁은 창 · 계정과 모델",400,"",false,true],
      ["manager","대표 PM에게 메시지",680,"",true],
      ["typing","문장 작성",520,"일정을 금요일로 바꿔 주세요."],
      ["long","긴 초안",480,"이번 달에 진행한 작업을 주별로 정리해 줘.\n담당자별로 논의할 항목도 표시해 줘.\n연기된 항목은 일정과 사유를 같이 적어 줘."]
    ];
    return h(React.Fragment,null,presets.map(([code,title,width,initial,pm,account,botReply])=>h(ComposerSample,{key:code,code,title,width,initial,pm,account,botReply})),
      h(Case,{title:"첨부와 말하기",code:"extraTools"},h("div",{className:"flowLines"},
        item("첨부와 제거",screen("attach")),item("녹음과 취소",screen("listen")),item("PM 작업과 결과 근거",screen("pmWorkTasks",{pmDemo:"results"})))));
  }
  function ModeExample({ code }) {
    const [, , , ,view] = ModelModes.cases[code];
    const [selection, setSelection] = React.useState(()=>ModelModes.fixture(code));
    const [applied, setApplied] = React.useState("");
    const entry=screen("modelModes",{modeCase:code});
    const title=ModelModes.title(code);
    const choose=next=>{setSelection(next);setApplied([next.x,ModelModes.summary(ModelModes.modeSet(next,code))].filter(Boolean).join(" · "))};
    const target = view==="change" && !applied ? ModelModes.fixture("ultraOff") : selection;
    return h(Case,{title,code,url:entry},
      view==="list" ? h(ModelModes.Picker,{accounts:m1(),values:{},project:0,currentModel:selection,choose})
        : view ? h(ModelModes.Editor,{key:target.x,choice:target,previous:selection,accounts:m1()[target.i],onApply:choose,sample:code})
        : h("div",{className:phone?"phonewrite dsModel":"dsModel"},h(ModelModes.Trigger,{choice:selection,phone,bot:"한결",sample:code,onOpen:()=>open(entry)})),
      h("p",{className:"dsHint",role:"status"},applied || (view ? "" : [selection.x,ModelModes.summary(ModelModes.modeSet(selection,code))].filter(Boolean).join(" · "))));
  }
  function Modes() {
    return h(React.Fragment,null,
      Object.keys(ModelModes.cases).filter(code=>!phone || !["ultraOff"].includes(code)).map(code=>h(ModeExample,{key:code,code})),
      Object.entries(NaraAccounts.cases).map(([key,{label}])=>{
        const {accounts,choice}=NaraAccounts.initial(key);
        const entry=screen("accountBadge",{acctCase:key,acctOpen:"1"});
        return h(Case,{key,code:"account-"+key,title:label,url:entry},
          h("div",{className:phone?"phonewrite dsModel":"dsModel"},
            h(NaraAccounts.Trigger,{accounts,choice,phone,onOpen:()=>open(entry)})));
      }));
  }
  function CaseSelect({id,items,value,set,label}) {
    const keys=Object.keys(items);
    const groups=NaraScreens.caseGroups(id).map(([name,codes])=>[name,codes.map(key=>keys.indexOf(key)).filter(index=>index>=0)]);
    return h("div",{className:"dsOptions"},label,h(SelectField,{
      label,list:keys.map(key=>items[key].label),index:keys.indexOf(value),set:i=>set(keys[i]),groups,
    }));
  }
  function Tasks() {
    return Object.entries(BotWorkspace.cases).map(([key,item])=>
      h(Case,{key,title:item.label,code:"board-"+key,url:screen("action484",{boardCase:key})},
        h(BotWorkspace.Board,{initial:key})));
  }
  function Activity() {
    const model=ThreadActivity.useExample("confirm");
    return h(React.Fragment,null,
      h(Case,{title:"우측 스레드 조합 5종 · 기능별 상태",code:"thread-board",full:true,url:screen("thread")},
        h(ThreadActivity.Board)),
      h(CaseSelect,{id:"threadActivity",items:ThreadActivity.cases,value:model.current,set:model.reset,label:"스레드 상태"}),
      h(Case,{title:model.sample.label,code:"activity-"+model.current,url:screen("threadActivity",{activityCase:model.current})},
        h("div",{className:"rail dsTeam"},h(ThreadActivity.Panel,{model,key:model.current}))));
  }
  function Work() {
    const model=TeamWork.useExample("mixed");
    return h(React.Fragment,null,
      h(CaseSelect,{id:"teamWork",items:TeamWork.cases,value:model.current,set:model.reset,label:"팀 작업 상태"}),
      h(Case,{title:model.sample.label,code:"team-"+model.current,url:screen("teamWork",{teamCase:model.current})},
        h("div",{className:"dsTeam"},h(TeamWork.Board,{model,key:model.current}))),
      h("div",{className:"dsList"},
      [["pmWorkTasks","계획과 승인"],["pmWorkTaskDetail","담당자의 대화"],["pmWorkTasks","결과와 근거",{pmDemo:"results"}]].map(([id,label,args])=>item(label,screen(id,args),{key:label}))));
  }
  function Flow() {
    const flow=NaraFlows.entries[section];
    const model=NaraFlows.useCase(flow,flow.initial);
    const {sample,current,go}=model;
    return h(React.Fragment,null,
      h(CaseSelect,{id:section,items:flow.cases,value:current,set:key=>go(key,{}),label:flow.name+" 상태"}),
      section==="verification"&&current==="deliveryUpdate"&&h(Button,{onClick:()=>window.dispatchEvent(new Event("nara-next-check"))},"다음 검사 상태"),
      h(Case,{title:sample.label,code:section+"-"+current,url:screen(section,{[flow.param]:current})},
        h("div",{className:"flowBody"},h(flow.View,{model,key:current}))));
  }
  function ViewerFrames() {
    return h(Case,{title:"대화 뷰어 공통 프레임 · A2UI Express v1.0",code:"viewer-frame",url:screen("rendered"),full:true},
      h(NaraViewerFrame.Showcase));
  }
  function LeftPanels() {
    const presets = [
      ["default","1 · 기본 구성","프로젝트 폴더 3개, 봇 3명, 일반 대화, 하단 사용량·설정을 기본 배치해요.",screen("chat")],
      ["first","2 · 첫 시작","프로젝트가 0개일 때 왼쪽에는 프로젝트와 ＋만 두고 가운데에 첫 프로젝트 안내를 둬요.",screen("firstProject")],
      ["badges","3 · 알림 · 배지","진행 중·읽지 않음 파란 점, 확인 3, 고정 핀 아이콘, 사용량 임박·소진, 설정 업데이트 점을 구분해요.",screen("sidebarStatus")],
      ["botMenu","4 · 봇 메뉴","개별 봇의 설정·일시정지·삭제(보관)만 제공해요. 전체 봇 멈춤(E-Stop) 진입은 두지 않아요.",screen("menuBot")],
      ["drawer","5 · 모바일 서랍","상단 헤더와 하단 사용량·설정을 고정하고 중간 목록만 스크롤해요. 길게 누르기로 고정·해제해요.",screen("drawerTop",{},"ios")],
    ];
    const [mode, setMode] = React.useState(0);
    const active = presets[mode];
    return h(React.Fragment,null,
      h("div",{className:"dsOptions"},presets.map(([key,label],idx)=>
        h(Button,{key,active:mode===idx,"aria-pressed":mode===idx,onClick:()=>setMode(idx)},label))),
      h(Case,{title:active[1],code:"left-"+active[0],url:active[3],full:true,description:active[2]},
        h("div",{className:"dsFrameWrap"},h("iframe",{title:active[1],src:active[3]}))),
      h(Case,{title:"대화 고정 일원화 규칙",code:"left-pin-rule",url:screen("menuThread")},
        h("p",{className:"dsHint"},"우측 스레드 패널의 대화 고정 토글을 제거했어요. 고정과 해제는 왼쪽 목록·모바일 서랍의 대화 항목 우클릭(모바일 길게 누르기, 단축키 ⇧⌘P) 글자 중심 메뉴로 일원화하고 고정된 대화 행에 핀 아이콘을 표시해요.")));
  }
  function Catalog() {
    const [group,title,note]=paths[section];
    const entries={basics:Basics,text:NaraSpecimens.TextExamples,assist:NaraSpecimens.Assist,sizes:NaraSpecimens.Bounds,settings:NaraSpecimens.Settings,identity:Identity,controls:Controls,actions:Actions,shell:Shell,leftPanel:LeftPanels,viewerFrame:ViewerFrames,usage:Usage,updates:Updates,messages:Messages,composer:Composers,handoff:Handoff,modelModes:Modes,botBoard:Tasks,threadActivity:Activity,orchestration:Work};
    return h("main",{className:"dsCatalog"},
      h("aside",{className:"dsNav"},
        h("div",{className:"dsBrand"},h("img",{src:appLogoSrc,width:26,alt:""}),"Nara",h("span",null,"디자인 시스템")),
        h("nav",{"aria-label":"부품 분류"},Object.keys(paths).map((key,index,keys)=>
          h(React.Fragment,{key},paths[key][0]!==paths[keys[index-1]]?.[0]&&h("b",null,paths[key][0]),
            item(paths[key][1],link(key),{"aria-current":key===section?"page":undefined})))),
        h("div",{className:"dsReturn"},item("전체 시안 ↗",screen(phone?"paired":"chat")),item("피처맵 ↗","Nara-피처맵.html?theme="+theme))),
      h("div",{className:"dsMain"},
        h("div",{className:"dsBar"},
          h("span",null,group),
          h("div",{className:"dsPlatforms"},Object.entries(platforms).map(([id,label])=>item(label,link(section,{platform:id}),{key:id,"aria-current":platform===id?"true":undefined}))),
          item(isLightTheme?"어둡게":"밝게",link(section,{theme:isLightTheme?"dark":"light"}),{className:"dsTheme"})),
        h("div",{className:"dsPage"},
          h("h1",null,title),h("p",{className:"dsIntro"},note),
          h("div",{className:"dsGrid"},h(entries[section]||Flow,{ platform, theme, Case })))));
  }
  return Catalog;
})();
ReactDOM.createRoot(document.getElementById("root")).render(e.jsx(NaraCatalog, {}));
