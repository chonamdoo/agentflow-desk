const SkillEvaluation=(()=>{
  const h=(...args)=>React.createElement(...args);
  const {Actions,Facts}=NaraFlows;
  const services=["Codex","Claude","Antigravity","Grok Build"];
  const triggers=["새 모델","CLI 업데이트","스킬 변경","반복 실패"];
  const results={evalNotEnough:"근거 부족",evalKeep:"기존 유지",evalWorse:"품질 하락",evalConsider:"축소 검토",evalCliConsider:"경량 모드 후보"};
  const web=()=>location.pathname.endsWith("/design-system.html")?
    ["web","mobileWeb"].includes(urlParams.get("platform")||"web"):urlParams.has("web")||urlParams.get("phone")==="web";
  function Options({legend,choices,value,change,disabled,required}){
    return h("fieldset",{className:"flowOptions"},h("legend",null,legend),choices.map(item=>{
      const on=value.includes(item);
      return h(NaraControls.Label,{key:item,className:"flowOption"},
        h(NaraControls.Input,{type:"checkbox",checked:on,disabled:disabled||required&&on&&value.length===1,
          onChange:()=>change(on?value.filter(x=>x!==item):[...value,item])}),item);
    }));
  }
  function Settings({model}){
    const {sample,current:key,context,go}=model;
    const busy=key==="evalPending";
    const defaults={enabled:!["evalOff","evalStopped","evalRestored"].includes(key),providers:services.slice(0,2),events:triggers.slice(0,2),idle:"10",limit:"12"};
    const base=context.saved||defaults;
    const project=context.project??0;
    const [draft,edit]=React.useState(["evalDraft","evalFailed"].includes(key)?{...base,idle:"20"}:
      key==="evalInvalid"?{...base,idle:"0",limit:"101"}:base);
    const {enabled,providers,events,idle,limit}=draft;
    const changed=JSON.stringify(draft)!==JSON.stringify(base);
    const used=key==="evalLimit"?+base.limit:["evalOff","evalRestored"].includes(key)?0:3;
    const atLimit=used>=+base.limit;
    const valid=(v,max)=>Number.isInteger(+v)&&+v>=1&&+v<=max;
    const good=valid(idle,120)&&valid(limit,100);
    const update=(k,v)=>edit(before=>({...before,[k]:v}));
    const action=target=>{
      if(target==="reset"){edit(base);return}
      if(target==="save"){go(enabled?"evalSaved":"evalStopped",{project,saved:draft});return}
      go(target,{project,saved:base});
    };
    const field=(title,k,value,max,unit)=>h(SettingRow,{title,titlePolicy:"body",sub:"1~"+max+unit},
      h("div",{className:"skillNumber"},
        h(NaraControls.Input,{type:"number",min:1,max,step:1,"aria-label":title,disabled:busy,"aria-invalid":!valid(value,max),value,
          onChange:event=>update(k,event.target.value)}),unit));
    return h(React.Fragment,null,
      h(SettingRow,{title:"프로젝트"},h(SelectField,{label:"평가 대상 프로젝트",list:["agentflow-desk","nara-mobile"],index:project,
        disabled:busy,set:next=>{edit({...defaults,enabled:false});go("evalOff",{project:next})}})),
      h(SwitchRow,{label:"자동 평가",on:enabled,disabled:busy,update:v=>edit(v?{...draft,enabled:true}:{...base,enabled:false})}),
      h("p",{className:"flowNote",role:"status"},!good?SkillSamples.cases.evalInvalid.message:changed&&key!=="evalFailed"?SkillSamples.cases.evalDraft.message:sample.message),
      enabled&&h(React.Fragment,null,
        h(Options,{legend:"서비스",choices:services,value:providers,change:v=>update("providers",v),disabled:busy,required:true}),
        h(Options,{legend:"평가 시점",choices:triggers,value:events,change:v=>update("events",v),disabled:busy}),
        h("div",{className:"unit"},field("유휴 시간","idle",idle,120,"분"),field("월 평가 한도","limit",limit,100,"회")),
        h("small",{className:"flowNote"},"이번 달 "+used+" / "+base.limit+"회 · UTC 기준 · 직접 평가와 가져오기 포함")),
      changed&&!enabled&&h("p",null,"끄면 대기 중인 평가는 취소돼요. 지난 결과는 남아요."),
      changed&&h("small",{className:"flowNote"},"저장하면 이전 실측 계획은 취소돼요."),
      changed?h(Actions,{items:[["변경 취소","reset"],["저장","save",!good]],disabled:busy,go:action}):
        base.enabled&&h(React.Fragment,null,
          h(Actions,{items:[["이전 설정 복원","evalRestore"],["기록 재평가","evalQueued",atLimit||key==="evalQueued"]],disabled:busy,go:action}),
          h("div",{className:"flowLinks"},
            [["실측 계획 승인","evalApprove"],["CLI 경량 비교 계획 승인","evalCliApprove"],["최근 결과","evalHistory"]].map(([title,id])=>
              h(SettingRow,{title,key:id,trigger:{"data-next":id,disabled:busy||id!=="evalHistory"&&atLimit},onClick:()=>action(id)})))));
  }
  function Plan({model}){
    const {current:key,sample,go,context}=model;
    const providers=context.saved?.providers||services.slice(0,2);
    const project=["agentflow-desk","nara-mobile"][context.project??0];
    const cli=key.includes("Cli")||key==="evalImportQA"||key==="evalImportProfile"||context.cli;
    const approval=key==="evalApprove"||key==="evalCliApprove";
    const title=cli?"CLI 경량 비교":"스킬 실측";
    const data={example:true,planId:"example-01",project,providers,axis:cli?"cli":"skill",...(cli?{qaHash:"example-qa"}:{}),validHours:24};
    const [error,reject]=React.useState("");
    const download="data:application/json;charset=utf-8,"+encodeURIComponent(JSON.stringify(data,null,2));
    const read=async file=>{
      if(!file)return;
      if(file.size>65536){reject("evalImportSize");return}
      try{
        const record=JSON.parse(await file.text());
        if(!record?.planId||!Array.isArray(record.rows)){reject("evalImportFormat");return}
        if(record.planId!==data.planId){reject("evalImportDifferent");return}
        if(record.rows.some(row=>Boolean(row?.profile)!==Boolean(cli))){reject("evalImportProfile");return}
        if(cli&&record.rows.some(row=>row?.profile?.qaHash!=="example-qa")){reject("evalImportQA");return}
        const complete=providers.every(provider=>["simple","complex"].every(task=>["pre","post"].every(arm=>
          record.rows.some(row=>row.provider===provider&&row.task===task&&row.arm===arm))));
        if(!complete||record.rows.length!==4*providers.length){reject("evalImportPartial");return}
        if(!record.example){reject("evalImportFormat");return}
        go("evalImportSuccess");
      }catch{reject("evalImportFormat")}
    };
    return h(React.Fragment,null,
      h("h3",null,title+(approval?" 계획을 승인할까요?":" 계획")),
      h("p",{role:"status"},sample.message),
      h(Facts,{rows:[["프로젝트",project],["서비스",providers.join(" · ")],["구독 사용","직접 실행 시 서비스마다 4회 · 최대 "+providers.length*4+"회"]]}),
      approval?h(React.Fragment,null,
        h("small",null,"승인하면 계획만 발급해요. 실제 실행은 별도 환경에서 직접 시작해야 해요."),
        h(Actions,{items:[["취소","evalOn"],["계획 승인",cli?"evalCliPlan":"evalPlan"]],go:next=>go(next,{...context,cli:Boolean(cli)})})):
      h(React.Fragment,null,
        h("small",{className:"flowNote"},"계획을 발급한 뒤 24시간 안에 결과를 가져오세요. 서비스마다 네 가지 결과가 필요해요."),
        h("div",{className:"flowBar"},
          h("a",{download:"nara-example-plan.json",href:download,className:"flowFile"},"계획 내보내기"),
          h(NaraControls.Label,{className:"flowFile"},"결과 가져오기",
            h(NaraControls.Input,{type:"file","aria-label":"실측 결과 JSON",accept:"application/json,.json",
              onChange:ev=>{const file=ev.target.files[0];ev.target.value="";read(file)}}))),
        error&&h("p",{role:"alert"},SkillSamples.cases[error].message),
        h("small",{className:"flowNote"},"예시 파일만 이 화면에서 확인해요. 실제 기록은 전송하지 않아요.")));
  }
  function History({model}){
    const {sample,current:key,go}=model;
    return h(React.Fragment,null,
      h("h3",null,results[key]||"최근 결과"),
      h("p",null,sample.message),
      h(Facts,{rows:[["비교",key==="evalCliConsider"?"CLI 기본 · 경량":"코딩·리뷰 원칙"],["범위","이 모델과 실행 환경만"],["자동 적용","없음"]]}),
      key==="evalHistory"&&h("div",{className:"flowLinks"},Object.entries(results).map(([id,title])=>
        h(SettingRow,{key:id,title,onClick:()=>go(id),trigger:{"data-next":id}}))),
      h(Actions,{items:[["돌아가기",key==="evalHistory"?"evalOn":"evalHistory"]],go}));
  }
  function View({model}){
    const {current:key,sample,go,context}=model;
    if(!web()||urlParams.has("readOnly"))return h("p",{role:"status"},"소유자 권한으로 웹 설정의 권한과 안전에서 확인하세요.");
    if(["evalConflict","evalRestore","evalAccess","evalNoProject","evalLoading","evalLookupFailed","evalExpired","evalImportSuccess"].includes(key))
      return h(React.Fragment,null,h("p",{role:"status"},sample.message),h(Actions,{items:sample.actions,go:next=>go(next,next==="evalRestored"?{project:context.project}:context)}));
    if(results[key]||key==="evalHistory")return h(History,{model});
    if(key.includes("Plan")||key.includes("Approve")||key.startsWith("evalImport")||key==="evalReserved")return h(Plan,{model});
    return h(Settings,{model});
  }
  function Entry(){
    const model=NaraFlows.useCase(AgentSkills,"evalOff");
    const [open,set]=React.useState(false);
    return h("section",{className:"flowBody flowPanel","data-testid":"skill-evaluation"},
      h(SettingRow,{title:"스킬 자동 평가",sub:"저장된 기록과 실측 계획",trigger:{"aria-expanded":open},next:false,onClick:()=>set(!open)},
        h("span",{"aria-hidden":true},open?"⌃":"⌄")),
      open&&h(View,{key:model.current,model}));
  }
  return {Settings,Entry,View,web};
})();
