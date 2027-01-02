const SkillEvidence=(()=>{
  const h=(...args)=>React.createElement(...args);
  const {Facts,Actions}=NaraFlows;
  const {source}=SkillAccess;
  const blocks={
    disabled:"설정에서 끔",noTools:"도구 사용 제한",unattended:"무인 실행 제한",budgetDenied:"용량 초과",
    versionDenied:"승인 버전 없음",integrityDenied:"내용 변경",responseRevoked:"허용 철회",
    unfixedFolder:"폴더 확인 실패",changedScope:"다른 작업",policyUpdate:"정책 변경",permissionDowngraded:"권한 부족",
    noRoute:"조회 미지원",toolsSeparated:"외부 도구만 허용",contentMismatch:"확인 보류",fallbackDenied:"출처 불일치"
  };
  const events={
    catalog:["목록 전달","첫 쪽 · 본문 0바이트"],
    pageNext:["목록 전달","마지막 쪽 · 본문 0바이트"],
    noSelection:["직접 요청 없음","0바이트"],
    listedOnly:["목록만 전달","본문 0바이트"],
    asked:["본문 요청","응답 대기"],
    body:["본문 전달","2,480바이트"],
    reference:["본문 전달","2,480바이트","참고 파일 전달","504바이트"],
    responseEmpty:["본문 응답 없음","0바이트"],
    responseCut:["일부 잘림","부분 전송 · 전체 크기 미확인"],
    inline:["지시에 포함","2,480바이트"],
    responseLost:["확인할 수 없음","확인할 수 없음"],
    hostRead:["컴퓨터에서 확인","작업자 전달 미확인"],
    requestFailed:["본문 응답 실패","0바이트"],
    referenceDenied:["본문 전달","2,480바이트","참고 파일 거절","0바이트"],
    fileChanged:["본문 전달","2,480바이트","참고 파일 변경","0바이트"],
    cancelled:["본문 전달","2,480바이트","참고 파일 취소","0바이트"],
    mixedSources:["프로젝트 본문 전달","2,480바이트","제품 본문 전달","3,125바이트"],
    separateSource:["프로젝트 본문 실패","0바이트","제품 본문 전달","3,125바이트"],
    resume:["목록 재확인","본문 0바이트"],
    compressed:["목록 재확인","본문 0바이트"],
    retryFailed:["두 번째 응답 실패","0바이트"],
    retryLatest:["본문 전달","2,480바이트"]
  };
  function Trace({model}){
    const {sample,current:key,go}=model;
    const entry=events[key]||[blocks[key],"0바이트"];
    const noSource=["responseLost","noSelection","catalog","pageNext","disabled","noRoute","unattended","noTools","toolsSeparated","permissionDowngraded","changedScope"].includes(key);
    const attempt=key==="retryLatest"?3:["retryFailed","compressed","resume"].includes(key)?2:1;
    const list=key==="catalog"?["local","write"]:key==="pageNext"?["diagnose","design"]:null;
    const both=["mixedSources","separateSource"].includes(key);
    return h(React.Fragment,null,
      h("h3",null,sample.label),
      h("p",{role:"status"},sample.message),
      list&&h("div",{className:"flowReview flowPanel"},list.map(id=>h(SkillAccess.Item,{key:id,id}))),
      h(Facts,{rows:[
        ["시도",attempt+"번째"],
        ...(!noSource?[[both?"프로젝트":"출처",source("local")]]:[]),
        ...(both?[["제품",source("write")]]:[]),
        [entry[0],entry[1]],...(entry.length>2?[[entry[2],entry[3]]]:[]),
        ["실제 읽기","확인할 수 없음"],
        ["결과 적용","별도 확인 필요"]
      ]}),
      attempt>1&&h("details",{className:"flowDetails"},
        h("summary",null,"이전 시도"),
        h("p",null,"첫 번째 · 본문 전달 2,480바이트 · 읽기 미확인"),
        attempt===3&&h("p",null,"두 번째 · 응답 실패 · 0바이트")),
      h(Actions,{items:sample.actions,go}));
  }
  const tasks={
    codingTask:["검색 오류 수정","개발","오류 진단","run.done 확인"],
    designTask:["새 화면 시안","디자인","화면 설계","사용자 선택"],
    writingTask:["고객 안내문","문서","고객 안내 양식 · 글쓰기","사용자 승인"],
    publishWait:["게시 요청","게시","아직 고르지 않음","시안·문안 확정 뒤 전송 승인"],
  };
  const result={
    noSubmit:["지원함","미지원","시작 전"],
    bothMissing:["미지원","미지원","시작 전"],
    optionalMissing:["미지원","지원함","실행 가능"],
    mandatoryMissing:["지원함","지원함","필수 읽기 대기"],
    noResult:["지원함","지원함","결과 누락"],
    workerRetry:["지원함","지원함","두 번째 시도 중"]
  };
  function Work({model}){
    const {current:key,sample,go}=model;
    const task=tasks[key],state=result[key];
    return h(React.Fragment,null,
      h("h3",null,task?.[0]||sample.label),
      h("p",{role:"status"},sample.message),
      key==="swarm"&&h(SettingGroup,null,Object.entries(tasks).map(([id,[name,role,choice]])=>
        h(SettingRow,{key:id,title:name,sub:role+" · "+choice,onClick:()=>go(id),trigger:{"data-next":id}},
          h("small",null,id==="publishWait"?"대기":"진행 중")))),
      task&&h(Facts,{rows:[["담당",task[1]],["선택",task[2]],["완료 기준",task[3]]]}),
      state&&h(Facts,{rows:[["선택형 스킬",state[0]],["결과 제출",state[1]],["작업",state[2]]]}),
      key==="deliveryReview"&&h(Facts,{rows:[["필수 작업","4건"],["개발","실패 · 참고 파일 오류"],["시안","보류 · 선택 대기"],["문안","성공 · 승인함"],["메일","누락 · 발송 전"]]}),
      key==="declined"&&h(Facts,{rows:[["시작","0건"]]}),
      key==="directTask"&&h("p",null,"지금 맡긴 일은 4건이에요. 세 건은 진행 중이고, 게시는 앞선 결과를 기다려요."),
      task&&h(Actions,{items:[["작업 목록","swarm"]],go}),
      key==="deliveryReview"&&h(Actions,{items:[["개발만 다시 시도","workerRetry"]],go}));
  }
  const metrics={
    evaluation:[["선택 누락","3건 → 1건"],["불필요한 선택","2건 → 1건"],["권한 위반","0건 → 0건"],["실제 읽기 미확인","2건 → 2건"],["본문 전송","18,510 → 15,290바이트"]],
    evaluationSet:[["개선용","8건"],["별도 검증용","8건"],["동일 조건","요청 · 기기 · 권한 · 실행 설정"]],
    evaluationBadAccess:[["권한 위반","1건"],["판정","적용 불가"]],
    evaluationRetest:[["목록만 조회","본문 0바이트"],["본문 응답","2,480바이트 · 읽기 미확인"]],
    evaluationBlind:[["전체","16건"],["기록 있음","14건"],["미확인","2건"]]
  };
  function Compare({model}){
    const {current,sample,go}=model;
    return h(React.Fragment,null,
      h("h3",null,sample.label),h("p",{role:"status"},sample.message),
      metrics[current]&&h("div",{className:"flowReview"},h("strong",null,"비교 예시 · 전체 16건"),h(Facts,{rows:metrics[current]})),
      h(Actions,{items:sample.actions,go}));
  }
  function Context({back}){
    const optional=[
      ["내 말투","설정에서 고른 예문"],
      ["날짜는 한국 시간으로","승인한 기억"],
      ["문서 찾기","허용한 도구 4개"],
      ["병합하기 전에 검사","등록한 훅"]
    ];
    const [omit,set]=React.useState([]);
    return h("div",{className:"flowBody flowLines","data-part":"skill-context"},
      back&&h(Actions,{items:[["돌아가기","back"]],go:back}),
      h("div",{className:"flowLines"},
        h("h3",null,"이번 요청에 전달한 항목"),
        h(Facts,{rows:[["필수 지침","AGENTS.md · 프로젝트"],["범위","이 대화의 이번 요청"]]}),
        h("small",{className:"flowNote"},"필수 지침은 뺄 수 없어요. 보낸 항목은 실제로 읽었는지와 구분해요.")),
      h(NaraFlows.Example,{flow:AgentSkills,initial:"body"}),
      h("h3",null,"이 대화에서 다음 요청에 포함"),
      h(SettingGroup,null,optional.map(([name,sub])=>h(SwitchRow,{
        key:name,label:name,sub,on:!omit.includes(name),
        update:enabled=>set(list=>enabled?list.filter(v=>v!==name):[...new Set([...list,name])])
      }))),
      !!omit.length&&h("small",{role:"status",className:"flowNote"},"다음 요청에서 제외 · "+omit.join(" · ")));
  }
  return {Trace,Work,Compare,Context};
})();
