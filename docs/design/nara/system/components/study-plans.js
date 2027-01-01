const StudyPlans = (() => {
  const h=(...args)=>React.createElement(...args);
  const source=[
    ["검색 정렬 오류","다음 버전에 수정 반영"],
    ["저장 실패 신고","기존 신고와 같은 단계에서 재현"],
    ["오래된 도움말","새 도움말에 경로를 옮김"],
    ["옛 형식 가져오기","지원 범위 변경 · 마지막으로 확인할 항목"],
    ["같은 이름의 필터","중복 저장 방지 반영"],
    ["키보드 탐색","목록 초점 수정 반영"],
    ["설정 창 스크롤","작은 창에서 재현한 문제 해결"],
    ["계정 전환 중 오류","기존 신고로 추적 중"],
    ["누락된 날짜","날짜를 다시 표시하도록 수정"],
    ["접근성 이름","읽기용 이름 추가"],
    ["가로 화면 포커스","화면 회전 뒤 복원"],
    ["느린 검색","목록 계산 시간 단축"],
    ["예전 단축키","기본 단축키 변경"],
    ["공백 처리","등록할 때 빈 이름 차단"],
    ["검색 기록","다시 연결한 뒤 보존"],
    ["오래된 명칭","새 용어로 교체"],
    ["안내문 링크","새 도움말 주소 반영"],
    ["다크 테마 글자","대비 수정 반영"],
    ["긴 파일 이름","전체 이름 접근 경로 추가"],
    ["필터 적용 범위","선택한 폴더에만 적용"],
    ["기기 연결 재시도","중복 요청 방지 반영"],
    ["이미지 확대","기존 제안과 동일"],
    ["취소 뒤 입력","초안 복원 반영"],
    ["작업 결과 열기","저장한 위치에서 접근 가능"]
  ];
  const held={
    quota:["주간 잔량이 부족해요.","5시간 한도에는 60%, 주간 한도에는 30%가 남았어요. 내 작업에 30%를 남기려면 지금은 시작할 수 없어요."],
    reserveAll:["내 작업에 100%를 남겨요.","구독을 쓰는 예약을 보류해요. 구독을 쓰지 않는 기록 확인은 계속할 수 있어요."],
    quotaMissing:["사용량을 다시 확인해야 해요.","초기화 시각이나 남은 양이 확인될 때까지 구독을 쓰지 않아요."],
    busy:["직접 시작한 작업이 끝나길 기다려요.","지금 조사하던 위치를 남겼어요. 같은 프로젝트에서 새 조사를 겹쳐 시작하지 않아요."],
    idleOnce:["한 번 더 확인할게요.","전체 범위를 읽고 새 제안을 찾지 못한 첫 회예요. 이번 조사의 다음 확인은 오늘 오후 4시예요."],
    idleTwice:["두 번 연속 새 제안이 없어 조사를 마쳤어요.","이 조사만 종료했어요. 정기 점검은 유지해요."],
    paused:["다음 조사를 중지했어요.","이미 시작한 코드 작업은 작업 화면에서 따로 멈출 수 있어요."],
    batchMissing:["목록 일부를 읽지 못했어요.","전체 목록을 확인할 때까지 닫기를 요청할 수 없어요."],
    batchChanged:["승인 후 활동이 생겼어요.","관리자가 새 의견을 남겨 처리를 멈췄어요. 남은 전체 목록을 다시 확인하세요."],
    partial:["24건 중 8건을 닫았어요.","한 건의 결과를 확인할 수 없어 남은 15건을 멈췄어요. 자동으로 다시 보내지 않아요."],
    batchDenied:["닫기를 취소했어요.","어떤 항목도 닫지 않았어요. 댓글도 보내지 않았어요."],
    baselinePassed:["이전 버전에서 문제를 재현하지 못했어요.","개선으로 기록하지 않아요. 다른 조건에서 생기는지 먼저 확인하세요."],
    afterEdit:["새 버전의 사례를 저장했어요.","이전 점수는 가져오지 않았어요. 같은 입력으로 기존 버전부터 다시 확인하세요."],
    regression:["다른 사례에서 문제가 생겼어요.","긴 이름은 찾았지만 빈 폴더에서는 검색이 멈췄어요. 개선으로 기록하지 않았어요."]
  };
  function Schedule({model,editable}){
    const [weekly,setWeekly]=React.useState(false);
    const [reserve,setReserve]=React.useState("30");
    const [checks,check]=React.useState([2]);
    const valid=/^(?:100|[1-9]?\d)$/.test(reserve);
    const show=()=>model.go(Number(reserve)===100&&weekly?"reserveAll":"scheduled",{weekly,reserve,checks});
    return h(React.Fragment,null,
      h("h3",null,"점검할 일"),
      h("fieldset",{className:"flowOptions studyChoices"},
        StudyData.code.map(([title],index)=>h(NaraControls.Label,{key:title,className:"flowOption"},
          h(NaraControls.Input,{type:"checkbox",checked:checks.includes(index),disabled:!editable,
            onChange:ev=>check(ev.target.checked?[...checks,index]:checks.filter(id=>id!==index))}),title))),
      h(SwitchRow,{label:"매주 월요일 오전 9시",sub:weekly?"서울 · 다음 점검 1월 4일 오전 9시":"예약 끔 · 지금 한 번",on:weekly,disabled:!editable,update:setWeekly}),
      h("div",{className:"flowField"},h("strong",null,"변경할 때마다 내게 확인"),
        h(NaraControls.Label,{className:"flowCount"},"내 작업에 남길 구독량 (%)",
          h(NaraControls.Input,{type:"text",inputMode:"numeric",className:"studyReserve",value:reserve,disabled:!editable,
            "aria-invalid":!valid,onChange:e=>setReserve(e.target.value)})),
        !valid&&h("p",{role:"alert"},"0부터 100까지 정수로 적어 주세요.")),
      editable&&h(NaraFlows.Actions,{items:[["미리 보기","preview",!valid||!checks.length]],go:show}));
  }
  function Batch({model,editable}){
    const [open,show]=React.useState(false);
    const [consent,agree]=React.useState(false);
    const [sent,submit]=React.useState(false);
    return h(React.Fragment,null,
      h("h3",null,"닫을 후보 24건"),
      h("p",null,"열린 42건을 모두 확인했어요. 최근 관리자가 활동한 6건과 계속 필요한 12건은 제외했어요."),
      h("p",{className:"flowNote"},"가장 판단하기 어려운 항목도 아래 20건에 포함했어요. 댓글은 초안이며 전송하지 않아요."),
      h("div",{className:"flowLinks","data-part":"batch-targets"},source.slice(0,open?24:20).map(([label,why],i)=>
        h(SettingRow,{key:label,title:(i<18?"이슈 ":"PR ")+(211+i)+" · "+label,sub:why,titlePolicy:"body"}))),
      !open&&h(NaraFlows.Actions,{items:[["나머지 4건 보기","all"]],go:()=>show(true)}),
      h("details",{className:"flowDetails"},h("summary",null,"댓글 초안 3개"),
        source.slice(0,3).map(([label,why])=>h("p",{key:label},label+" · "+why+" 여부를 자동으로 확인했어요. 잘못 판단했다면 다시 열겠습니다."))),
      sent?h("p",{role:"status"},"확인한 24건의 닫기 요청을 보냈어요. 실행 직전에 새 활동을 다시 확인해요."):
        editable&&h(React.Fragment,null,
          h(NaraControls.Label,{className:"flowOption"},h(NaraControls.Input,{type:"checkbox",checked:consent,disabled:!open,onChange:e=>agree(e.target.checked)}),"전체 24건과 사유를 확인했어요"),
          h(NaraFlows.Actions,{items:[["취소","batchDenied"],["24건 닫기 승인","send",!consent]],go:key=>key==="send"?submit(true):model.go(key)})));
  }
  function Evaluation({model,editable}){
    const [input,write]=React.useState("이름이 긴 파일을 검색해요.");
    const [target,set]=React.useState("전체 이름을 확인하고 해당 파일을 열 수 있어요.");
    return h(React.Fragment,null,
      h("h3",null,"같은 실수를 확인할 예시"),
      h("p",null,"검색 기록 · 12월 12일과 28일의 서로 다른 작업에서 재현했어요."),
      h(NaraControls.Label,{className:"flowField"},"입력",h(NaraControls.Input,{type:"text",value:input,readOnly:!editable,onChange:e=>write(e.target.value)})),
      h(NaraControls.Label,{className:"flowField"},"기대하는 동작",h(NaraControls.Input,{type:"text",value:target,readOnly:!editable,onChange:e=>set(e.target.value)})),
      h("p",{className:"flowNote"},"검사 · 파일 이름과 대상 일치. 저장해도 지침을 자동으로 바꾸지 않아요."),
      editable&&h(NaraFlows.Actions,{items:[["새 버전 저장","afterEdit",!input.trim()||!target.trim()]],go:model.go}));
  }
  function View({model,editable}){
    const {current,context,go}=model;
    if(current==="scheduled"){
      const {weekly=true,reserve=30,checks=[2]}=context;
      return h(React.Fragment,null,h("h3",null,"실행 전 미리 보기"),
        h(NaraFlows.Facts,{rows:[["항목",checks.map(index=>StudyData.code[index][0]).join(", ")],
          ["시각",weekly?"1월 4일 월요일 오전 9시 · 서울":"지금 한 번"],["남길 양",reserve+"%"],["변경 승인","매번 확인"]]}),
        h("p",{className:"flowNote"},"점검을 시작하거나 예약하지 않았어요."));
    }
    if(current==="resume")return h(NaraFlows.Notice,{title:"도구 대기 시간 확인 중",
      sub:"전체 14곳 중 8곳을 확인했어요. 오후 4시에 같은 대화에서 이어 볼게요.",actions:editable?[["이어 보기 중지","paused"]]:[],go});
    const Item={plan:Schedule,batch:Batch,evaluate:Evaluation}[current];
    if(Item)return h(Item,{model,editable});
    const [label,detail]=held[current];
    return h(NaraFlows.Notice,{title:label,sub:detail});
  }
  return {View};
})();
