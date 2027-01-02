const BotLoop = (() => {
  const h=(...args)=>React.createElement(...args);
  const survey="지난달 고객 의견에서 검색이 불편하다는 내용을 찾아 요약해 줘.";
  const watch="검색 검사에 새 문제가 생기면 확인하고 알려 줘.";
  const draft="고객 의견을 바탕으로 검색 안내문 초안을 만들어 줘.";
  const send="확정한 안내를 고객지원팀에 한 번 보내 줘.";
  const dev="검색 필터가 사라지는 문제를 고치고 확인해 줘.";
  const evidence=[["자료","12월 고객 의견 · 이름을 가린 38건"],["분류","필터 초기화 8건 · 검색 속도 4건"],["확인 시각","오후 1:10"]];
  const letter="다음 검색에도 같은 조건을 쓰려면 필터에서 ‘조건 저장’을 켜세요. 저장한 조건은 언제든 지울 수 있어요.";
  const mail={account:"안내팀 · news@example.com",recipients:"고객지원팀 · help@example.com",subject:"검색 조건 저장 안내",body:letter};
  const note=(label,title,message,props={})=>({label,title,message,...props});
  const review=(label,title,message,props)=>note(label,title,message,{phase:"needs",...props});
  const closed=(label,title,message,props)=>note(label,title,message,{phase:"paused",...props});
  const observed=(label,title,message,props)=>note(label,title,message,{phase:"result",...props});
  const api=(label,title,message,rows)=>closed("직접 API · "+label,title,message,{traces:rows});
  const keepFirst=[["이미 확인한 자료","가린 고객 의견 24건"],["남은 자료","14건 · 본문 미확인"]];
  const notice=[["사건","검색 필터 검사 실패"],["프로젝트","검색 화면"],["발생 시각","오후 1:06"]];
  const changes=[["변경","검색 화면에서 저장한 필터 유지"],["검사","조건 저장 · 재검색 · 저장 해제"]];
  const source=key=>[["읽은 문서","12월 고객 의견 · 3판"],["초안","검색 안내 · "+key+"판"],["원본","변경하지 않음"]];
  const cases={
    inspect:note("목표 접수 · 읽기","지난달 의견을 확인하고 있어요","이름을 가린 자료만 읽어요.",{traces:[["기간","12월 1일~31일"],["범위","검색 프로젝트 안의 고객 의견"]],action:"stop"}),
    chooseScope:review("요청 범위 확인","어느 기간을 살펴볼까요?","12월과 이번 달 자료가 있어요.",{request:"검색 관련 의견을 요약해 줘.",action:"period"}),
    month:observed("기간 선택 · 이번 달","오늘까지 검색 의견은 2건이에요","두 건 모두 검색 결과가 늦게 나온다는 내용이에요.",{request:"이번 달 검색 관련 의견을 요약해 줘.",traces:[["기간","1월 1일"],["읽은 자료","가린 의견 7건"]]}),
    answer:observed("대화로 답변","검색이 불편하다는 의견은 12건이에요","필터가 초기화된다는 의견이 8건, 결과가 늦다는 의견이 4건이에요.",{traces:evidence}),
    evidence:note("행동 뒤 새 근거","38건 중 24건을 확인했어요","기간이 다른 자료 14건은 날짜를 다시 대조하고 있어요.",{traces:keepFirst,action:"stop"}),
    mismatch:review("상충하는 근거","두 자료의 기간이 달라요","합계가 맞지 않아 아직 합치지 않았어요.",{traces:[["요약표","11월과 12월 · 44건"],["원문","12월 · 38건"]],action:"source"}),
    partial:review("일부만 확인","24건만 확인했어요","14건은 읽을 수 없어 전체 의견 수를 확정하지 않았어요.",{traces:keepFirst,action:"partial"}),
    partAnswer:observed("확인한 범위만 답변","확인한 24건 중 8건이 검색 관련 의견이에요","필터 6건, 속도 2건이에요. 읽지 못한 14건은 제외했어요.",{traces:keepFirst}),
    unavailable:closed("읽기 권한 없음","자료를 열 수 없어요","고객 의견을 읽을 권한이 없어요. 이름을 가린 자료를 직접 보내 주셔도 돼요.",{traces:[["범위","이 대화에 공유한 자료만 읽기"]]}),
    choiceKept:observed("스킬 사용 거부 유지","요청하신 대로 직접 정리했어요","검색 관련 의견 12건 중 8건은 필터, 4건은 속도에 관한 내용이에요.",{request:"스킬없이 지난달 검색 의견을 정리해 줘.",traces:[["스킬","사용 안 함"],...evidence]}),
    optional:note("선택한 스킬 본문 확인","분류 기준을 확인했어요","선택한 기준에 따라 가린 의견을 분류하고 있어요.",{traces:[["선택한 스킬","고객 의견 분류"],["읽은 자료","분류 기준과 예시 한 건"],["작업 범위","읽기만 허용"]],action:"stop"}),
    retry:review("일시적인 조회 실패","자료를 가져오지 못했어요","연결이 끊겼어요. 읽지 못한 14건만 다시 확인할 수 있어요.",{traces:keepFirst,action:"retry"}),
    repeated:closed("같은 실패 반복","같은 오류가 계속돼 멈췄어요","자료가 달라지거나 연결이 복구된 뒤 다시 확인할 수 있어요.",{traces:[...keepFirst,["마지막 확인","오후 1:12 · 연결 끊김"]],action:"partOnly"}),
    changed:review("새 자료 도착","새 자료가 도착했어요","직전에 읽지 못한 14건의 수정본이에요. 이전 자료와 겹치는지 먼저 확인해요.",{traces:[["이미 확인한 자료","24건"],["변경","이름을 가린 자료 · 3판"]],action:"changed"}),
    denied:closed("도구 사용 거절","자료 요청을 거절했어요","추가로 읽은 자료는 없어요. 이미 확인한 내용만 남겼어요.",{traces:keepFirst,action:"partOnly"}),
    noTool:closed("연결한 도구 없음","고객 의견을 가져올 도구가 없어요","가린 자료를 대화에 첨부하면 정리할 수 있어요."),
    safeRead:review("기기에서 한 번만 허용","14건을 더 확인할까요?","남은 자료를 읽으려면 확인이 필요해요.",{approval:true}),
    noAccess:closed("승인할 수 없는 기기","승인할 수 있는 기기에서 확인하세요","이 기기에서는 요청 내용을 가려 뒀어요.",{approval:true}),
    approvedRead:observed("읽기 한 건 승인 후 확인","남은 자료를 확인했어요","38건 중 검색 의견은 12건이에요. 필터 8건, 속도 4건으로 나뉘어요.",{traces:[["승인","읽기 1회 · 사용함"],...evidence]}),
    safeDenied:closed("도구 사용 범위 초과","이 작업에서는 외부 전송을 할 수 없어요","가린 자료를 내부에서만 읽도록 허용했어요. 전송하지 않았어요.",{traces:[["확인한 범위","고객 의견 24건"],["외부로 보낸 자료","없음"]],action:"partOnly"}),
    duplicate:closed("이미 진행 중인 같은 요청","같은 범위의 조사가 진행 중이에요","따로 시작하지 않았어요. 먼저 시작한 작업의 상태를 확인하세요.",{traces:[["시작","오후 1:06"],["작업","12월 검색 관련 의견 정리"]],action:"active"}),
    stopping:note("중단 요청 직후","조사를 멈추는 중이에요","진행하던 요청이 멈췄는지 확인하고 있어요.",{traces:keepFirst,action:"stopping"}),
    stopped:closed("중단 확인","조사를 멈췄어요","사용자가 중단한 작업은 자동으로 이어 가지 않아요.",{traces:keepFirst,action:"partOnly"}),
    stopUnconfirmed:closed("중단 여부 불명","아직 중단을 확인하지 못했어요","먼저 시작한 작업의 상태부터 확인하세요. 새로 시작하지 않아요.",{traces:keepFirst,action:"stopping"}),
    unknown:closed("기록을 해석할 수 없음","작업 상태를 확인할 수 없어요","이전 답과 자료를 남겨 뒀어요. 상태를 불러오기 전에는 새로 시작하지 않아요.",{action:"refresh"}),
    sharedStopped:closed("자동 작업 잠김","현재 실행이 멈췄어요","자동 작업 잠김을 해제하거나 이 봇을 다시 켤 때까지 새 작업을 시작하지 않아요."),
    cost:closed("금액 한도","이번 기간의 사용 한도에 도달했어요","새 요청을 보내지 않았어요. 지금까지 확인한 자료는 남아 있어요.",{traces:keepFirst}),
    rounds:api("모델 호출 상한","이번 답변의 호출 한도에 도달했어요","추가 도구를 실행하지 않고 확인한 내용만 남겼어요.",[["모델 호출","8회 / 최대 8회"],["요청 상태","다음 도구 실행 전 중단"]]),
    tools:api("도구 호출 상한","이번 답변의 도구 사용 한도에 도달했어요","추가 조회는 하지 않았어요.",[["도구 사용","16회 / 최대 16회"],["요청 상태","17번째 실행 전 중단"]]),
    time:api("응답 시간 상한","답변 시간이 지나 조사를 멈췄어요","완료 여부를 모르는 요청은 자동으로 반복하지 않아요.",[["시간","120초"],["마지막 작업","자료 읽기 · 응답 미확인"]]),
    directAsk:api("비대화형 승인 불가","이 실행에서는 외부 도구를 사용할 수 없어요","추가 승인이 필요해 실행하지 않았어요.",[["작업","외부 자료 읽기"],["결과","권한 확인 단계에서 중단"]]),
    directChanged:api("연결 조건 변경","실행 조건이 바뀌었어요","계정이나 도구의 허용 범위를 다시 확인해 주세요. 이전 조건으로 실행하지 않았어요.",[["도구","외부 자료 읽기"],["변경","도구가 받을 수 있는 항목"]]),
    duplicateEvent:closed("기존 확인함 · 같은 알림","이미 확인한 검사예요","같은 실행에서 온 알림이라 새 조사나 알림을 만들지 않았어요.",{request:watch,traces:[...notice,["이전 확인","오후 1:08 · 읽음"]]}),
    resolved:observed("기존 확인함 · 이미 해결","최근 검사가 통과했어요","이전 실패 뒤 같은 변경에서 다시 검사했어요. 새 요청은 만들지 않았어요.",{request:watch,traces:[...notice,["재검사","오후 1:12 · 통과"]]}),
    alert:review("새로 확인이 필요한 일","검색 조건을 저장하는 검사만 실패했어요","새 검사에서 같은 문제가 나타났어요. 원인을 살펴볼까요?",{request:watch,traces:[...notice,["최근 검사","오후 1:10 · 같은 항목 실패"]],action:"alert"}),
    ignored:closed("이번 제안 닫기","이번 제안을 닫았어요","추가 조사나 수정을 시작하지 않았어요.",{request:watch}),
    observed:observed("변경 없이 확인","필터를 다시 열면 저장한 조건이 사라져요","읽을 수 있는 검사 기록만 확인했어요. 파일은 바꾸지 않았어요.",{request:watch,traces:[...notice,["확인 결과","저장 직후에는 유지 · 다시 열면 초기화"]]}),
    noWatch:closed("사건 확인 범위 밖","이 프로젝트의 검사 알림을 받을 권한이 없어요","개인 메일이나 다른 프로젝트를 살펴보지 않았어요.",{request:watch}),
    invalidDraft:closed("문서 · 근거 부족","초안을 확정할 수 없어요","저장 방법을 확인할 안내가 빠졌어요. 근거를 보완한 뒤 다시 검토해 주세요.",{request:draft,traces:source(1)}),
    draft:review("문서 · 초안 확인","검색 안내 초안을 확인해 주세요","확정해도 원본은 그대로예요. 메일은 보내지 않아요.",{request:draft,document:true,traces:source(1),action:"draft"}),
    rejected:closed("문서 · 초안 거절","초안을 확정하지 않았어요","원본은 그대로예요. 검토한 초안을 보내거나 게시하지 않았어요.",{request:draft,traces:source(1)}),
    expired:closed("문서 · 승인 기한 지남","확인 기한이 지났어요","다시 요청하려면 최신 문서와 초안을 먼저 대조하세요.",{request:draft,traces:source(1),action:"newDraft"}),
    revised:closed("문서 · 원본 버전 변경","원본 문서가 바뀌었어요","검토한 3판과 현재 4판이 달라요. 이전 초안은 확정하지 않았어요.",{request:draft,traces:source(1),action:"newDraft"}),
    nextDraft:review("문서 · 새 초안 재확인","수정한 안내를 다시 확인해 주세요","4판의 저장 해제 방법을 추가했어요. 확정은 이번 초안에만 적용돼요.",{request:draft,document:true,revised:true,traces:[["읽은 문서","12월 고객 의견 · 4판"],["초안","검색 안내 · 2판"],["원본","변경하지 않음"]],action:"nextDraft"}),
    rejectedNext:closed("문서 · 2판 거절","수정한 초안을 확정하지 않았어요","원본 4판과 기존 검토 기록을 남겼어요.",{request:draft,traces:[["원본","4판 · 변경하지 않음"],["초안","검색 안내 · 2판"]]}),
    waitSeal:note("문서 · 승인 뒤 확인 중","초안 확정 기록을 확인하고 있어요","승인 요청을 다시 보내지 않아요.",{request:draft,traces:source(1),action:"seal"}),
    sealed:observed("문서 · 확정 확인","검색 안내 1판을 확정했어요","문서를 보관했어요. 이메일 발송은 따로 확인해야 해요.",{request:draft,document:true,traces:[...source(1),["확정 기록","오후 1:12 · 검색 안내 1판"]]}),
    resealed:observed("문서 · 2판 확정 확인","검색 안내 2판을 확정했어요","메일은 보내지 않았어요.",{request:draft,document:true,revised:true,traces:[["문서","검색 안내 2판 · 확정 기록 확인"],["원본","4판 · 변경하지 않음"]]}),
    askSend:review("메일 · 실제 전송 전","이 메일을 한 번 보낼까요?","받는 곳과 내용을 확인해 주세요.",{request:send,mail:true,action:"send"}),
    notSent:closed("메일 · 취소","메일을 보내지 않았어요","확정한 문서와 메일 초안은 남아 있어요.",{request:send,traces:[["문서","검색 안내 1판"],["보낸 메일","없음"]]}),
    mailChanged:closed("메일 · 받는 곳 변경","받는 곳이 달라졌어요","기존 승인으로 보내지 않았어요. 새로 작성한 메일을 다시 확인해야 해요.",{request:send,traces:[["이전 대상","고객지원팀"],["새 대상","운영팀"]]}),
    pendingSend:note("메일 · 처리 중","승인한 메일을 보내고 있어요","다시 보낼 필요는 없어요.",{request:send,traces:[["받는 곳",mail.recipients],["요청","보내기 1건"]]}),
    noReceipt:review("메일 · 응답 유실","발송 여부를 확인할 수 없어요","이미 발송됐을 수 있어요. 다시 보내지 않고 보낸 기록만 확인해요.",{request:send,traces:[["받는 곳",mail.recipients],["처리 기록","오후 1:15 · 응답 끊김"]],action:"receipt"}),
    sent:observed("메일 · 전송 확인","메일 한 건을 보냈어요","고객지원팀으로 보낸 기록을 확인했어요.",{request:send,traces:[["발신",mail.account],["수신",mail.recipients],["발송","오후 1:15 · 1건"]]}),
    askCoding:review("개발 · 시작 전","수정을 시작할까요?","검색 화면만 수정하고 저장한 필터가 유지되는지 검사해요.",{request:dev,traces:changes,action:"start"}),
    codingDenied:closed("개발 · 시작 거절","수정을 시작하지 않았어요","파일을 바꾸지 않았어요.",{request:dev}),
    coding:note("개발 · 실행 중","필터를 저장한 뒤 다시 열어 보고 있어요","수정한 파일과 실제 동작을 확인해요.",{request:dev,traces:changes}),
    claimsDone:note("개발 · 완료 근거 없음","작업자가 수정을 보고했어요","실행 완료 기록은 아직 없어요. 검사 결과가 확인될 때까지 기다려요.",{request:dev,traces:[...changes,["실행 기록","진행 중"]],action:"status"}),
    verifyFailed:review("개발 · 동작 검사 실패","저장한 조건이 다시 사라져요","검사 명령은 통과했지만 화면에서 같은 문제가 재현됐어요.",{request:dev,traces:[...changes,["재현","조건 저장 후 다시 열기 · 실패"]],action:"evidence"}),
    issueDetail:closed("실패 근거 · 재현 과정","검색 조건을 다시 열 때 초기화돼요","저장한 ‘지난주’ 조건이 다시 열면 ‘전체’로 바뀌어요.",{request:dev,traces:[["환경","웹 · 500 × 288"],["기대","지난주"],["확인","전체"],["작업","완료되지 않음"]]}),
    done:observed("개발 · 실행 완료 확인","검색 조건이 유지되는 것을 확인했어요","필터 저장과 해제를 모두 확인했고 실행 완료 기록도 받았어요.",{request:dev,traces:[...changes,["동작 확인","웹 · 지난주 유지, 저장 해제 후 전체"],["실행 기록","오후 1:18 · 완료"]]}),
    disconnected:closed("개발 · 연결 끊김","실행 기록에 다시 연결해야 해요","이미 시작한 작업이 있어요. 상태를 확인하기 전에 새 작업은 열지 않아요.",{request:dev,action:"reconnect"}),
  };
  const actions={
    period:[["이번 달","month"],["지난달","answer"]],
    source:[["12월 원문 기준","answer"]],
    partial:[["24건만 요약","partAnswer"],["다시 확인","answer"]],
    partOnly:[["24건만 요약","partAnswer"]],
    stop:[["중단","stopping"]],
    active:[["진행 상황","evidence"]],
    stopping:[["상태 확인","stopped"]],
    retry:[["24건만 요약","partAnswer"],["다시 시도","repeated"]],
    changed:[["24건만 요약","partAnswer"],["새 자료 확인","answer"]],
    refresh:[["상태 확인","evidence"]],
    alert:[["이번엔 닫기","ignored"],["원인 확인","observed"]],
    newDraft:[["새 초안 확인","nextDraft"]],
    draft:[["거절","rejected"],["초안 확정","waitSeal"]],
    nextDraft:[["거절","rejected"],["2판 확정","resealed"]],
    seal:[["확정 기록 확인","sealed"]],
    send:[["취소","notSent"],["한 번 보내기","pendingSend"]],
    receipt:[["보낸 기록 확인","sent"]],
    start:[["거절","codingDenied"],["시작 승인","coding"]],
    status:[["실행 기록 확인","done"]],
    evidence:[["재현 과정","issueDetail"]],
    reconnect:[["다시 연결","coding"]],
  };
  function View({model}) {
    const {sample,current,go,origin}=model;
    const title=React.useRef(null);
    React.useLayoutEffect(()=>{
      if(current===origin||!title.current)return;
      title.current.focus({preventScroll:true});
      title.current.scrollIntoView({block:"nearest"});
    },[current,origin]);
    const canDecide=current==="safeRead";
    const approval=sample.approval&&NaraApproval.card((tag,props,...children)=>h(tag==="button"?NaraControls.Button:tag,props,...children),{
      id:"survey",title:"고객 의견 열람",meta:"읽기 1회",canDecide,
      input:canDecide?"이름을 가린 의견 14건만 읽어요. 수정과 외부 전송은 허용하지 않아요.":null,
      turn:canDecide?survey:null,summary:"상세 입력 가림",time:"오후 1:25까지",
    },null,action=>go(action==="approve"?"approvedRead":"denied"),true);
    const keepVersion=next=>go(next==="rejected"&&sample.revised?"rejectedNext":next);
    return h("section",{className:"flowBody flowPanel","data-part":"bot-activity","data-case":current,"data-phase":sample.phase||"working"},
      h("div",{className:"flowLines",role:"status","aria-atomic":true},
        h("h3",{tabIndex:-1,ref:title},sample.title),
        h("p",null,sample.message)),
      approval,
      sample.document&&h("div",{className:"flowReview","data-part":"draft-content"},
        h("strong",null,"검색 조건 저장 안내"),h("p",null,sample.revised?letter+" 조건 저장을 끄면 다음 검색부터 초기화돼요.":letter)),
      sample.mail&&h("div",{className:"flowLines","data-part":"task-recipient"},...TeamWork.deliveryDetails(h,mail)),
      (sample.traces||sample.action)&&h("div",{className:"flowBar"},
        sample.traces&&h("details",{className:"flowDetails"},
          h("summary",null,"근거 보기"),
          h(NaraFlows.Facts,{rows:sample.traces})),
        h(NaraFlows.Actions,{items:actions[sample.action],go:keepVersion})));
  }
  return NaraFlows.register({screen:"botLoop",param:"loopCase",initial:"partial",
    group:"작업",name:"봇 작업과 확인",description:"봇이 확인한 자료, 멈춘 이유와 다음 동작을 대화에서 봐요. 문서 확정, 메일 발송과 개발 완료를 구분해요.",
    subject:"검색 의견과 안내",request:survey,cases,View});
})();
