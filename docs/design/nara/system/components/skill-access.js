const SkillAccess=(()=>{
  const h=(...args)=>React.createElement(...args);
  const {Actions,Facts}=NaraFlows;
  const items={
    local:["고객 안내 양식","프로젝트","승인 7","brief","안내문에 대상, 일정, 문의처를 넣어요."],
    write:["글쓰기","제품","1.0.0","write-for-work","독자에게 필요한 정보를 앞에 적어요."],
    check:["결과 점검","제품","1.1.0","qa","요청한 결과가 실제로 보이는지 살펴봐요."],
    rules:["코딩·리뷰 원칙","제품","2.1.0","coding-and-review-principles","직접 지정할 때만 사용해요."],
    long:["먼저 확인할 지역별 업무 공지와 이용 약관 개정 안내문 검토 기준","프로젝트","승인 7","notice-guide","지역별 문구와 공지 일정을 대조해요."],
    design:["화면 설계","제품","1.0.2","multi-platform-ui-design","기기별 여백과 동작을 확인해요."],
    diagnose:["오류 진단","제품","1.0.0","diagnosing-bugs","증상을 재현하고 원인을 확인해요."],
    ours:["글쓰기","프로젝트","승인 8","write-for-work","고객 안내의 첫 줄에 변경 일자를 넣어요."],
    personal:["글쓰기","개인","이 기기","write-for-work","내가 고른 개인 자료에만 적용해요."],
    script:["입금 내역 정리","봇에 고정","1.0.0","deposit-read","입금 내역에서 날짜와 금액을 정리해요."],
  };
  const itemName=id=>items[id][0];
  const identity=id=>items[id].slice(1,3).join(" · ");
  const source=id=>[items[id][1],items[id][3],items[id][2]].join(" · ");
  function Item({id,version,label,explain=true}){
    const [name,origin,rev,slug,help]=items[id];
    return h("div",{className:"flowLines","data-skill-id":slug},
      h("strong",null,name),
      h("small",{className:"flowNote"},origin+" · "+(version??rev)+" · "+slug),
      explain&&h("p",null,help),label&&h("small",null,label));
  }
  function Automatic({model,english=false}){
    const [saved,set]=React.useState(null);
    const {current,sample,go}=model;
    const waiting=current==="autoPending";
    const locked=waiting||["autoLocked","autoOld","autoSwitch","autoRevoked"].includes(current);
    const value=saved??!["autoOff","autoRetry","autoPending","autoOld"].includes(current);
    const help=english?(value?"Workers request only the skills they need.":"Only required and selected skills are sent."):
      SkillSamples.cases[value?"auto":"autoOff"].message;
    return h("div",{className:"flowLines","data-part":"skill-auto"},
      current!=="autoSwitch"&&current!=="autoOld"&&h(SwitchRow,{label:english?"Let workers choose skills":"작업자가 스킬 선택",sub:help,on:value,
        "data-testid":"settings-skills-auto-load",disabled:locked,"aria-busy":waiting,update:next=>{set(next);go(next?"auto":"autoOff")}}),
      !["auto","autoOff"].includes(current)&&h("p",{role:"status",className:"flowNote"},sample.message),
      h(Actions,{items:sample.actions,go}));
  }
  function Row({english=false}){
    const model=NaraFlows.useCase(AgentSkills,"auto");
    return h(Automatic,{model,english});
  }
  const compare=new Set(["optionalReplace","replaceReview","replaced","returnProduct","replaceExpired","sameDisplay"]);
  const noInfo=new Set(["trustLoading","trustFailed","trustDenied","trustReadonly","trustInvalid","trustSwitch","sourceMissing","tooMany","invalidHeader","nameConflict","deletedSource","reserved","trustRevoked","deviceOnly"]);
  function Project({model}){
    const {current:key,sample,go}=model;
    const allowed=["approved","approvalChanged","approvalRemoved","revoke"].includes(key);
    const origins=["project","candidates","approved","revoked","trustRefresh","trustReconnect","trustLegacy","hiddenSource","overlap"];
    const revision=["trustStale","trustFailedSave","trustOverflow"].includes(key)?null:
      key==="revoked"||key==="approvalsEmpty"?8:key==="reviewFile"?"새 파일":allowed||["trustRefresh","trustReconnect"].includes(key)?7:6;
    return h(React.Fragment,null,
      h("h3",null,key==="trustSwitch"?"nara-mobile":"agentflow-desk"),
      h("p",{role:"status"},sample.message),
      !noInfo.has(key)&&h("div",{className:"flowLines"},
        compare.has(key)?h(React.Fragment,null,
          h("div",{className:"flowReview"},h(Item,{id:"write",label:["replaced","returnProduct","replaceExpired"].includes(key)?"이전 출처":"현재 출처"})),
          h("div",{className:"flowReview"},h(Item,{id:"ours",version:key==="replaceExpired"?"파일 변경":"검토할 파일",label:key==="replaced"?"현재 출처":"프로젝트 소유자만 선택 가능"}))):
        origins.includes(key)?h(SettingGroup,null,
          h(SettingRow,{title:itemName("local"),titlePolicy:"body",sub:items.local[4],
            onClick:key==="trustLegacy"?undefined:()=>go(allowed?"revoke":"approve")},h("small",null,allowed?"허용함":key==="trustLegacy"?"조회만":"허용 전")),
          key==="overlap"&&h(SettingRow,{title:itemName("write"),sub:items.write[4]},h("small",null,"제품"))):
        ["approve","approvalChanged","approvalSave","reviewFile","revoke","approvalClosed","restoreArchived"].includes(key)?
          h("div",{className:"flowReview"},h(Item,{id:"local",version:key==="reviewFile"?"변경된 파일":key==="approve"||key==="approvalSave"?"허용 전":"승인 7"})):
        key==="trustFull"?h(Facts,{rows:[["허용","24 / 24"]]}):null,
        revision!==null&&typeof revision==="number"&&["project","approved","revoked","trustRefresh","trustReconnect","approvalsEmpty"].includes(key)&&
          h("small",{className:"flowNote"},"승인 버전 "+revision+" · "+(allowed?"허용 1개":"허용 0개"))),
      h(Actions,{items:sample.actions,go}));
  }
  function ProjectLink(){
    const [opened,set]=React.useState(false);
    const model=NaraFlows.useCase(AgentSkills,"project");
    return h("section",{className:"flowBody flowPanel","data-part":"project-skill-access"},
      h(SettingRow,{title:"프로젝트 스킬",sub:"허용한 파일과 출처",next:false,onClick:()=>set(!opened),trigger:{"aria-expanded":opened}},
        h("span",{"aria-hidden":true},opened?"⌃":"⌄")),
      opened&&h(Project,{model}));
  }
  function Script({model}){
    const {current:key,sample,go}=model;
    const scope=["scriptReview","scriptReadonly","scriptEnabled"].includes(key);
    const show=scope||["botProject","botPinned","scheduled","scriptChanged"].includes(key);
    return h(React.Fragment,null,
      h("h3",null,sample.label),h("p",{role:"status"},sample.message),
      show&&h("div",{className:"flowReview"},h(Item,{id:scope||key==="scriptChanged"?"script":key==="botProject"?"local":"write"})),
      scope&&h("details",{className:"flowDetails"},
        h("summary",null,"실행할 파일 2개와 권한 확인"),
        h(Facts,{rows:[["대상","입금 확인 봇 · 이 스킬만"],["네트워크 읽기","등록한 은행 조회 주소만"],["임시 파일 쓰기","out.csv · 조회한 입금 날짜와 금액"],["묶음 지문","9f2a4c…3e10"],
          ["read.py","1,212바이트 · 8b21b7…0824"],["rules.json","421바이트 · 6a499c…58ad"]]}),
        h("small",{className:"flowNote"},"이 예시에서 파일은 실행하지 않아요. 허용 범위는 승인 당시의 파일과 정책에만 적용돼요.")),
      h(Actions,{items:sample.actions,go}));
  }
  return {Row,Automatic,Item,Project,ProjectLink,Script,items,source,itemName,identity};
})();
