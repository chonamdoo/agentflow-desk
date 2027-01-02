const NaraApproval = (() => {
  const states = {
    allowed:"한 번 허용", denied:"거절함", expired:"기한 만료", closed:"중단으로 닫힘",
    toolEnded:"실행 도구에서 요청 취소", restarted:"다시 시작해 요청 종료", changed:"요청이 바뀌어 닫힘",
    rejected:"정책상 허용할 수 없음", late:"응답 기한이 지남", sending:"응답 보내는 중", failed:"응답 확인 필요",
  };
  function view(request, answer) {
    const state=answer||request.state||"pending";
    const pending=state==="pending";
    const canAnswer=pending&&request.canDecide===true&&!!request.input;
    return {
      id:request.id,title:request.title,meta:request.meta,state,canAnswer,
      text:canAnswer?request.input:request.summary||"요청 내용은 가려져 있어요.",
      turn:canAnswer?request.turn:null,
      time:pending?request.time:null,
      outcome:pending?(canAnswer?"":"보기 전용"):states[state]||"처리 상태 확인 필요",
    };
  }
  function card(make,request,answer,decide,team=false) {
    const item=view(request,answer);
    const wrapper=team?{className:"teamPrompt","data-request":item.id}:{className:"inputProof naraApprovalCard","data-approval-id":item.id};
    const button=(action,title,primary)=>make("button",{
      type:"button","data-action":action,className:team?"textAction":primary?"primary":"",
      "data-priority":primary?"primary":"secondary",onClick:event=>decide(action,event),
    },title);
    return make("section",{...wrapper,"data-part":"ask","data-decision":item.state,"aria-label":item.title},
      make("div",{className:"between"},
        make("b",{className:"naraApprovalTitle"},item.title),
        make("span",{className:"naraApprovalMeta"},item.meta)),
      make("p",{className:"naraApprovalReason"},item.text),
      item.turn&&make("details",{className:"approvalContext"},
        make("summary",null,"원래 요청"),make("p",null,item.turn)),
      item.time&&make("small",{className:"approvalTime"},item.time),
      item.outcome?make("p",{role:"status",className:"approvalOutcome"},item.outcome):null,
      item.canAnswer?make("div",{className:team?"textActions":"proofActions"},
        button("deny","거절",false),button("approve",team?"이번만 허용":"승인",true)):null);
  }
  const requests={
    pair:["pending","pending"], full:Array(32).fill("pending"), pending:["pending"],
    readonly:["pending"], expired:["expired"], closed:["closed","closed"],
    restarted:["restarted"], allowed:["allowed"], denied:["denied"], changed:["changed"], late:["late"],
    toolEnded:["toolEnded"], sending:["sending"], failed:["failed"],
  };
  function teamRequests(sample) {
    const list=requests[sample.approvals]||[];
    return list.map((state,i)=>{
      const second=i%2===1;
      const key=sample.writeAction?"edit":second?"demand":"ux";
      const canDecide=sample.approvals!=="readonly"&&state==="pending";
      const limited=sample.approvals==="full";
      const seq=limited?" · "+(i+1)+"번":"";
      return {
        id:limited?key+"-"+(i+1):key,member:key,state,canDecide,
        title:sample.writeAction?"검색 안내 수정":(second?"조사 2":"조사 1")+seq,meta:sample.writeAction?"파일 한 곳 수정":second?"요약 자료 열람":"가린 의견 읽기",
        time:sample.deadline||"오후 1:25까지 · 이 요청에만 적용",
        input:!canDecide?null:sample.writeAction?"안내.md에서 ‘검섹’을 ‘검색’으로 한 번 바꿔요. 다른 내용은 유지해요.":(second?"분류용 요약 "+(i+1)+"을 한 번 읽어요.":"고객 의견 "+(i+1)+"차 묶음 38건을 한 번 읽어요.")+" 수정과 외부 전송은 허용하지 않아요.",
        turn:canDecide?(sample.newStart||sample.command||"고객 의견을 두 주제로 나눠 정리해 줘."):null,
        summary:sample.writeAction?"파일 수정 · 상세 입력 가림":second?"분류용 요약 · 상세 입력 가림":"고객 의견 · 상세 입력 가림",
      };
    });
  }
  function after(sample,answers) {
    const list=teamRequests(sample);
    if(!list.length||!Object.keys(answers).length)return sample;
    const active=list.filter(req=>req.canDecide&&!answers[req.id]);
    const rows=sample.rows.map(row=>{
      const found=list.filter(req=>req.member===row[0]);
      if(!found.length)return row;
      const left=found.filter(req=>!answers[req.id]).length;
      if(left)return [row[0],"childApproval",left+"건 대기"];
      const accepted=found.filter(req=>answers[req.id]==="allowed").length;
      return [row[0],accepted?"running":"childDenied",accepted?accepted+"건 허용":"거절함"];
    });
    const running=rows.some(row=>row[1]==="running");
    const accepted=list.filter(req=>answers[req.id]==="allowed").length;
    const count=accepted+"건 허용 · "+(list.length-accepted)+"건 거절";
    return {...sample,rows,
      title:active.length?"다른 요청도 확인해 주세요":list.length>1?count:accepted?"이번 한 번만 허용했어요":"요청을 거절했어요",
      message:active.length?"답한 요청만 닫았어요. 다른 팀원의 진행 소식도 받을 수 있어요.":accepted?"허용한 요청만 실행할 수 있어요. 작업 결과는 따로 확인해요.":running?"다른 팀원은 허용한 범위에서 계속 작업해요.":"이 요청으로는 작업을 진행할 수 없어요.",
      state:active.length?"needs_review":running?"running":"waiting",
    };
  }
  return {card,teamRequests,after,view};
})();
