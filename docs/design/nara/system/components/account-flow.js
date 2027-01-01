const NaraAccountFlow = (() => {
  const h = (...args)=>React.createElement(...args);
  const roles = {
    standard:"기본 권한", read:"보기 전용", manage:"구독 계정 관리 허용",
    choose:"대화 계정 선택 허용", both:"관리와 선택 허용",
  };
  const scenarios = {
    split:"새 대화에서 계속", legacy:"기존 대화에서 전환", unknown:"사용 계정 미확인",
    alone:"다른 계정 없음", busy:"답변 중", changed:"계정 상태 변경", failure:"전환 실패",
    unverified:"인증 확인 전",outside:"프로젝트 범위 밖",
  };
  const access=()=>{
    const mobile=urlParams.has("phone");
    const key=urlParams.get("accountRole")||"standard";
    const owner=!mobile && key!=="read";
    return {owner,mobile,manage:owner || mobile && ["manage","both"].includes(key),
      choose:owner || mobile && ["choose","both"].includes(key)};
  };
  const thresholds=["0% 도달 시","잔여 10%","잔여 15%","잔여 20%"];
  function Field({name,names,change,onEnter,locked,highlight,description}) {
    const [composing,set]=React.useState(false);
    const result=NaraAccountName.validate(name,names);
    return h(React.Fragment,null,
      h(NaraControls.Label,null,"계정 이름 (필수)",
        h(NaraControls.Input,{"data-testid":"nara-acct-name",type:"text",required:true,
          autoComplete:"off",autoFocus:highlight,value:name,readOnly:locked,
          onChange:event=>change(event.target.value),
          onCompositionStart:()=>set(true),onCompositionEnd:()=>set(false),
          onKeyDown:event=>{
            if(event.key==="Enter" && !composing && !event.nativeEvent.isComposing && result.ok)onEnter?.();
          },placeholder:"예) 연구용","aria-invalid":!!name&&!composing&&!result.ok,
          "aria-describedby":"account-hint"})),
      h("p",{id:"account-hint",role:"status",className:name&&!result.ok&&!composing?"warning":""},
        composing?"":result.ok?description||"이 이름으로 등록할 수 있어요.":name?result.msg:"직접 구분할 이름을 14자 이내로 입력해 주세요."));
  }
  function useLogin(login,setLogin,existing,offline) {
    React.useEffect(()=>{
      if(!login)return;
      if(login.phase==="waiting"){
        const receive=event=>{
          const {result,email}=event.detail;
          if(result==="cancel")return setLogin(null);
          if(result==="back")return setLogin({...login,phase:"ready"});
          setLogin({...login,phase:result==="success"?"verifying":"failed",email});
        };
        const timeout=setTimeout(()=>setLogin({...login,phase:"expired"}),120000);
        window.addEventListener("demo-result",receive);
        return ()=>{window.removeEventListener("demo-result",receive);clearTimeout(timeout)};
      }
      if(login.phase==="verifying"&&!offline){
        const duplicate=(existing[login.provider]||[]).some(row=>row[6]===login.email);
        const timeout=setTimeout(()=>setLogin({...login,phase:duplicate?"duplicate":"verified"}),1000);
        return ()=>clearTimeout(timeout);
      }
    },[login,setLogin,existing,offline]);
  }
  function Rotation({enabled,index,change,select,locked=false,exhausted=false,other}) {
    const {owner,mobile}=access();
    const view=locked||!owner;
    const hint=mobile?"휴대폰에서 시작한 일은 자동으로 전환하지 않아요. 한도가 차면 멈춰요."
      :view?"소유자만 컴퓨터에서 바꿀 수 있어요.":"구독 약관에서 허용하는 같은 서비스의 본인 계정끼리만 전환해요.";
    const preview=exhausted?"전환할 계정이 남아 있지 않아요.":!enabled?"한도가 차면 멈춰요.":
      (index===0?"한도에 도달하면 ":thresholds[index]+" 이하일 때 ")+(other?other+"으로 전환해요.":"남은 양이 더 많은 계정을 찾아요.");
    return h("div",{className:"rule","data-part":"account-rotation"},
      h(SettingRow,{title:"구독 한도 시 자동 전환",sub:hint},
        h(ToggleSwitch,{label:"자동 전환",on:enabled,disabled:view,update:change})),
      enabled&&h(SettingRow,{title:"전환 시점"},
        h(SelectField,{label:"전환 시점",list:thresholds,index,set:select,disabled:view})),
      h(SettingRow,{title:"전환 미리 보기",sub:preview,next:false}));
  }
  function Switch({scenario=urlParams.get("switchCase")||"split",name="검색 응답 시간",showLimit=false}) {
    const {choose,mobile}=access();
    const [value,set]=React.useState("");
    const [record,save]=React.useState(null);
    const [failed,mark]=React.useState(false);
    const legacy=scenario==="legacy";
    const unknown=scenario==="unknown";
    const reason=unknown?"어느 계정의 한도인지 확인하지 못했어요.":
      !choose?mobile?"소유자가 이 기기에서 대화 계정을 선택하도록 허용해야 해요.":"보기 전용이라 계정을 바꿀 수 없어요.":
      ({alone:"같은 서비스에서 쓸 수 있는 다른 계정이 없어요.",busy:"답변이 끝난 뒤 바꿀 수 있어요.",
        unverified:"다른 계정의 로그인을 확인하지 못했어요. 소유자가 먼저 확인해야 해요.",
        outside:"이 프로젝트에는 기기의 계정 선택 권한이 없어요."})[scenario];
    const options=["선택하세요","업무"];
    const activate=()=>{
      if(reason||value!==options[1])return;
      if(["changed","failure"].includes(scenario)&&!failed){mark(true);set("");return}
      save({name:value,resubmitted:false});
    };
    const warning=failed&&(scenario==="changed"?"계정 상태가 바뀌었어요. 다시 확인한 목록에서 골라 주세요.":"전환하지 못했어요. 개인 계정을 유지했어요.");
    return h("section",{"data-part":"account-switch","data-case":scenario},
      h(FormSection,{title:showLimit?"이어서 작업":"이 대화의 계정"},
        h(FormItem,{title:name,sub:unknown?"한도에 도달했어요.":legacy&&record?record.name+" · 전환됨":"개인"+(showLimit?" · 한도 도달":" · 현재 계정")}),
        reason?h(FormNotice,null,reason):record?h(React.Fragment,null,
          !legacy&&h(FormItem,{title:"새 대화 · "+record.name,sub:"이전 대화는 개인 계정에 그대로 남아 있어요."}),
          h(FormNotice,null,record.resubmitted?"업무 계정에 요청을 보냈어요.":legacy?"이 대화의 계정만 바꿨어요.":"이전 요청을 보내지 않았어요. 새 대화에서 직접 입력해 주세요."),
          legacy&&showLimit&&!record.resubmitted&&h(FormActions,null,
            h(Button,{onClick:()=>save({...record,resubmitted:true})},"다시 시도하기")))
        :h(React.Fragment,null,
          h(FormSelect,{label:"사용할 계정",options,value:value||options[0],onChange:set}),
          h(FormNotice,null,warning||(legacy?"이 대화에서 계정을 바꿔요. 요청은 다시 보내지 않아요.":"새 대화를 열어요. 이전 대화와 요청은 그대로 남아요.")),
          h(FormActions,null,h(Button,{className:"primary",disabled:value!==options[1],onClick:activate},
            legacy?"이 대화에서 전환":"새 대화 열기")))));
  }
  return {roles,scenarios,access,thresholds,Field,useLogin,Rotation,Switch};
})();
