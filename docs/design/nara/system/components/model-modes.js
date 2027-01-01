const ModelModes = (() => {
  const cases = {
    fast: ["Fast 사용 중", 0, 0, "fast"],
    fastOff: ["Fast 사용 가능", 0, 0],
    ultra: ["Ultracode 사용 중", 1, 0, "ultracode"],
    ultraOff: ["Ultracode 사용 가능", 1, 0],
    list: ["모델 목록", 0, 0, "fast", "list"],
    speed: ["응답 속도 선택", 0, 0, "fast", "detail"],
    workflow: ["자동 작업 분담 선택", 1, 0, "ultracode", "detail"],
    multiple: ["두 옵션을 함께 지원", 1, 1, "fast+ultracode", "detail"],
    basic: ["추가 모드 없음", 0, 2, "", "detail"],
    checking: ["지원 확인 중", 0, 0, "", "detail"],
    denied: ["사용 권한 없음", 0, 0, "", "detail"],
    failed: ["지원 확인 실패", 1, 0, "", "detail"],
    disabled: ["선택했던 모드 사용 불가", 0, 0, "", "detail"],
    changing: ["기존 모드가 켜진 채 다른 모델 선택", 0, 0, "fast", "change"],
  };
  const modes = {
    fast: { label: "Fast", icon: "modeSpeed", description: "응답을 더 빨리 받아요. 사용량이 더 차감될 수 있어요." },
    ultrafast: { label: "Ultrafast", icon: "modeSpeed", description: "가장 빠른 속도를 써요. Fast보다 사용량이 더 차감될 수 있어요." },
    ultracode: { label: "Ultracode", icon: "modeTeam", description: "필요할 때 여러 작업으로 나눠 진행해요. 사용량이 늘 수 있어요." },
  };
  const status = {
    checking: ["확인 중", "이 계정에서 쓸 수 있는 모드를 확인하고 있어요."],
    denied: ["권한 필요", "이 계정에서는 추가 모드를 켤 수 없어요. 다른 계정을 선택하거나 기본으로 사용하세요."],
    failed: ["확인 실패", "지원 정보를 불러오지 못했어요. 다시 확인하거나 기본으로 사용하세요."],
    disabled: ["사용 중단", "이전에 선택한 모드를 더 이상 쓸 수 없어요. 다음 메시지부터 기본으로 보냅니다."],
  };
  const examples = [
    [["fast"],[],[]],
    [["ultracode"],[],[]],
    [[],[],[]],
    [[],[]],
  ];
  const example = key => Object.hasOwn(cases, key) ? key : "";
  const current = () => example(urlParams.get("modeCase"));
  const fixture = key => {
    const [, i, pos, active = ""] = cases[example(key) || "fastOff"];
    return { i, x: providerModels[i][pos], email: "personal@example.com", modes: active.split("+").filter(Boolean) };
  };
  const same = (a,b) => Boolean(a && b && a.i === b.i && a.x === b.x &&
    a.account?.id === b.account?.id && a.account?.hostLoginInUse === b.account?.hostLoginInUse &&
    (a.email || "personal@example.com") === (b.email || "personal@example.com"));
  const mobile = () => {
    const catalog = urlParams.get("platform");
    if (catalog) return ["ios","android","mobileWeb"].includes(catalog);
    const platform = urlParams.has("phone") ? "phone" : urlParams.has("web") ? "web" : "mac";
    return NaraLayout.mobileSize(platform,innerWidth,innerHeight,NaraLayout.measure());
  };
  const title = (id,narrow=mobile()) => (narrow && ({
    ultra:"Claude · 입력창", ultraOff:"Claude · 입력창", workflow:"Claude · 계정 선택", multiple:"Claude · 응답 속도"
  })[id]) || cases[id][0];
  const modeSet = (choice, key = current()) => {
    if (!choice) return { available: [], enabled: [], state: "" };
    const sample = fixture(key);
    const matching = same(choice,sample);
    const state = matching && !choice.refreshed && !choice.acknowledged && Object.hasOwn(status,key) ? key : "";
    const index = providerModels[choice.i]?.indexOf(choice.x) ?? -1;
    const options = examples[choice.i]?.[index] || [];
    const allowed = state || choice.acknowledged && matching && key === "disabled" ? [] : matching && key === "multiple" ? ["fast","ultracode"]
      : matching && key === "speed" ? ["fast","ultrafast"] : options;
    const available = allowed.filter(id=>id!=="ultracode" || !mobile());
    return { available, state, enabled: available.filter(id => choice.modes?.includes(id)),
      hidden:allowed.filter(id=>!available.includes(id)) };
  };
  const names = ids => ids.map(id => modes[id].label).join(" · ");
  const summary = ({ available, enabled, state, hidden }) => state ? status[state][0] : enabled.length
    ? names(enabled) + " 사용 중" : available.length ? names(available) + " 사용 가능" : hidden?.length ? "" : "기본";
  const matches = (choice,provider,term,info=modeSet(choice)) =>
    [choice.x,provider,names(info.available)].join(" ").toLowerCase().includes(term.trim().toLowerCase());
  function Icon({ id, size = 15 }) {
    const h = React.createElement;
    return h("svg", { width:size, height:size, viewBox:"0 0 24 24", "aria-hidden":true, fill:"none",
      stroke:"currentColor", strokeWidth:1.8, strokeLinecap:"round", strokeLinejoin:"round" },
      h("path",{ d:NaraIcons.paths[modes[id]?.icon || id] }));
  }
  function Mark({ info, compact, showAvailable }) {
    const h = React.createElement;
    const { state, enabled, available } = info;
    const ids = showAvailable ? available : enabled.length ? enabled : available;
    const label = state ? status[state][0] : names(ids);
    if (!label) return null;
    const active = enabled.length > 0;
    return h("span",{ className:"modeMark", "data-part":"mode-mark", "data-active":active,"data-count":ids.length,
      "data-status":state || (active ? "enabled" : "available"), title:summary(info) },
      state ? h(Icon,{id:state === "checking" ? "ring" : "info"})
        : ids.map(id => h(Icon,{id,key:id,size:compact ? 17 : 15})),
      h("span",{className:"modeName"},label),
      active && h("span",{className:"modeCheck","aria-hidden":true},h(Tr,{size:13})));
  }
  function Trigger({ choice, phone, onOpen, bot, title, disabled, sample, library, more }) {
    if(library?.[0] && choice?.account)return React.createElement(NaraAccounts.Trigger,{choice,phone,onOpen,disabled,more,accounts:library[0].accounts});
    const h = React.createElement;
    const info = modeSet(choice,sample);
    const model = title || choice?.x || "모델 선택";
    const label = ["모델 선택", model, summary(info)].filter(Boolean).join(" · ");
    if(more)return h(SettingRow,{title:"모델 선택",sub:[model,summary(info)].filter(Boolean).join(" · "),
      art:h(ProviderLogo,{i:choice?.i??0,n:18}),onClick:onOpen,
      trigger:{disabled,"aria-haspopup":"dialog","aria-label":label,"data-part":"model-mode"}});
    return h(Button,{className:phone ? "model handoffPicker modePicker" : "model modePicker", "data-part":"model-mode",
      "aria-haspopup":"dialog", title:label, disabled, onClick:onOpen },
      !phone && bot && h(NaraText,{ className:"modeBot" },bot),
      phone && !info.enabled.length && !info.available.length && !info.state && h(ProviderLogo,{ i:choice?.i ?? 0, n:18 }),
      !phone && h(NaraText,{ className:"modeModel smallhide cut" },(bot ? " · " : "") + model),
      h(Mark,{info,compact:phone}), !phone && h(Er,{ size:14 }));
  }
  function Hint({ choice, currentModel, provider, sample }) {
    const h = React.createElement;
    const match = currentModel && choice.i === currentModel.i && choice.x === currentModel.x;
    const info = modeSet(match ? currentModel : choice, sample);
    return h("span",{className:"modeHint"},provider, h(Mark,{info,showAvailable:!match}),
      info.enabled.length > 0 && h("span",{className:"modeNow"},"사용 중"));
  }
  function Editor({ choice, accounts, previous, onBack, onApply, sample = current(), accountLabel }) {
    const h = React.createElement;
    const [pending, setPending] = React.useState(choice);
    const [retrying, setRetrying] = React.useState(false);
    const [resolved, setResolved] = React.useState(false);
    const panel = React.useRef(null);
    const base = modeSet(pending,sample);
    const info = retrying ? { ...base, state:"checking" } : modeSet(resolved ? {...pending, refreshed:true} : pending,sample);
    const change = next => {
      const original = same(next,previous) ? previous : next;
      setPending(original);
      setResolved(false);
      setRetrying(false);
    };
    React.useLayoutEffect(() => {
      const scroller = panel.current.closest(".otherbody");
      if (scroller) scroller.scrollTop = 0;
    }, []);
    React.useEffect(() => {
      if (!retrying) return;
      const timer = window.setTimeout(() => { setResolved(true); setRetrying(false); }, 650);
      return () => window.clearTimeout(timer);
    },[retrying]);
    const { available, state, enabled, hidden = [] } = info;
    const keep = same(pending,previous) ? hidden.filter(id=>previous.modes?.includes(id)) : [];
    const speeds = available.filter(id => id !== "ultracode");
    const workflow = available.includes("ultracode");
    const prior = modeSet(previous,sample).enabled;
    const switching = !same(pending,previous) && prior.length > 0;
    const active = speeds.find(id => enabled.includes(id));
    const setMode = (id, on) => {
      const others = enabled.filter(item => (id === "ultracode") !== (item === "ultracode"));
      setPending({...pending,modes:on ? [...others,id] : others});
    };
    const labels = accounts.map(item=>item[0]);
    const account = Math.max(0,accounts.findIndex(item=>item[6] === pending.email));
    const description = status[state]?.[1];
    return h("div",{ className:"modeEditor", ref:panel, "data-part":"mode-options", "data-state":state || "ready" },
      h("div",{className:"modeEditorBody"},
      h("div",{className:"line modeHeading"},
        onBack && h(Button,{icon:rr,title:"모델 목록",onClick:onBack}),
        h(ProviderLogo,{i:pending.i,n:19}),h(NaraText,{as:"strong"},pending.x)),
      accountLabel && h(SettingRow,{title:"계정",sub:accountLabel}),
      labels.length > 0 && h(SettingRow,{title:"계정",titlePolicy:"label"},labels.length>1
        ? h(SelectField,{list:labels,index:account,label:"사용 계정",set:index=>change({i:pending.i,x:pending.x,email:accounts[index][6]})})
        : h(NaraText,{policy:"value"},labels[0])),
      switching && h("p",{className:"modeNote",role:"status"},names(prior)+" 설정은 새 모델과 계정에 이어지지 않아요."),
      description && h("div",{className:"modeNote",role:"status","aria-live":"polite"},
        description, state === "failed" && h(InlineActions,{kind:"retry",onPrimary:()=>setRetrying(true)})),
      !state && !hidden.length && !available.length && h("p",{className:"modeNote"},"이 모델은 추가 모드 없이 기본으로 사용해요."),
      speeds.length === 1 && h(SwitchRow,{label:modes[speeds[0]].label,sub:modes[speeds[0]].description,
        on:!!active,update:on=>setMode(speeds[0],on)}),
      speeds.length > 1 && h(React.Fragment,null,
        h(SettingRow,{title:"응답 속도",titlePolicy:"label"},
          h(SelectField,{label:"응답 속도",list:["기본",...speeds.map(id=>modes[id].label)],index:speeds.indexOf(active)+1,
            set:index=>setMode(speeds[index-1] || speeds[0],index>0)})),
        h("p",{className:"modeNote",role:"status"},active ? modes[active].description : "선택한 속도에 따라 사용량이 달라져요.")),
      workflow && h(SwitchRow,{label:modes.ultracode.label,sub:modes.ultracode.description,
        on:enabled.includes("ultracode"),update:on=>setMode("ultracode",on)}),
      ),
      h(FormActions,null,
        h(Button,{ className:"primary", "data-mode-apply":true, disabled:state === "checking",
          onClick:()=>onApply({...pending, modes:[...enabled,...keep], acknowledged:pending.acknowledged || state === "disabled", refreshed:resolved || pending.refreshed}) },
        !enabled.length && (state || switching) ? "기본으로 사용" : "적용")));
  }
  function Picker({ accounts, values, project, currentModel, choose, children }) {
    const h = React.createElement;
    const sample = current();
    const action = cases[sample]?.[4];
    const [detail, setDetail] = React.useState(() => currentScreen==="chooseAccount" && accounts[2]?.length
      ? {i:2,x:providerModels[2][0],email:accounts[2][j1(values,accounts,2,project,0)]?.[6] || accounts[2][0][6]} :
      action === "detail" ? currentModel : action === "change" ? fixture("ultraOff") : null);
    const [query, setQuery] = React.useState("");
    const open = target => {
      const list = accounts[target.i];
      if (!list?.length) return;
      if (currentModel?.i === target.i && currentModel.x === target.x) {
        setDetail(currentModel);
        return;
      }
      const email = list[j1(values,accounts,target.i,project,0)]?.[6] || list[0][6];
      setDetail({...target,email});
    };
    if (detail) return h(Editor,{ choice:detail,accounts:accounts[detail.i] || [],previous:currentModel,
      onBack:()=>setDetail(null),onApply:choose });
    const match = query.trim().toLowerCase();
    const list = Mo(values).flatMap((_,i)=>!accounts[i]?.length ? [] :
      bd(values,i).map(x=>({i,x})).filter(item=>matches(item,Qa(values,i),match)));
    return h("div",{className:"modeList","data-part":"model-options"},
      h(SearchInput,{ value:query,set:setQuery,hint:"모델 또는 모드 검색" }),
      !list.length && h("p",{role:"status"},match ? "일치하는 모델이 없어요." : "연결한 계정에서 쓸 수 있는 모델이 없어요."),
      list.map(item=>{
        const selected = currentModel?.i === item.i && currentModel.x === item.x;
        return h(SettingRow,{ key:item.i+"-"+item.x,trigger:{"aria-current":selected ? "true" : undefined,"data-model":item.x},
          title:item.x,titlePolicy:"label",sub:h(Hint,{choice:item,currentModel,provider:Qa(values,item.i)}),
          art:h(ProviderLogo,{ i:item.i,n:19 }),onClick:()=>open(item) },
          selected && h(Tr,{size:16,"aria-label":"선택한 모델"}));
      }),children);
  }
  const openPicker = () => NaraAccounts.opening() || Boolean(cases[current()]?.[4]);
  return { cases, modes, mobile, title, current, openPicker, fixture, modeSet, summary, matches, Trigger, Mark, Hint, Editor, Picker };
})();
