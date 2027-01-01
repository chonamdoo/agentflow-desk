const ProjectStudy = (() => {
  const h=(...args)=>React.createElement(...args);
  const {code,general,documents,cases}=StudyData;
  const title=(label)=>h("h3",null,label);
  const note=message=>h("p",{className:"flowNote"},message);
  const facts=rows=>h(NaraFlows.Facts,{rows});
  const actions=(go,...items)=>h(NaraFlows.Actions,{items,go});
  const disclosure=(label,children)=>h("details",{className:"flowDetails"},h("summary",null,label),children);
  const list=rows=>h("div",{className:"flowLinks"},rows);
  const row=(label,sub,choose,key=label)=>h(SettingRow,{key,title:label,sub,onClick:choose,titlePolicy:"body"});
  const notice=(label,detail,buttons,go,tone)=>h(NaraFlows.Notice,{title:label,sub:detail,actions:buttons,go,tone});
  const webOwner=()=>!urlParams.has("readOnly")&&(location.pathname.endsWith("/design-system.html")?
    (urlParams.get("platform")||"web")==="web":urlParams.has("web"));
  const viewOnly=()=>note("선택과 승인은 소유자가 연결한 웹에서 할 수 있어요.");
  const proposals=[2,4,6];
  const scopeNotes={
    missingTarget:["점검할 프로젝트를 골라 주세요.","대상을 고르기 전에는 기록을 읽지 않아요.",[["프로젝트 선택","chooseTarget"]]],
    unknownScope:["프로젝트 용도를 알 수 없어요.","설정에서 용도를 먼저 확인해 주세요."],
    mixedMissing:["코드 범위가 정해지지 않았어요.","소유자가 코드 작업을 허용할 폴더를 정한 뒤 다시 요청하세요."],
    mixedOutside:["허용한 폴더 밖의 코드는 확인하지 않았어요.","코드 범위에 포함된 검색 폴더와 문서만 볼 수 있어요."],
    gitMissing:["Git 저장소를 확인할 수 없어 코드 점검은 건너뛰었어요.","기록과 문서는 따로 확인할 수 있어요.",[["기록과 문서 보기","general"]]],
    accessDenied:["프로젝트 기록을 읽을 수 없어요.","프로젝트를 볼 수 있는지 소유자에게 확인하세요."],
    unsafe:["원본을 보호할 수 없어 시작하지 않았어요.","작업 폴더를 읽기 전용으로 열 수 있는지 확인하세요."],
    oldSkill:["고정한 버전에서는 이 점검을 지원하지 않아요.","지금 버전을 유지했어요. 소유자가 사용할 버전을 변경한 뒤 다시 요청하세요."],
    userName:["보리 · 프로젝트 개선","이름은 직접 정한 그대로예요. 12월의 도구 사용 기록을 확인했어요.",[["결과 보기","job3"]]],
    viewer:["읽기 전용이에요.","조사와 계획까지 확인할 수 있어요. 변경은 소유자가 승인해요."],
    ownerOnly:["보고서만 볼 수 있어요.","소유자만 제안을 선택하고 변경을 승인할 수 있어요."],
    availableReportOnly:["제안을 확인했어요.","연결한 서버에서는 승인 요청을 지원하지 않아요."]
  };
  const status={
    invalid:["측정 파일을 읽을 수 없어요.","측정 보고서의 형식과 필수 항목을 확인해 주세요.",[["다시 선택","structured"]]],
    plainMessage:["점검 메시지가 아니에요.","이 봇과 프로젝트에서 만든 점검 결과를 골라 주세요.",[["결과 찾기","source"]]],
    importing:["등록하고 있어요.","결과가 오기 전에는 같은 자료를 다시 보내지 않아요."],
    reportLoading:["저장한 보고서를 찾고 있어요."],
    loadFailed:["보고서를 찾을 수 없어요.","현재 프로젝트와 대화를 확인한 뒤 다시 시도하세요.",[["다시 시도","report"]]],
    saveFailed:["보고서를 저장하지 못했어요.","선택한 점검 결과는 남아 있어요.",[["다시 시도","report"]]],
    reportEmpty:["아직 불러온 보고서가 없어요.","대화에서 만든 점검 결과나 측정 파일을 고르세요.",[["결과 찾기","source"]]],
    noCandidates:["이번 점검에서 바꿀 만한 항목이 없어요.","12월 작업 기록 42건을 확인했어요."],
    reviewing:["다른 검토자가 근거를 확인하고 있어요.","제안을 작성한 대화와 별개로 원자료와 확인 방법을 읽고 있어요."],
    reviewError:["검토를 요청하지 못했어요.","저장된 제안은 그대로예요.",[["다시 시도","reviewing"]]],
    keep:["지금 방식을 유지해요.","오프라인 복구에도 이 경로가 필요했어요. 제안을 닫고 이유를 기록했어요."],
    uncertain:["확인이 더 필요해요.","외부에서 이 파일을 읽는 곳을 아직 모두 찾지 못했어요."],
    unverified:["따로 검토받지 않은 제안이에요.","검토한 사람이 제안자와 다른지 확인하지 못해 보고만 남겼어요."],
    timeout:["검토 시간이 지났어요.","확인하지 못한 항목이 있어 변경을 요청하지 않았어요."],
    missingEvidence:["검토에 필요한 자료가 없어요.","작업 기록 두 건의 원문을 확인해야 해요."],
    changed:["검토한 뒤 원본이 바뀌었어요.","새 자료를 읽고 다시 검토해야 해요."],
    unknown:["검토 결과를 확인할 수 없어요.","판단을 확인할 때까지 변경을 요청하지 않아요."],
    rankMissing:["순서를 정할 근거가 부족해요.","같은 기간에 낭비한 전체 시간을 알 수 없어 예상 효과를 비교하지 않았어요."],
    selected:["승인 요청을 만들고 있어요.","한 건만 선택했어요. 아직 작업을 시작하지 않았어요."],
    denied:["변경을 거절했어요.","승인 요청을 닫았어요. 원본은 그대로예요."],
    stale:["검토한 뒤 대상이 바뀌었어요.","변경하지 않았어요. 새 자료를 기준으로 다시 확인하세요.",[["다시 확인","source"]]],
    expired:["승인할 수 있는 시간이 지났어요.","이전 요청은 사용할 수 없어요."],
    stopped:["프로젝트가 멈춰 있어요.","승인을 처리하지 않았어요."],
    policyChanged:["허용한 범위가 바뀌었어요.","이전 승인으로 변경할 수 없어요."],
    alreadySelected:["이 보고서에서 이미 한 건을 골랐어요.","먼저 선택한 요청 한 건만 유지해요.",[["기존 요청 보기","pending"]]],
    consumed:["다른 화면에서 이미 처리했어요.","같은 요청은 한 번만 처리해요. 새 작업을 만들지 않았어요."],
    conflict:["선택을 저장하지 못했어요.","작업이 생겼는지 먼저 확인해 주세요.",[["최신 상태 보기","report"]]],
    shared:["다른 프로젝트도 쓰는 지침이에요.","이 프로젝트에만 적용할 수 있을 때까지 제안으로 남겨요."],
    submitted:["코딩 작업을 맡겼어요.","원본과 분리된 폴더에서 진행해요. 결과가 도착하면 이 대화에서 확인하세요.",[["작업 보기","working"]]],
    working:["변경 내용을 검사하고 있어요.","작업을 맡긴 기록만으로는 완료를 확인할 수 없어요."],
    codeDone:["코딩 작업이 끝났어요.","검사를 마치고 완료 기록을 확인했어요. 병합이나 배포는 따로 확인하세요.",[["전후 비교","measured"]]],
    codeFailed:["코딩 작업을 시작하지 못했어요.","원본은 바꾸지 않았어요. 작업 대상을 다시 확인하세요."],
    draft:["문서 수정 초안을 따로 보관했어요.","안내문 · 제출일 수정안 1판을 저장했어요. 원본은 그대로예요.",[["초안 보기","sendRequired"]]],
    lesson:["주의 사항을 기록했어요.","회의가 끝날 때 담당자와 기한을 확인해요. 이 프로젝트의 3번째 기록이에요."],
    instruction:["이 프로젝트의 봇 지침을 바꿨어요.","이전 2판은 보관하고 3판을 저장했어요. 다른 프로젝트에는 적용하지 않았어요."],
    sendRequired:["안내문 · 제출일 수정 초안","‘제출일은 매주 수요일입니다.’ 외부로 보내려면 대상과 내용을 다시 확인해야 해요."],
    unknownResult:["처리 결과를 확인할 수 없어요.","겹쳐 보내지 않도록 자동으로 다시 시도하지 않아요. 대상의 최신 기록을 확인하세요."],
    incomparable:["효과를 비교할 수 없어요.","첫 측정은 500건, 다음 측정은 30건이었어요. 같은 양으로 다시 재야 해요."],
    noChange:["기다린 시간이 줄지 않았어요.","같은 작업에서 16초에서 17초로 늘었어요. 변경을 유지할지 결정하기 전에 원인을 확인하세요."],
  };
  function CodeTask({model}){
    const {current,go}=model;
    const index=Number(current.replace("job",""))-1;
    const [label,summary,basis,target]=code[index];
    const blocked=index===5;
    const grouped=[0,7,8].includes(index);
    return h(React.Fragment,null,
      title(label),h("p",null,summary),
      disclosure("근거와 확인하지 못한 범위",note(basis)),
      blocked?note("조사만 마쳤어요. 삭제하거나 합치지 않았어요."):
      note(grouped?"목록 전체를 확인한 뒤 선택한 범위만 따로 승인해요.":"제안 · "+target),
      !blocked&&!grouped&&(webOwner()?actions(()=>go("proposed",{index}),["제안 보기","proposed"]):viewOnly()),
      grouped&&note("현재는 기록과 검토 결과만 보여 드려요."));
  }
  function General({model}){
    const {current,go}=model;
    const single=/^general[1-4]$/.test(current);
    const checks=single?[general[Number(current.slice(-1))-1]]:general;
    const noData=current==="generalPartial",empty=current==="generalEmpty";
    return h(React.Fragment,null,
      title("기록과 문서 점검"),
      note(model.context.mixed?"혼합 프로젝트의 문서만 확인했어요. 코드 결과는 따로 보여 드려요.":"일반 프로젝트라 코드 점검은 건너뛰었어요. 기록과 문서는 점검할 수 있어요."),
      list(checks.map(([name,found,where])=>row(name,empty?"문제 없음 · "+where:noData?"확인 못 함 · 읽을 자료가 없어요.":found+" · "+where))),
      empty?note("이번 점검에서 바꿀 만한 항목이 없어요."):noData?note("확인하지 못한 기간은 7월부터 12월까지예요."):
      current==="generalReadOnly"?note("예약 점검이라 제안만 남겼어요. 제출일을 고치기 전에는 소유자의 확인이 필요해요."):
      single?note("요청한 항목만 확인했어요. 다른 기록은 읽지 않았어요."):
      actions(go,["제안 3건 보기","generalResults"]));
  }
  function Start({model}){
    const {current,go}=model;
    if(current==="mentioned"||current==="disabled")return h("p",null,current==="mentioned"?"회의 제목은 ‘프로젝트 개선 회의’로 정리했어요.":"12월 28일 검색 기록을 열었어요.");
    if(current==="chooseTarget")return h(React.Fragment,null,title("어느 프로젝트를 점검할까요?"),
      list([row("검색 개선","코딩",()=>go("ask")),row("팀 회의","일반",()=>go("general")),row("주간 보고","혼합",()=>go("mixed"))]));
    if(current==="mixed")return h(React.Fragment,null,title("주간 보고 · 혼합 프로젝트"),
      note("문서와 코드를 나눠 읽을게요. 코드는 허용한 폴더에서만 확인해요."),
      list([row("문서","일정표와 주간 보고서",()=>go("general",{mixed:true})),row("코드","검색 폴더 안에서만",()=>go("ask",{mixed:true}))]),
      note("두 범위를 합쳐 최대 세 건을 제안해요."));
    if(current==="automatic")return h(React.Fragment,null,title("도구 대기 시간을 먼저 볼게요."),
      h("p",null,"지난 30일의 기록을 가장 많이 확인할 수 있고, 같은 파일을 반복해서 읽은 근거가 남아 있어요."),
      actions(go,["점검 결과 보기","job3"]));
    if(scopeNotes[current]){const [label,sub,buttons]=scopeNotes[current];return notice(label,sub,buttons,go)}
    return h(React.Fragment,null,title("어떤 일을 점검할까요?"),
      note(model.context.mixed?"검색 폴더 안에서 한 가지를 골라 주세요.":"검색 개선 · 한 번에 한 가지를 확인해요."),
      list(code.map(([label],i)=>row(label,undefined,()=>go("job"+(i+1))))),
      actions(go,["기록을 보고 고르기","automatic"]));
  }
  const highlights=[
    ["파일을 읽는 횟수 줄이기","12번을 한 번으로 줄일 수 있어요. 실제 단축 시간은 확인 전이에요."],
    ["반복 실수 확인 사례","비슷한 실수를 두 작업에서 다시 확인했어요."],
    ["검색 요청 합치기","1,000건당 요청 3,000번 · 청구 비용은 추정이에요."]
  ];
  const verbs=["문서 수정 초안","주의 사항 추가","봇 지침 변경"];
  function active(model){
    const direct=({draft:0,lesson:1,instruction:2,shared:2,sendRequired:0})[model.current];
    const docs=model.context.docs??(direct!==undefined);
    const index=model.context.index??(docs?direct??0:2);
    const item=(docs?documents:code)[index];
    const high=!docs&&[0,7,8,9].includes(index);
    return {docs,index,item,risk:high?"높음":docs&&index===0||!docs&&index===2?"낮음":"중간",action:docs?verbs[index]:"코딩 작업 위임"};
  }
  function Candidate({model,showApproval=false}){
    const {docs,index,item,risk,action}=active(model);
    const [label,summary,basis,target,plan,scope,undo]=item;
    return h("div",{className:"flowLines","data-part":"study-proposal","data-target":docs?"general":"coding"},
      title(target),h("p",null,plan),
      note((docs?"팀 회의 · ":"검색 개선 · ")+label),
      facts([["현재",summary],["예상 효과",docs?["날짜를 다시 묻는 일 감소","누락 줄이기","같은 요청 감소"][index]:
        index===2?"중복 읽기 11회 감소 · 대기 시간은 측정 전":"같은 조건에서 다시 확인해야 해요."],
        ["위험",risk+" · "+scope],["되돌리기",undo],...(showApproval?[["승인 범위",action+" 한 건"]]:[])]),
      disclosure("근거와 확인 범위",h(React.Fragment,null,h("p",null,basis),note(docs?"허용한 회의록과 안내문만 읽었어요.":"12월 작업 기록 · 이 프로젝트의 검색 폴더만 확인했어요."))),
      disclosure("문제 해결 정보",facts([["보고서",docs?"docs-12 · 2판":"search-12 · 2판"],["후보",String(index+1)],["출처","프로젝트 개선 · 점검 대화"]])));
  }
  function Compare({model,docs}){
    const {go}=model;
    const rows=docs?documents.map(([name,,source])=>[name,source]):highlights;
    const choose=index=>go("proceed",{...model.context,docs,index:docs?index:proposals[index]});
    return h(React.Fragment,null,
      title("바꿔 볼 만한 일 3건"),
      h("p",null,docs?"안내문의 날짜부터 맞추는 걸 권해요. 두 문서의 날짜가 다르고, 원본을 바꾸지 않고 초안부터 확인할 수 있어요.":
        "같은 파일을 반복해서 읽는 일부터 줄여 보세요. 실제로 기다린 시간을 확인했고 이전 방식으로 되돌리기 쉬워요."),
      note("세 건 모두 별도 검토를 마쳤어요. 한 건의 영향과 되돌리는 방법을 확인하세요."),
      list(rows.map(([label,sub],i)=>row((!i?"추천 · ":"")+label,sub,()=>choose(i)))),
      !webOwner()&&viewOnly());
  }
  function Source({model}){
    const {go,current}=model;
    const [value,select]=React.useState("");
    const [error,warn]=React.useState("");
    const file=current==="structured";
    return h(React.Fragment,null,title("점검 결과 등록"),
      note("검색 개선 · 이 대화에서 만든 결과와 측정 자료만 사용할 수 있어요."),
      webOwner()?h(React.Fragment,null,file?
        h("div",{className:"flowLines"},
          h(NaraControls.Label,{className:"flowFile"},"측정 파일 고르기",
            h(NaraControls.Input,{type:"file",accept:".json,application/json",onChange:async e=>{
              const item=e.target.files?.[0];if(!item)return;
              warn("");select("");
              try{
                const data=JSON.parse(await item.text());
                if(data?.schema!=="improvement-report/1"||typeof data.projectId!=="string"||!data.projectId.trim()||
                  !Number.isFinite(data.asOfMs)||![data.coverage,data.measurements,data.findings,data.gaps].every(Array.isArray))throw Error();
                select(item.name);
              }catch{warn("측정 보고서 형식과 점검 목록을 확인하세요.")}
            }})),note("형식만 확인해요. 고른 파일은 기기 밖으로 보내지 않아요."),
          value&&note(value),error&&h("p",{role:"alert"},error)):
        h("div",{className:"flowLines"},list([row("도구 대기 시간 · 12월 28일","점검 메시지 · 오후 2:11",()=>select("도구 대기 시간")),
          row("기록 보관 · 12월 16일","점검 메시지 · 오전 11:23",()=>select("기록 보관"))]),
          value&&note("선택 · "+value)),
        actions(key=>{
          if(key==="register")go(file?"importing":value==="기록 보관"?"job1":"report");
          else go(key);
        },[file?"대화에서 선택":"측정 파일",file?"source":"structured"],["등록","register",!value])):viewOnly());
  }
  function Report({model}){
    const {current,go}=model;
    if(current==="generalResults"||current==="report")return h(Compare,{model,docs:current==="generalResults"});
    if(current==="source"||current==="structured")return h(Source,{model});
    if(current==="proposed"||current==="proceed"||current==="pick"||current==="pending"){
      const pending=current==="pending",choice=current==="pick",review=current==="proposed";
      const {docs,index}=active(model);
      return h(React.Fragment,null,
        h(Candidate,{model,showApproval:choice||pending}),
        h("div",{className:"flowReview flowLines","data-part":"study-approval","data-state":current},
          h("strong",null,pending?"소유자 승인 대기":choice?"이 한 건만 요청할까요?":review?"다른 검토자가 확인해야 해요.":"독립 검토 통과"),
          note(pending?docs?"승인해도 연결한 원본 문서는 바꾸지 않아요.":"분리된 폴더에서 진행해요. 병합·배포는 포함하지 않아요.":
            choice?"대화와 확인 목록에서 같은 요청 한 건을 볼 수 있어요. 아직 작업을 시작하지 않아요.":
            review?"제안에 반대할 근거와 빠진 범위를 따로 살펴봐요.":"새 자료가 들어오면 변경 전에 다시 검토해요."),
          webOwner()?review?actions(go,["별도 검토 요청","reviewing"]):
          pending?actions(go,["거절","denied"],[docs?["초안 승인","기록 승인","지침 변경 승인"][index]:"위임 승인",docs?["draft","lesson","instruction"][index]:"submitted"]):
          choice?actions(go,["돌아가기","proceed"],["승인 요청","pending"]):actions(go,["이 제안 선택","pick"]):viewOnly()));
    }
    if(current==="measured")return h(React.Fragment,null,title("파일을 읽으며 기다린 시간"),
      facts([["변경 전","16초 · 12번 읽음"],["변경 후","6초 · 1번 읽음"],["차이","10초 단축"],["조건","같은 기기와 목록 · 각 10회 중앙값"],["확인 범위","검색 결과 500건 · 오프라인은 확인 전"]]),
      note("함께 실행한 호출은 겹친 시간을 한 번만 셌어요."));
    const [label,detail,buttons]=status[current];
    return notice(label,detail,buttons?.filter(([,next])=>webOwner()||!["structured","reviewing","source"].includes(next)),go,
      ["denied","unknownResult","stale","changed","missingEvidence","unverified","conflict","invalid","plainMessage"].includes(current)?"warning":
      ["draft","lesson","instruction","codeDone"].includes(current)?"done":"normal");
  }
  function View({model}){
    const {current,sample}=model;
    const Block=sample.section==="later"?StudyPlans.View:sample.section==="code"?CodeTask:
      sample.section==="setup"?Start:sample.section==="general"&&current!=="generalResults"?General:Report;
    return h("section",{className:"flowBody flowPanel","data-part":"project-study","data-case":current},
      h(Block,{model,editable:webOwner()}));
  }
  return NaraFlows.register({screen:"projectStudy",param:"studyCase",initial:"ask",name:"프로젝트 개선 점검",group:"작업",
    description:"공식 시안의 예시 기록이에요. 제안 한 건을 고르고, 승인하고, 결과를 확인하는 단계가 달라요. P1·P2는 검토 중인 설계예요.",
    subject:"프로젝트 개선",cases,View});
})();
