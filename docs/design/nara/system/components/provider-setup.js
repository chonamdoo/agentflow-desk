const ProviderSetup=(()=>{
  const h=(...args)=>React.createElement(...args);
  const {Facts,Actions,Notice}=NaraFlows;
  const cases={};
  const add=(section,heading,items)=>{
    for(const [key,[label,help,actions,extra]] of Object.entries(items))
      cases[key]={label,section,heading,step:section==="source"||section==="trust"?637:761,help,actions,...extra};
  };
  const home=[["설정으로","index"]];
  const list=[["목록으로","hooks"]];
  const retry=[["다시 시도","index"]];
  const back=[["목록으로","switches"]];
  const confirm=[["취소","product"],["제품 스킬 대신 쓰기","replace"]];
  const note="이후 요청부터 적용해요. 이미 시작한 작업과 필수 스킬은 바뀌지 않아요.";
  const undo=[["제품으로 되돌리기","undo"]];
  add("index","실행 도구",{
    index:["실행 도구 설정","현재 프로젝트 · 고객 안내"],
    providers:["도구별 설정","이 컴퓨터에서 확인한 범위를 표시해요.",home],
    unlinked:["연결 전","아직 연결된 도구가 없어요. 연결한 뒤 기능을 확인하세요.",[["도구 확인","providers"]]],
    future:["새 도구를 확인하는 중","지원 여부를 아직 받지 못했어요. 확인되지 않은 작업은 시작하지 않아요.",[["상태 확인","providers"]]],
    readOnly:["설정 보기 전용","이 기기에서는 허용된 설정만 볼 수 있어요. 편집은 소유자 기기에서 해 주세요."],
    setupLoading:["설정 불러오기","도구가 제공하는 설정을 불러오는 중이에요."],
    setupFailed:["설정 확인 실패","현재 값을 확인할 수 없어요. 저장한 설정은 바뀌지 않았어요.",retry]
  });
  add("hook","자동 실행 규칙",{
    hooks:["네 도구의 규칙","특정 시점에 컴퓨터가 실행하는 명령이에요. 목록을 열어도 실행되지 않아요.",home],
    hookFirst:["프로젝트 규칙","이 프로젝트에서만 실행돼요.",list,{owner:0}],
    hookSecond:["기기 규칙","현재 사용자 계정의 프로젝트에 적용돼요.",list,{owner:1}],
    hookThird:["프로젝트 규칙 · 작업 완료","현재 작업을 마칠 때 적용돼요.",list,{owner:2}],
    hookFourth:["기기 규칙 · 작업 시작","이 컴퓨터에서 작업을 시작할 때 적용돼요.",list,{owner:3}],
    hookDisabled:["파일 전체 꺼짐","이 파일의 모든 자동 실행이 꺼져 있어요.",list,{owner:0}],
    hookMissing:["파일 없음","아직 규칙을 등록한 파일이 없어요.",list,{owner:2}],
    hookError:["한 파일 오류","형식을 확인할 수 없어 이 파일만 표시하지 못했어요.",[["목록으로","hooks"],["다시 읽기","hookSecond"]],{owner:1}],
    hookPlain:["빈 파일","설정 파일은 있지만 등록한 규칙은 없어요.",list,{owner:3}],
    hookEmpty:["규칙 없음","확인한 설정에 자동 실행 규칙이 없어요.",home],
    hookUnsupported:["출처 확인 불가","연결한 도구가 실행 규칙을 제공하지 않아요. 규칙이 없는지는 알 수 없어요.",list],
    hookWaiting:["확인 중","연결된 설정을 확인하고 있어요."],
    hookSimulation:["실행 대상 미리 보기","예시의 스위치는 이 화면에서만 바뀌어요. 설정 저장이나 명령 실행은 없어요.",list]
  });
  add("switch","스킬 사용",{
    switches:["도구별 스킬","같은 스킬도 끄는 범위가 다를 수 있어요.",home],
    hostOn:["앱 목록에서 사용","이 앱의 목록과 스킬 조회 도구에 보여요.",back,{rule:"host",enabled:true}],
    hostOff:["앱 목록에서 제외","이 앱의 목록과 스킬 조회 도구에서 뺐어요.",back,{rule:"host"}],
    cliOn:["명령줄 설정에서 사용","다음 대화부터 이 도구에서도 사용할 수 있어요.",back,{rule:"cli",enabled:true}],
    cliOff:["명령줄 설정에서 제외","이 도구의 사용 목록에서도 제외했어요.",back,{rule:"cli"}],
    nativeOn:["현재 프로젝트에서 사용","허용한 범위에서 사용할 수 있어요.",back,{rule:"native",enabled:true}],
    nativeOff:["현재 프로젝트에서 제외","다음 요청부터 이 프로젝트에서 제외해요.",back,{rule:"native"}],
    switchLocked:["변경 권한 없음","소유자 기기에서 바꿔 주세요.",back,{rule:"host",enabled:true,locked:true}],
    switchSaving:["저장 중","도구에서 저장한 값을 다시 읽고 있어요.",null,{rule:"cli",locked:true}],
    switchFailed:["꺼짐 저장 실패","저장하지 못해 사용 중으로 되돌렸어요.",[["취소","switches"],["다시 시도","cliOff"]],{rule:"cli",enabled:true}],
    switchUnavailable:["전환 미지원","이 버전에서는 스킬 사용을 바꿀 수 없어요. 현재 설정을 유지해요.",back]
  });
  add("trust","프로젝트 스킬",{
    untrusted:["허용 전","소유자가 확인하기 전에는 작업자가 프로젝트 스킬을 가져갈 수 없어요.",[["파일 확인","trustReview"]]],
    trustReview:["소유자 확인","이 프로젝트에서 확인한 파일 한 개만 허용할까요?",[["취소","untrusted"],["이 파일 허용","trusted"]]],
    trusted:["이 파일 허용","허용한 파일을 목록에서 찾거나 직접 요청할 수 있어요.",[["허용 철회","trustRevoked"]]],
    trustChanged:["파일 변경","허용한 뒤 파일이 바뀌었어요. 바뀐 내용을 다시 확인하세요.",[["다시 확인","trustReview"]]],
    trustExpired:["허용 정보 확인 실패","전에 읽은 허용 기록을 사용할 수 없어요.",[["다시 확인","untrusted"]]],
    trustRevoked:["허용 철회","이후 요청부터 이 파일을 제공하지 않아요.",[["다시 검토","trustReview"]]],
    trustLegacy:["이전 도구","허용 여부를 확인할 수 없어 이 프로젝트의 스킬을 제공하지 않아요.",home],
    extraProvider:["도구 추가 후 재확인","새 도구에서도 같은 허용 기준을 확인한 뒤에만 제공해요.",[["허용 확인","untrusted"]]]
  });
  const scopes={device:"이 기기",project:"고객 안내 프로젝트",self:"제품 개발 프로젝트"};
  add("source","같은 이름의 스킬",{
    product:["제품 기본값","같은 이름이 여러 곳에 있어요. 직접 바꾸기 전에는 제품 스킬을 써요."],
    ...Object.fromEntries(Object.entries(scopes).flatMap(([key,label])=>[
      [key,[label+" · 출처",key==="device"?"이 기기 전체에 적용돼요. 프로젝트에서 따로 정한 선택은 유지해요.":"현재 프로젝트에서만 사용해요. 다른 곳에서 쓸 스킬은 바뀌지 않아요.",
        [["돌아가기","product"],["선택 확인",key+"Confirm"]],{scope:key}]],
      [key+"Confirm",[label+" · 대신 쓰기",note,confirm,{scope:key}]],
      [key+"Use",[label+" · 적용됨",note,undo,{scope:key,applied:true}]]
    ])),
    undo:["제품으로 복원 확인","이 범위에서 정한 선택을 해제할까요? 직접 만든 파일은 지워지지 않아요.",[["취소","keep"],["제품으로 복원","undoDone"]]],
    undoDone:["복원 완료","다음 요청부터 원래 제품 스킬을 사용해요.",[["목록으로","product"]]],
    sourceChanged:["선택한 파일 변경","내용이 달라져 사용을 멈췄어요. 출처를 다시 확인하세요.",[["출처 확인","product"]]],
    sourceLocked:["필수 항목 보호","필수 스킬은 사용자가 만든 파일로 바꿀 수 없어요.",home],
    sourceBlocked:["출처 교체 미지원","지금은 제품에서 예약한 이름이에요. 이 파일로 바꿀 수 없어요.",home],
    sourceError:["교체 실패","저장하지 못했어요. 제품 스킬을 계속 써요.",[["취소","product"],["다시 확인","projectConfirm"]]]
  });
  add("create","새로 만들기",{
    create:["새 항목","도구에서 확인한 위치에만 만들 수 있어요.",home],
    newSkill:["새 스킬","현재 프로젝트에서 쓸 스킬을 만들어요."],
    newAgent:["새 하위 에이전트","이 프로젝트 안에서 맡길 업무를 정해요."],
    invalidName:["이름 확인","이름을 입력하세요."],
    duplicate:["같은 이름 있음","같은 위치에 이미 있어요. 다른 이름을 입력하세요."],
    noFolder:["저장 위치 확인 전","이 버전에서 실제로 읽는 위치나 형식을 확인하지 못했어요. 아직 만들 수 없어요.",[["목록으로","create"]]],
    createFailed:["만들기 실패","저장하지 못했어요. 입력한 내용을 확인하고 다시 시도해 주세요."],
    created:["파일 저장됨","파일을 저장했어요. 아직 도구에서 읽었는지 확인하지 않았어요.",[["목록으로","create"],["다시 읽기","readBack"]]],
    readBack:["목록에서 확인","도구가 돌려준 목록에서 찾았어요. 실행 여부는 작업 기록에서 확인하세요.",[["완료","create"]]],
    readUnknown:["읽기 미확인","파일을 저장했지만 도구의 목록에 없어요. 같은 파일을 다시 만들지 마세요.",[["목록으로","create"],["다시 읽기","readBack"]]]
  });
  add("file","도구 설정 파일",{
    files:["공개 설정","이 컴퓨터에서 변경할 수 있는 설정만 보여요.",home],
    unavailable:["설정 위치 미확인","연결한 도구가 설정 위치를 제공하지 않아요. 위치를 확인하기 전에는 열 수 없어요.",home],
    blocked:["비공개 항목","로그인과 계정 자료는 이곳에서 열거나 수정할 수 없어요.",[["설정 목록","files"]]],
    view:["설정 보기","직접 바꾼 값은 다음 작업부터 사용해요.",[["목록으로","files"],["수정","edit"]]],
    edit:["설정 수정","바뀐 설정을 확인하고 저장하세요."],
    fileInvalid:["형식 오류","설정 형식이 올바르지 않아요. 바꾼 내용을 다시 확인하세요."],
    fileConflict:["다른 곳에서 변경","다른 곳에서 먼저 저장했어요. 내 변경을 보관하고 최신 내용을 확인하세요."],
    fileFailed:["저장 실패","저장하지 못했어요. 작성하던 내용은 남아 있어요."],
    fileSaved:["변경 저장","저장한 값을 다시 확인했어요.",[["목록으로","files"],["설정 보기","view"]]],
    fileMissing:["설정 없음","확인한 위치에 공개 설정이 없어요.",home],
    fileOffline:["연결 끊김","기기와 연결이 끊겼어요. 마지막으로 읽은 내용만 표시해요.",[["다시 연결","view"]]]
  });
  const ruleNames=["파일 변경 전","작업을 마친 뒤","결과 제출 뒤","작업을 시작할 때"];
  const hooks=["hookFirst","hookSecond","hookThird","hookFourth"];
  const common={className:"flowLines"};
  function Rows({items,go}){
    return h(SettingGroup,null,items.map(([title,sub,next,icon])=>h(SettingRow,{
      key:next,title,sub,descriptionPolicy:"preview",art:icon!==undefined?h(ProviderLogo,{i:icon,n:18}):null,
      trigger:{"data-next":next},onClick:()=>go(next)})));
  }
  function Overview({model:{current,go}}){
    if(current==="providers")return h(Rows,{items:providerNames.map((name,i)=>[name,ruleNames[i],hooks[i],i]),go});
    if(current==="readOnly")return h(Facts,{rows:[["기기","현재 컴퓨터"],["작업 범위","고객 안내"],["권한","보기 전용"]]});
    if(current!=="index")return null;
    return h(Rows,{go,items:[
      ["연결된 도구","사용 가능한 설정","providers"],
      ["자동 실행 규칙","도구별 훅 확인","hooks"],
      ["스킬 사용","표시와 적용 범위","switches"],
      ["프로젝트 스킬","허용과 철회","untrusted"],
      ["같은 이름의 스킬","출처와 사용 범위","product"],
      ["새로 만들기","스킬 또는 하위 에이전트","create"],
      ["도구 설정 파일","공개 설정만 표시","files"]
    ]});
  }
  function Simulation(){
    const [each,toggle]=React.useState([true,true]);
    const [count,show]=React.useState(null);
    return h("section",{...common,"data-part":"hook-simulation"},
      h("h3",null,"실행 대상 미리 보기"),
      h(SettingGroup,null,["머지하기 전에 검사","끝나면 소리"].map((label,i)=>
        h(SwitchRow,{key:label,label,on:each[i],update:value=>{show(null);toggle(each.map((v,k)=>k===i?value:v))}}))),
      h(Actions,{items:[["훅 실행 예시","preview"]],go:()=>show(each.filter(Boolean).length)}),
      count!==null&&h("p",{role:"status"},"실행 예정 훅 "+count+"개"));
  }
  function HookList({model:{current,sample,go}}){
    const owner=sample.owner;
    const detail=owner!==undefined;
    const enabled=hooks.includes(current);
    return h("div",{...common,"data-testid":"hooks-list"},
      current==="hooks"&&h(Rows,{go,items:providerNames.map((name,i)=>[name,ruleNames[i]+" · "+(i%2?"이 기기":"현재 프로젝트"),hooks[i],i])}),
      current==="hookSimulation"&&h(Simulation),
      detail&&h(Facts,{rows:[["도구",providerNames[owner]],["범위",owner%2?"이 기기":"현재 프로젝트"],
        ["파일",current==="hookMissing"?"없음":(owner%2?"사용자":"프로젝트")+" 설정 파일"],
        ...(enabled||current==="hookDisabled"?[["실행 시점",ruleNames[owner]],["상태",enabled?"켜짐":"꺼짐"]]:[])]}));
  }
  function Switches({model:{current,sample,go}}){
    const {rule,enabled=false,locked}=sample;
    if(current==="switches")return h(Rows,{go,items:[
      [providerNames[2],"앱과 스킬 조회 도구","hostOn",2],
      [providerNames[3],"명령줄 도구 설정","cliOn",3],
      ["현재 프로젝트","프로젝트에서 허용한 항목","nativeOn"]
    ]});
    if(!rule)return null;
    return h("div",{...common,"data-part":"skill-visibility"},
      h(SettingGroup,null,h(SwitchRow,{label:"고객 안내 양식",sub:rule==="host"?"앱에서 표시":rule==="cli"?"도구에서 사용":"고객 안내 프로젝트",
        on:enabled,disabled:locked,"aria-busy":current==="switchSaving",update:value=>go(rule+(value?"On":"Off"))})),
      rule==="host"&&h("p",{className:"flowNote"},"이 설정은 앱의 목록과 스킬 조회만 바꿔요. 도구가 폴더에서 직접 읽는 일은 막지 못해요."),
      current!=="switchSaving"&&h(Facts,{rows:[["다음 요청",enabled?"목록에 표시":"목록에서 제외"],["적용 위치",rule==="host"?"앱과 스킬 조회":rule==="cli"?"도구 설정":"현재 프로젝트"]]}));
  }
  function Trust({model:{current}}){
    const allowed=current==="trusted";
    return h("div",{...common,"data-part":"skill-visibility"},
      current==="trustReview"&&h("div",{className:"flowReview"},h(SkillAccess.Item,{id:"local",version:"검토 중"})),
      h("h3",null,"작업자에게 보이는 범위"),
      h(Facts,{rows:[["목록",allowed?"고객 안내 양식":"표시 안 함"],["본문",allowed?"요청할 때만":"제공 안 함"],
        ["명령 추천",allowed?"/skill:brief":"표시 안 함"],["직접 입력",allowed?"허용한 출처 확인":"사용 불가"]]}));
  }
  function Source({model:{current,sample,context,go}}){
    if(current==="product")return h("div",common,
      h(SkillAccess.Item,{id:"write"}),
      h(Rows,{go,items:Object.entries(scopes).map(([key,name])=>[name,"같은 이름의 글쓰기",key])}));
    if(current==="sourceLocked")return h(SkillAccess.Item,{id:"rules"});
    if(["sourceBlocked","sourceChanged"].includes(current))return null;
    const scope=sample.scope||context.scope||"project";
    const other=scope==="device"?"personal":"ours";
    const active=sample.applied||current==="undo";
    return h("div",{...common,"data-part":"skill-source"},
      h(Facts,{rows:[["범위",scopes[scope]],["현재 출처",SkillAccess.source(active?other:"write")]]}),
      current!=="undoDone"&&h("div",{className:"flowReview"},
        h(SkillAccess.Item,{id:active?"write":other,label:active?"복원할 제품 스킬":"선택할 스킬"})),
      scope==="self"&&h("small",{className:"flowNote"},"제품 개발에 쓰는 이 저장소에만 적용해요. 배포하는 기본 스킬은 바뀌지 않아요."));
  }
  function Create({model:{current,context,go}}){
    const agent=current==="newAgent"||context.agent;
    const noun=agent?"하위 에이전트":"스킬";
    const [name,write]=React.useState(context.name??(current==="duplicate"?"고객 안내 양식":current==="createFailed"?"안내 검토":""));
    const [body,explain]=React.useState(context.body??(current==="createFailed"?"날짜와 시간을 확인해요.":""));
    const [error,notice]=React.useState("");
    const title=name.trim();
    if(current==="create")return h(Rows,{go:id=>go(id,{}),items:[["스킬","사용할 방법을 적어요.","newSkill"],["하위 에이전트","맡길 일을 정해요.","newAgent"]]});
    if(current==="noFolder")return null;
    if(["created","readBack","readUnknown"].includes(current))return h(Facts,{rows:[["종류",noun],["이름",context.name||"안내 검토"],
      ["범위","이 프로젝트"],["도구 목록",current==="readBack"?"확인함":"미확인"]]});
    const submit=key=>{
      if(key==="cancel"){go("create",{});return}
      if(!title){notice("이름을 입력하세요.");return}
      if(title==="고객 안내 양식"){notice("이미 사용 중인 이름이에요.");return}
      if(!body.trim()){notice("맡길 일을 입력하세요.");return}
      go("created",{name:title,body,agent});
    };
    return h("div",{...common,"data-part":"tool-file"},
      h(FormInput,{label:noun+" 이름",value:name,onChange:v=>{write(v);notice("")}}),
      h(FormInput,{label:"맡길 일",value:body,multiline:true,onChange:v=>{explain(v);notice("")}}),
      error&&h("p",{role:"alert","data-result":"failed"},error),
      h(Actions,{items:[["취소","cancel"],[current==="createFailed"?"다시 시도":"만들기","save"]],go:submit}));
  }
  const content='{"language":"ko"}';
  function File({model:{current,context,go}}){
    const [text,change]=React.useState(context.draft??(current==="fileInvalid"?'{"language":}':context.saved||content));
    const [bad,mark]=React.useState(false);
    if(current==="files")return h(Rows,{go,items:[["기본 설정","이 기기 · 사용자 설정","view"]]});
    if(["blocked","unavailable","fileMissing"].includes(current))return null;
    const readonly=["fileSaved","view","fileOffline"].includes(current);
    const conflict=current==="fileConflict";
    const save=key=>{
      if(key==="back"){go("view",{saved:context.saved});return}
      if(key==="review"){go("edit",{draft:text,saved:content,reviewed:true});return}
      try{
        const data=JSON.parse(text);
        if(!data||typeof data.language!=="string"||!data.language.trim()||Object.keys(data).length!==1){mark(true);return}
        go("fileSaved",{saved:text});
      }catch{mark(true)}
    };
    return h("div",{...common,"data-part":"tool-file"},
      h("small",{className:"flowNote"},"기본 설정 · 이 기기"),
      (conflict||context.reviewed)&&!readonly&&h(Facts,{rows:[["최신 내용",content]]}),
      readonly?h("div",{className:"flowCommands"},h("code",null,text)):h(React.Fragment,null,
        h(FormInput,{label:"내 변경",value:text,onChange:v=>{change(v);mark(false)},multiline:true}),
        bad&&h("p",{role:"alert","data-result":"failed"},"예시에서는 language 한 항목만 입력할 수 있어요. 입력한 형식을 확인하세요."),
        h(Actions,{items:[["취소","back"],conflict?["최신 내용 확인","review"]:[current==="fileFailed"?"다시 시도":"저장","save"]],go:save})));
  }
  const parts={index:Overview,hook:HookList,switch:Switches,trust:Trust,source:Source,create:Create,file:File};
  function View({model}){
    const {current,sample,go,context}=model;
    const scope=sample.scope||context.scope||"project";
    const next=key=>{
      if(key==="replace"||key==="keep")go(scope+"Use",{scope});
      else if(key==="undo")go("undo",{scope});
      else if(key==="product"||key==="create")go(key,{});
      else go(key);
    };
    return h("section",{className:"flowBody flowPanel","data-part":"provider-setup","data-case":current},
      h("p",{className:"flowNote",role:"status"},sample.help),
      h(parts[sample.section],{model}),
      h(Actions,{items:sample.actions,go:next}));
  }
  function Entry({legacy=false}){
    const model=NaraFlows.useCase(ProviderSetup,legacy?"hooks":"index");
    const [open,show]=React.useState(legacy);
    return h("div",{className:"flowBody flowPanel"},
      !legacy&&h(SettingRow,{title:"실행 도구 설정",sub:"자동 실행 규칙, 스킬과 설정 파일",onClick:()=>show(!open),next:false,trigger:{"aria-expanded":open}},
        h("span",{"aria-hidden":true},open?"⌃":"⌄")),
      open&&h(View,{model,key:model.current}),
      legacy&&h("details",{className:"flowDetails"},h("summary",null,"자동 실행 예시"),
        h("p",{className:"flowNote"},cases.hookSimulation.help),h(Simulation)));
  }
  return {...NaraFlows.register({screen:"providerSetup",param:"configCase",initial:"index",name:"실행 도구와 스킬",group:"설정",
    description:"도구마다 어떤 설정을 읽는지, 허용한 파일과 선택한 출처가 어느 범위에 적용되는지 확인하세요.",
    subject:"실행 도구",cases,View}),Entry};
})();
