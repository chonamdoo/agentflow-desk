const ProjectReview = (() => {
  const h=(...args)=>React.createElement(...args);
  const examples={
    closed:"프로젝트 개선 · 접힘",
    collectOff:"제안 모으기 꺼짐",captureOff:"리뷰 교훈 끔",noProposals:"제안 없음",collecting:"모으는 중",
    refreshing:"불러오는 중",loadError:"연결 실패",settingError:"설정 저장 실패",noTool:"도구 연결 필요",
    legacy:"이전 버전 요청 · 저장한 제안 유지",reviewList:"검토 전",reviewOpen:"검토 중",reviewReady:"선택 완료",
    ownProposal:"본인 제안",unknownAuthor:"작성자 확인 불가",unverified:"출처 확인 불가",missingModel:"모델 확인 불가",
    wrongPart:"부분 종류 불일치",coreDraft:"핵심 부분 · 초안 차단",unknownPart:"종류 모름 · 초안 차단",
    proposalGone:"이미 숨긴 제안",reviewSaving:"검토 저장 중",reviewFailed:"검토 저장 실패",reviewed:"검토 저장함",
    evidenceMore:"근거 추가 요청",defect:"결함으로 처리",hiddenSuggestion:"제안 숨김",copyFailed:"초안 복사 실패",
    notCoding:"일반 프로젝트 건너뜀",unclearScope:"혼합 범위 확인 불가",noGit:"저장소 없음",outside:"범위 밖",
    unknownSkip:"점검을 건너뛴 이유 미상",readOnly:"읽기 전용",archived:"보관됨",captureDisabled:"교훈 기록 사용 불가",
    lessonList:"배운 것 목록",lessonEmpty:"첫 교훈",lessonAdd:"직접 적기",lessonLimit:"300자",lessonTooLong:"301자",
    lessonForgotten:"이전에 잊은 내용",lessonSaving:"교훈 저장 중",lessonFailed:"교훈 저장 실패",lessonChanged:"기기나 프로젝트 변경",
    lessonSaved:"저장 완료",lessonForget:"잊기 확인",lessonLowerBound:"발생 횟수 일부만 확인"
  };
  const skips={
    notCoding:"일반 프로젝트라 코드 점검은 건너뛰었어요. 기록과 문서는 점검할 수 있어요.",
    unclearScope:"혼합 프로젝트의 코드 범위를 확인할 수 없어 코드 점검을 건너뛰었어요.",
    noGit:"Git 저장소를 확인할 수 없어 코드 점검은 건너뛰었어요.",
    outside:"허용된 코드 범위 밖의 변경이라 코드 점검은 건너뛰었어요.",
    unknownSkip:"지금은 코드 점검을 할 수 없어요."
  };
  const reasons={
    ownProposal:"직접 쓴 제안은 다른 사람이 검토해야 해요.",
    unknownAuthor:"누가 썼는지 몰라 검토할 수 없어요. 숨길 수는 있어요.",
    unverified:"제안의 출처를 확인할 수 없어요. 숨길 수는 있어요.",
    missingModel:"어떤 모델이 작업했는지 확인하지 못했어요. 숨길 수는 있어요.",
    wrongPart:"고른 부분이 기록과 달라요. 근거를 확인한 뒤 다시 골라 주세요.",
    coreDraft:"핵심 부분은 초안으로 인정할 수 없어요. 결함 처리, 근거 요청, 거절 중에서 골라 주세요.",
    unknownPart:"어떤 부분인지 확인되지 않아 초안으로 인정할 수 없어요.",
    proposalGone:"이미 다른 곳에서 숨긴 제안이에요.",
    reviewFailed:"저장하지 못했어요. 선택한 내용과 이유는 남아 있어요.",
    copyFailed:"복사 권한을 확인하고 다시 시도하세요."
  };
  const locked={readOnly:"보기 전용이에요.",archived:"보관한 프로젝트예요.",captureDisabled:"이 서버에서 교훈 저장을 껐어요.",captureOff:"리뷰 교훈 모으기를 켜야 적을 수 있어요."};
  const states={
    class:["고르세요","핵심 기능","나중에 지울 수 있는 보완","검사와 판정","모르겠음"],
    verdict:["고르세요","초안으로 인정","근거가 더 필요함","결함으로 처리","거절하고 숨기기"]
  };
  const template="저장하기 전에 필수 항목을 확인한다.";
  const searchPrompt="비어 있는 검색 결과에 필터 해제 방법을 함께 보여 준다.";
  const instructionText="고치기 전에 실패하는 테스트를 먼저 쓰고 확인한다.";
  function Lessons({variant,items,update,start,leave,blocked,removedItems,onlyForm=false}) {
    const [local,setLocal]=React.useState(variant==="lessonEmpty"?[]:variant==="lessonSaved"?[template]:["배포 전 검색 테스트 실행"]);
    const [localRemoved,forget]=React.useState(variant==="lessonForgotten"?[template]:[]);
    const [open,toggle]=React.useState(onlyForm||["lessonAdd","lessonLimit","lessonTooLong","lessonForgotten","lessonSaving","lessonFailed"].includes(variant));
    const [draft,write]=React.useState(variant==="lessonTooLong"?"가".repeat(301):variant==="lessonLimit"?"나".repeat(300):
      ["lessonForgotten","lessonSaving","lessonFailed"].includes(variant)?template:"");
    const [notice,tell]=React.useState(({lessonForgotten:"전에 잊은 내용이라 다시 넣지 않았어요. 다르게 적어 주세요.",lessonChanged:"다른 프로젝트로 이동했어요. 이전 프로젝트의 응답은 여기에 표시하지 않아요.",lessonFailed:"저장하지 못했어요. 입력한 내용은 남아 있어요.",lessonSaved:"배운 것을 적었어요."})[variant]||"");
    const [confirm,ask]=React.useState(variant==="lessonForget"?0:null);
    const removed=removedItems??localRemoved;
    const lines=items??local;
    const change=update??setLocal;
    const text=draft.trim();
    const count=Array.from(text).length;
    const busy=variant==="lessonSaving",long=count>300;
    const disallow=blocked||(variant!=="captureOff"&&locked[variant]);
    const close=()=>{
      write("");toggle(false);leave?.();
    };
    function save(){
      if(!text||long||disallow||busy)return;
      if(variant==="lessonFailed")return tell("저장하지 못했어요. 입력한 내용은 남아 있어요.");
      if(removed.includes(text))return tell("전에 잊은 내용이라 다시 넣지 않았어요. 다르게 적어 주세요.");
      change([text,...lines]);tell("배운 것을 적었어요.");close();
    }
    const form=open&&!disallow&&h("div",{className:"flowLines","data-testid":"self-improvement-lesson-form"},
      h(NaraControls.Label,{className:"flowField"},"배운 것",h(NaraControls.Input,{type:"text",
        "data-testid":"self-improvement-lesson-input",disabled:busy,value:draft,
        placeholder:"예) 배포는 오전에만",onChange:e=>{write(e.target.value);tell("")},"aria-invalid":long})),
      h("div",{className:"between"},long&&h("small",{role:"alert","data-testid":"self-improvement-lesson-limit-error"},"300자 이하로 적어 주세요."),
        h("small",{className:"flowNote","data-testid":"self-improvement-lesson-count"},count+" / 300")),
      h(NaraFlows.Actions,{items:[["취소","cancel",busy],[busy?"저장 중…":"저장","save",!text||long||busy,'self-improvement-lesson-save']],go:key=>key==="save"?save():close()}));
    return h("div",{className:"flowBody flowLines","data-part":"project-lessons","data-case":variant},
      !onlyForm&&h("div",{className:"between"},h("h3",null,"배운 것 "+lines.length+"개"),
        !open&&!disallow&&h(Button,{className:"textAction","data-testid":"self-improvement-lesson-add-toggle",onClick:()=>{tell("");ask(null);start?start():toggle(true)}},"배운 것 적기")),
      disallow&&h("p",{className:"flowNote","data-testid":"self-improvement-lesson-blocked"},disallow),
      form,
      notice&&h("p",{role:"status",className:"flowNote","data-testid":notice.startsWith("전에")?"self-improvement-lesson-forgotten":undefined},notice),
      !onlyForm&&!lines.length&&!open&&h("small",{className:"flowNote"},"아직 적은 내용이 없어요."),
      !onlyForm&&h("div",{className:"flowLinks"},lines.map((line,i)=>h("div",{key:i},
        h(SettingRow,{title:line,titlePolicy:"body",sub:line==="배포 전 검색 테스트 실행"?
          "리뷰에서 저장 · "+(variant==="lessonLowerBound"?"3번 이상":"3번")+" · 어제":"내가 적음 · 방금"},
          !disallow&&!open&&h(Button,{className:"textAction","aria-label":line+" 잊기",onClick:()=>ask(i)},"잊기")),
        !disallow&&confirm===i&&h("div",{className:"flowReview"},
          h("p",null,"목록에서 지우고, 같은 내용은 다시 모으지 않을까요?"),
          h(NaraFlows.Actions,{items:[["취소","keep"],["잊기","forget"]],go:key=>{
            if(key==="forget"){const forgotten=[...removed,line];forget(forgotten);change(lines.filter((_,j)=>j!==i),forgotten);tell("목록에서 지웠어요.")}
            ask(null);
          }}))))));
  }
  function Proposal({variant,onHide,blocked}){
    const instruction=variant==="instruction";
    const [line,revise]=React.useState(instruction?instructionText:searchPrompt);
    const prompt=line.trim();
    const busy=variant==="reviewSaving";
    const mark=variant==="coreDraft"?1:variant==="unknownPart"?4:instruction?3:2;
    const pending=["reviewReady","wrongPart","coreDraft","unknownPart","reviewSaving","reviewFailed"].includes(variant);
    const [editing,edit]=React.useState(pending||variant==="reviewOpen");
    const [piece,pick]=React.useState(pending?(variant==="wrongPart"?3:mark):0);
    const [verdict,decide]=React.useState(pending?1:0);
    const [reason,write]=React.useState("");
    const [record,recordDecision]=React.useState(({reviewed:1,evidenceMore:2,defect:3})[variant]||0);
    const [message,tell]=React.useState(reasons[variant]||"");
    const cannot=["ownProposal","unknownAuthor","unverified","missingModel"].includes(variant);
    const copy=async()=>{
      const result=variant==="copyFailed"?{}:await SentMessage.copy(prompt);
      tell(result.ok?"초안을 복사했어요. 저장소에 적용하지 않았어요.":reasons.copyFailed);
    };
    const save=()=>{
      if(!piece||!verdict||blocked||cannot||busy||!prompt)return;
      if(variant==="reviewFailed")return tell(reasons.reviewFailed);
      if(mark!==piece)return tell(reasons.wrongPart);
      if([4,1].includes(piece)&&verdict===1)return tell(reasons[mark===1?"coreDraft":"unknownPart"]);
      if(verdict===4){onHide("거절하고 숨겼어요.");return}
      recordDecision(verdict);tell("판단을 저장했어요. 저장소 파일은 바뀌지 않았어요.");edit(false);
    };
    function field(label,list,value,set){
      return h("div",{className:"flowField"},h("span",null,label),
        h(SelectField,{list,index:value,label,disabled:busy,set:i=>{set(i);tell("")}}));
    }
    return h("div",{className:"flowBody flowLines","data-part":"improvement-review","data-state":record?"reviewed":editing?"reviewing":"waiting"},
      h("div",{className:"flowLines"},
        h("strong",null,instruction?"테스트를 먼저 쓰게 할까요?":"검색 결과가 비었을 때 안내"),
        instruction?h(React.Fragment,null,
          h("small",{className:"flowNote"},"AGENTS.md에 넣을 제안이에요. 판단을 저장해도 파일은 바뀌지 않아요."),
          h(FormInput,{label:"추가할 지침 한 줄",multiline:true,value:line,disabled:busy||blocked,onChange:value=>{revise(value.replace(/[\r\n]+/g," "));recordDecision(0);tell("")}}),
          !prompt&&h("small",{role:"alert"},"넣을 한 줄 문구를 먼저 적어 주세요.")):
          h("span",null,prompt),
        h("small",{className:"flowNote"},record?"검토함 · "+states.verdict[record]:"검토 전")),
      h("details",{className:"flowDetails"},h("summary",null,"근거와 조건"),
        h(NaraFlows.Facts,{rows:[
          ["발생 기록",instruction?"재현 누락 2건 · 결제와 주문":"결제 검색 · 12월 16일, 주문 검색 · 12월 28일"],
          ["반복한 문제",instruction?"테스트 없이 고쳐서 두 번 되돌렸어요.":"필터를 지워야 목록이 보인다는 설명이 두 번 빠졌어요."],
          ["부분 종류",states.class[mark]],["확인한 모델",variant==="missingModel"?"확인할 수 없음":"GPT-6.3 Astra"],
          ["지울 때",instruction?"모든 변경에서 재현 검사를 확인할 때":"빈 결과 안내를 모든 검색 화면에 적용한 뒤"]]})),
      instruction&&prompt&&!blocked&&h("a",{download:"AGENTS-suggestion.md",className:"flowFile",
        href:"data:text/markdown;charset=utf-8,"+encodeURIComponent(prompt+"\n")},"초안 파일로 내보내기"),
      message&&h("p",{role:"status",className:"flowNote"},message),
      !blocked&&(editing?h("div",{className:"flowReview flowLines"},
        field("어떤 부분을 바꾸나요?",states.class,piece,pick),
        field("판단",states.verdict,verdict,decide),
        h(NaraControls.Label,{className:"flowField"},"이유 (선택)",
          h(NaraControls.Input,{type:"text",value:reason,disabled:busy,onChange:e=>write(e.target.value)})),
        h(NaraFlows.Actions,{items:[["취소","cancel",busy],[busy?"저장 중…":"판단 저장","reviewSave",!piece||!verdict||busy||!prompt]],go:key=>{
          if(key==="reviewSave")save();
          else{pick(0);decide(0);write("");tell("");edit(false)}
        }})):
        h(NaraFlows.Actions,{items:[["숨기기","hide"],["초안 복사","copy",!prompt],["검토","edit",cannot||!prompt]],go:key=>{
          if(key==="copy")return copy();
          if(key==="hide")return onHide("제안을 숨겼어요.");
          tell("");edit(true);
        }})));
  }
  function Instruction(){
    const [message,hide]=React.useState("");
    return h("div",{className:"flowBody flowPanel","data-part":"instruction-proposal"},
      h("div",{hidden:Boolean(message)},h(Proposal,{variant:"instruction",blocked:urlParams.has("readOnly"),onHide:hide})),
      message&&h(NaraFlows.Notice,{title:message,actions:[["숨기기 취소","undo"]],go:()=>hide("")}));
  }
  function Review({model}){
    const {current:variant,go}=model;
    const [opened,disclose]=React.useState(variant!=="closed");
    const [enabled,activate]=React.useState(variant!=="collectOff");
    const [capture,collect]=React.useState(variant!=="captureOff");
    const [message,tell]=React.useState("");
    const [hasProposal,show]=React.useState(!skips[variant]&&!["noProposals","noTool","hiddenSuggestion","proposalGone","collecting"].includes(variant)&&!variant.startsWith("lesson"));
    const [cycle,setCycle]=React.useState(0);
    const [collecting,wait]=React.useState(variant==="collecting");
    const timer=React.useRef(null);
    React.useEffect(()=>()=>clearTimeout(timer.current),[]);
    const blocked=["readOnly","archived"].includes(variant)||urlParams.has("readOnly");
    const busy=collecting||variant==="reviewSaving"||variant==="lessonSaving";
    const change=(set,v)=>{
      if(variant==="settingError")return tell("설정을 저장하지 못했어요. 이전 값을 유지했어요.");
      set(v);tell("이 서버의 모든 프로젝트에 적용했어요.");
    };
    const refresh=()=>{
      if(busy||blocked||!enabled||skips[variant])return;
      if(variant==="noTool")return tell("도구를 설정한 뒤 다시 시도해 주세요.");
      tell("");wait(true);
      timer.current=setTimeout(()=>{wait(false);show(true);setCycle(n=>n+1);tell("작업 기록에서 제안 한 건을 확인했어요.")},360);
    };
    const story=variant==="refreshing"?h("p",{role:"status"},"제안과 교훈을 불러오고 있어요."):
      variant==="loadError"?h(NaraFlows.Notice,{title:"제안과 교훈을 불러오지 못했어요.",tone:"warning",actions:[["다시 시도","reviewList"]],go}):
      h(React.Fragment,null,
        h(SwitchRow,{label:"제안 모으기",sub:"이 서버의 모든 프로젝트에 적용돼요.",on:enabled,disabled:busy||blocked,update:v=>change(activate,v)}),
        enabled&&h(SwitchRow,{label:"리뷰 교훈 모으기",sub:"이 서버의 모든 프로젝트에서 반복되는 규칙을 기록해요.",
          on:capture,disabled:busy||blocked||variant==="captureDisabled",update:v=>change(collect,v)}),
        message&&h("p",{role:"status",className:"flowNote"},message),
        h("div",{hidden:!enabled},h("div",{className:"flowLines"},
          h("div",{className:"between"},h("h3",null,"제안 "+(hasProposal?1:0)+"개"),
            !blocked&&!skips[variant]&&h(Button,{className:"textAction",disabled:busy,"data-testid":"self-improvement-refresh",onClick:refresh},collecting?"모으는 중…":"다시 모으기")),
          skips[variant]&&h("p",{className:"flowNote","data-testid":"self-improvement-skipped"},skips[variant]),
          variant==="noTool"&&h("div",{className:"flowReview"},h("p",null,"이 서버에 작업 기록을 읽는 도구가 없어요."),
            h("p",null,"서버에서 ",h("code",null,"af tools resolve"),"를 실행한 뒤 다시 모아 주세요.")),
          variant==="proposalGone"&&h("p",{role:"status"},reasons.proposalGone),
          hasProposal?h(Proposal,{key:cycle,variant:cycle?"reviewList":variant,onHide:note=>{show(false);tell(note)},blocked:blocked||collecting}):
          !collecting&&!skips[variant]&&variant!=="noTool"&&h("small",{className:"flowNote"},"아직 표시할 제안이 없어요."))),
        h("div",{hidden:!enabled},h(Lessons,{variant,blocked:blocked?(locked[variant]||locked.readOnly):
          !capture?locked.captureOff:variant==="captureDisabled"?locked.captureDisabled:null})));
    return h("section",{className:"flowBody flowPanel","data-part":"project-review","data-case":variant},
      h(SettingRow,{title:"프로젝트 개선",sub:"제안과 배운 것",trigger:{"aria-expanded":opened,"data-testid":"inspector-disclosure-project-improvement"},
        onClick:()=>disclose(!opened),next:false},h("span",{"aria-hidden":true},opened?"⌃":"⌄")),
      h("div",{hidden:!opened},h("div",{className:"flowLines"},story)));
  }
  return {examples,Review,Lessons,Proposal,Instruction};
})();
