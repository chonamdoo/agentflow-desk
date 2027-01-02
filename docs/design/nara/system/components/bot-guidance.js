const BotGuidance = (() => {
  const samples = {
    ready:{ label:"매번 확인" },
    paused:{ label:"봇 일시 정지", paused:true },
    empty:{ label:"예약 없음", empty:true },
    readOnly:{ label:"보기 전용", readOnly:true },
    hold:{ label:"자동 작업 잠김", hold:true },
    failed:{ label:"기준 변경 거절", failed:true },
  };
  const cases = new Set(["action565","action566","action567"]);
  function Notice({ sample = samples.ready, onSettings, onPermissions, onRoutines, onDismiss, onStart, onConnect, onChange }) {
    const h = React.createElement;
    const [changed,setChanged] = React.useState(false);
    const [failed,setFailed] = React.useState(false);
    const onboarding = !!onStart;
    const locked = sample.readOnly || sample.hold;
    const link = (label,id,onClick,options={}) => onClick && h(Button,{"data-testid":id,onClick,...options},label);
    const navigate = (title,id,onClick) => onClick && h(SettingRow,{title,onClick,trigger:{"data-testid":id}});
    return h("section",{ className:"unit botGuide", "data-part":"bot-guidance", "data-testid":"bot-setup-guidance" },
      h("div",{className:"between"},
        h("h3",null,onboarding ? "다음 단계 안내" : sample.paused ? "봇이 일시 정지됐어요" : "현재 확인 기준"),
        onDismiss && h(Button, { icon:or, title:"닫기", "data-testid":"bot-onboarding-dismiss-btn", onClick:onDismiss })),
      h("p",{role:"status"},onboarding ? "대화를 시작하거나 외부 연결과 예약을 확인하세요." :
        sample.paused ? "봇 설정에서 다시 시작할 수 있어요." : changed ? "위험할 때만 확인" : "매번 확인"),
      locked && h("p",{className:"modeNote"},sample.hold ? "자동 작업이 잠겨 있어 변경할 수 없어요." : "보기 전용으로 연결했어요."),
      failed && h("p",{role:"alert",className:"negative"},"확인 기준을 바꾸지 못했어요. 기존 설정을 다시 불러왔어요."),
      h("div",{className:"guideLinks"},
        navigate("외부 연결","bot-onboarding-connect-btn",onConnect),
        !sample.empty && navigate(onboarding?"예약 설정":"예약 확인","bot-guidance-routines-btn",onRoutines),
        navigate("확인 기준","bot-guidance-permissions-btn",onPermissions),
        navigate(sample.paused ? "봇 설정에서 관리" : "봇 설정 열기","bot-guidance-settings-btn",onSettings)),
      onboarding && link("바로 대화 시작","bot-onboarding-start-chat-btn",onStart,{ className:"primary" }),
      !onboarding && !sample.paused && !changed && link("위험할 때만 확인 켜기","bot-quick-enable-draft-btn",()=>{
        if (sample.failed) setFailed(true);
        else { setChanged(true); onChange?.(); }
      }, { className:"textAction", "data-priority":"primary", disabled:locked }));
  }
  function Panel({ sample, inspector=false, approval }) {
    const h = React.createElement;
    const [tab,select] = React.useState(inspector?"overview":"");
    const [quick,enable] = React.useState(approval==="risky");
    const panel = React.useRef(null);
    const open = id => {
      select(id);
      requestAnimationFrame(()=>{
        const focus = panel.current?.querySelector('[aria-selected=true]');
        focus?.focus({preventScroll:true});
        panel.current?.scrollIntoView({ block:"nearest" });
      });
    };
    const tabs = { overview:"기본",confirm:"확인 기준",...(!sample.empty ? {settings:"예약"} : {}) };
    const ids=Object.keys(tabs);
    return h("div",{className:"guideExample"},
      !inspector && h(Notice,{sample,onChange:()=>enable(true),onSettings:()=>open("overview"),onPermissions:()=>open("confirm"),onRoutines:()=>open("settings")}),
      tab && h("section",{className:"unit botGuide",ref:panel,"aria-label":"봇 설정","data-part":"bot-guide-target"},
        !inspector && h("h3",null,"봇 설정"),
        h("div",{className:"bar",role:"tablist","aria-label":"설정 패널 탭"},
          ids.map((id,index)=>h(Button,{key:id,role:"tab","aria-selected":tab===id,tabIndex:tab===id?0:-1,
            onKeyDown:event=>{
              const at={ArrowRight:index+1,ArrowLeft:index-1,Home:0,End:ids.length-1}[event.key];
              if (at==null) return;
              event.preventDefault();
              open(ids[(at+ids.length)%ids.length]);
            },active:tab===id,onClick:()=>open(id)},tabs[id]))),
        h("div",{ role:"tabpanel", "aria-label":tabs[tab], "data-testid":"inspector-panel-"+({overview:"overview",confirm:"permissions",settings:"routines"})[tab]},
          tab==="overview" && h(SettingRow,{title:"봇 상태",sub:sample.paused?"일시 정지":sample.readOnly?"보기 전용":"활성"}),
          tab==="confirm" && h("p",null,approval==="direct"?"허용된 범위에서 바로 실행해요.":quick?"위험한 동작을 실행하기 전에 확인을 요청해요.":"동작을 실행할 때마다 확인을 요청해요."),
          tab==="settings" && h("details",{open:true},h("summary",null,"예약"),h("p",null,"평일 오전 10시 · 미납 확인")))));
  }
  function Example() {
    const key = urlParams.get("guideCase");
    return React.createElement(Panel,{ sample:samples[Object.hasOwn(samples,key) ? key : "ready"] });
  }
  return { cases, samples, Notice, Panel, Example };
})();
