const NaraAccounts = (() => {
  const cases = {
    multi:{row:1103,label:"여러 계정"},
    disconnected:{"label":"고른 계정 연결 끊김","notice":"고른 계정의 연결이 끊겼어요. 다시 로그인하거나 다른 계정을 골라 주세요.","detail":"다시 로그인","row":1151},
    removed:{"label":"고른 계정 삭제","notice":"선택한 계정을 찾을 수 없어요. 다른 계정을 골라 주세요.","detail":"삭제됨","row":1151},
    paused:{"label":"고른 계정 사용 중지","notice":"선택한 계정은 사용할 수 없어요. 다른 계정을 골라 주세요.","detail":"사용 중지","row":1151},
    changed:{"label":"다른 곳에서 계정 변경","notice":"사용 중인 계정이 바뀌었어요. 현재 계정을 확인하고 다시 골라 주세요.","row":1151},
    busy:{"label":"작업 중 전환 잠금","notice":"작업이 끝난 뒤 계정을 바꿀 수 있어요.","detail":"","locked":true,"row":1151},
    offline:{"label":"서버 연결 끊김","notice":"연결이 끊겨 계정을 바꿀 수 없어요. 연결 후 다시 열어 주세요.","detail":"","locked":true,"row":1151},
    single:{row:1104,label:"한 계정"},
    collision:{row:1104,label:"이름 겹침"},
    unknown:{row:1105,label:"계정 미확인"},
    noAccount:{row:1295,label:"연결할 계정 없음"},
    host:{row:1106,label:"서버 기본 로그인"},
    hostLegacy:{row:1106,label:"서버 기본 · 이전 버전"},
    hostSingle:{row:1107,label:"서버 기본만"},
  };
  const views = { closed:{label:"입력창"}, "1":{label:"모델 선택"}, add:{label:"계정 추가"} };
  const keys = ["codex","claude","agy","grok"];
  const services = () => keys.map((id,i)=>({id,name:providerNames[i],models:providerModels[i],i}));
  const sample = (i,n,alias,balance) => ({id:keys[i].slice(0,2)+"-"+n,alias,balance});
  const initial = (example=urlParams.get("acctCase")) => {
    const key = Object.hasOwn(cases,example) ? example : "multi";
    const clash = key==="collision";
    const accounts = [
      [sample(0,1,clash?"업무-모바일개발팀":"기본","5시간 72% 남음"),sample(0,2,clash?"업무-결제정산팀":"업무","주간 48% 남음")],
      [sample(1,1,"기본","5시간 86% 남음"),sample(1,2,"Eddie","주간 32% 남음")],
      [sample(2,1,"연구","오늘 61% 남음")],
      [sample(3,1,"업무","주간 80% 남음")],
    ].map(list=>list.slice(0,["hostSingle","noAccount"].includes(key)?0:["single","host","hostLegacy"].includes(key)?1:list.length));
    const {i,id,models} = services().find(item=>item.id===urlParams.get("acctProvider")) || services()[0];
    const host = ["host","hostLegacy","hostSingle"].includes(key);
    const account = {
      id:key==="hostLegacy"?"default:"+id:host||key==="unknown"||!accounts[i].length?null:accounts[i][key==="multi" && accounts[i].length>1?1:0].id,
      hostLoginInUse:host && key!=="hostLegacy",
    };
    const restriction = cases[key].notice ? cases[key] : null;
    const pending = restriction && accounts[i].length>1 ? accounts[i][1].id : null;
    if (pending && key==="removed") accounts[i].splice(1,1);
    return {accounts,choice:{i,x:models[0],account,modes:[]},restriction,pending};
  };
  const active = () => urlParams.has("accountBadge");
  const opening = () => active() && ["1","add"].includes(urlParams.get("acctOpen"));
  const h = (...args) => React.createElement(...args);
  const test = key => ({"data-testid":"nara-acct-"+key});
  const idOf = choice => choice.i+"/"+(choice.account?.id || (choice.account?.hostLoginInUse?"@":"?"));
  function describe(choice,accounts) {
    const {i,x,account:{id,hostLoginInUse}} = choice;
    const selected = NaraAccountName.badges(accounts[i]).find(a=>a.id===id);
    const host = !selected && (id==="default:"+keys[i] || (id==null && hostLoginInUse===true));
    const single = host ? !accounts[i].length : selected && accounts[i].length===1;
    const type = single?"single":selected?"multi":host?"host":"unknown";
    const name = single?"":selected?accounts[i].length>1?selected.alias:"":host?"서버 기본 로그인":"계정 미확인";
    const badge = single?"":host?"@":!selected?"?":selected.badge;
    const label = [x,name].filter(Boolean).join(" · ");
    const info = type==="unknown"?{available:[],enabled:[],state:""}:ModelModes.modeSet(choice);
    return {selected,type,badge,label,info,summary:providerNames[i]+" · "+label};
  }
  function Badge({ i, type, badge, code }) {
    return h("span",{className:"naraAcctIconWrap","aria-hidden":true},
      h(ProviderLogo,{i,n:19}),badge && h("span",{className:"naraAcctCornerBadge","data-badge-kind":type,...test(code)},badge));
  }
  function Trigger({ choice, phone, onOpen, disabled, accounts, more }) {
    const { type,badge,label,info,summary } = describe(choice,accounts);
    const current = info.enabled.length || info.available.length ? " · "+ModelModes.summary(info) : "";
    if(more)return h(SettingRow,{title:"모델과 계정 선택",sub:summary+current,
      art:h(Badge,{i:choice.i,type,badge,code:"corner-badge"}),onClick:onOpen,
      trigger:{...test("trigger"),disabled,"aria-haspopup":"dialog","aria-label":"모델과 계정 선택 · "+summary+current,"data-part":"model-mode"}});
    return h(Button,{ className:"model modePicker naraAcctTrigger",...test("trigger"),"data-part":"model-mode",
      "aria-haspopup":"dialog",title:"모델과 계정 선택 · "+summary+current,onClick:onOpen,disabled },
      h(Badge,{i:choice.i,type,badge,code:"corner-badge"}),
      !phone && h(NaraText,{className:"naraAcctTriggerLabel",...test("trigger-label")},label),
      h(ModelModes.Mark,{info,compact:phone}),!phone && h(Er,{size:14}));
  }
  function Add({i,accounts,cancel,save}) {
    const [login,setLogin]=React.useState(()=>x1(i));
    const service=login.provider;
    const rows=React.useMemo(()=>accounts.map(list=>list.map(row=>[row.alias,"구독",null,"","",0,row.email||row.id+"@example.com"])),[accounts]);
    const select=React.useCallback(value=>{if(value)setLogin(value);else cancel()},[cancel]);
    NaraAccountFlow.useLogin(login,select,rows,false);
    const list=accounts[service];
    const result=NaraAccountName.validate(login.alias,list.map(row=>row.alias));
    const preview=result.ok?sample(service,list.length+1,result.name,"사용량 미확인"):null;
    const marker=preview && NaraAccountName.badges([...list,preview]).at(-1).badge;
    const selector=h(NaraControls.Label,null,"서비스",h(NaraControls.Select,{...test("service"),value:keys[service],
      disabled:["waiting","verifying"].includes(login.phase),onChange:event=>setLogin(x1(keys.indexOf(event.target.value)))},
      services().map(({id,name})=>h(NaraControls.Option,{key:id,value:id},name))));
    return h(eT,{login,setLogin:select,selector,accounts:rows[service],n:providerNames[service],cancel,
      badge:marker?"아이콘에 표시할 글자 · "+marker:undefined,
      onVerified:(name,email)=>save(service,{...preview,alias:name,email})});
  }
  function Panel({ currentModel, choose, dismiss, library }) {
    const [store,updateStore]=library;
    const { accounts }=store;
    const activeChoice=currentModel?.account?currentModel:store.choice;
    const access=NaraAccountFlow.access();
    const locked = Boolean(store.restriction?.locked);
    const [interrupted,hold]=React.useState(Boolean(store.restriction && (!store.visited || locked)));
    const [draft,update]=React.useState(()=>interrupted && store.pending ?
      {...activeChoice,account:{id:store.pending},modes:[]} : activeChoice);
    const [adding,setAdd]=React.useState(access.manage && !locked && !store.visited && urlParams.get("acctOpen")==="add");
    const [query,setQuery]=React.useState("");
    const [added,setAdded]=React.useState(false);
    const [detail,setDetail]=React.useState(false);
    const current=describe(activeChoice,accounts);
    const pending=describe(draft,accounts);
    const same=choice=>idOf(choice)===idOf(activeChoice) && choice.x===activeChoice.x;
    const dirty=!interrupted && pending.type!=="unknown" && (!same(draft) || pending.info.enabled.join()!==current.info.enabled.join());
    const move=choice=>{
      if(locked)return;
      hold(false);
      setQuery("");
      setAdded(false);
      setDetail(false);
      update(same(choice)?activeChoice:{...choice,modes:[]});
    };
    const switchTo=(i,id)=>move({i,x:i===draft.i?draft.x:providerModels[i][0],account:{id}});
    const save=(i,item)=>{
      updateStore({...store,accounts:accounts.map((list,n)=>n===i?[...list,item]:list)});
      if(access.choose)switchTo(i,item.id);
      setAdd(false);
      setAdded(true);
    };
    const leave=()=>updateStore(now=>({...now,visited:true}));
    const close=()=>{leave();dismiss()};
    const switchMode=choice=>{if(!interrupted){leave();choose(choice)}};
    const apply=()=>{if(dirty){leave();choose({...draft,modes:pending.info.enabled})}};
    const shown=services().flatMap(({id,i,name})=>NaraAccountName.badges(accounts[i]).map(item=>{
      const selected=draft.i===i && draft.account.id===item.id;
      const reason = !access.choose && (i!==activeChoice.i||item.id!==activeChoice.account.id) ? "보기 전용" : item.id===store.pending ? store.restriction?.detail : "";
      const title=[name,item.alias,reason].filter(Boolean).join(" · ");
      return h(Button,{key:id+"/"+item.id,...test("rail-"+id+"-"+item.id),className:"naraAcctRailBtn",
        "aria-pressed":selected,title,disabled:locked||Boolean(reason),onClick:()=>{if(interrupted||!selected)switchTo(i,item.id)}},
        h(Badge,{i,badge:item.badge,code:"rail-badge-"+id+"-"+item.id,type:"multi"}),
        h(NaraText,{className:"naraAcctRailText",policy:"preview"},title));
    }));
    const match=query.trim().toLowerCase();
    const list=providerModels[draft.i].flatMap((model,index)=>{
      const selected=model===draft.x;
      const value=selected?draft:{...draft,x:model,modes:[]};
      const {info}=describe(value,accounts);
      if (!ModelModes.matches(value,providerNames[value.i],match,info))return [];
      return h(SettingRow,{key:model,title:model,titlePolicy:"label",next:!selected&&info.available.length>0,trigger:{disabled:interrupted,...test("model-"+keys[draft.i]+"-"+index),"aria-pressed":selected},
        sub:info.available.length?h(ModelModes.Mark,{info,showAvailable:!selected}):null,
        onClick:()=>{if(!selected)move(value);if(pending.type!=="unknown" && info.available.length)setDetail(true)}},
        selected && h(Tr,{size:16,"aria-label":"선택한 모델"}));
    });
    const setup=()=>{
      const page=window.parent;
      const target=new URL("Nara-설정-비교.html",page.location.href);
      const query=new URLSearchParams(page.location.search);
      for(const key of ["platform","device","layout","theme","size"])if(query.has(key))target.searchParams.set(key,query.get(key));
      const mobile=query.get("platform")==="phone"||query.get("platform")==="mobileWeb";
      target.searchParams.set("screen",mobile?"prefs":"accounts");
      target.searchParams.set("accountSetup","empty");
      if(mobile)target.searchParams.set("pref",query.get("device")==="web"||query.get("platform")==="mobileWeb"?"accounts":"profile");
      page.location.assign(target.href);
    };
    const missing=!shown.length&&pending.type==="unknown";
    const show = current.info.enabled.length?" · "+ModelModes.summary(current.info):"";
    const next = pending.info.enabled.length?" · "+ModelModes.summary(pending.info):"";
    return h(ModalDialog,{cls:"other accountOptions",label:adding?"계정 추가":"모델과 계정 선택",dismiss:close,
      trigger:test("backdrop")},
      h("div",{className:"modalhead",...test("dialog")},
        h("h2",null,adding?"계정 추가":"모델과 계정 선택"),
        h("span",{className:"grow"}),
        h(Button,{icon:or,title:"닫기",...test("close"),onClick:close})),
      h("div",{className:"otherbody"},
        adding ? h(Add,{i:draft.i,accounts,cancel:()=>setAdd(false),save}) :
        missing ? h("div",{className:"modeEditor","data-part":"account-model-options","data-case":"no-account"},
          h("div",{className:"modeEditorBody"},
            h(SettingRow,{title:"연결된 계정이 없어요",sub:"설정에서 계정을 연결하면 쓸 수 있는 모델이 여기에 표시돼요.",next:false})),
          h(FormActions,null,h(Button,{...test("cancel"),onClick:close},"취소"),
            h(Button,{"data-testid":"model-picker-setup-shortcut",className:"primary",onClick:setup},"설정 열기"))) :
        detail ? h(ModelModes.Editor,{choice:draft,previous:activeChoice,accounts:[],onBack:()=>setDetail(false),
          onApply:switchMode,accountLabel:pending.selected?.alias || (pending.type==="host"?"서버 기본 로그인":"")}) :
        h("div",{className:"modeEditor","data-part":"account-model-options"},
          h("div",{className:"modeEditorBody"},
            h("div",{className:"naraAcctSummaryRow",...test("current-summary")},
              h("strong",null,"사용 중"),h(Badge,{i:activeChoice.i,type:current.type,badge:current.badge,code:"active"}),
              h("span",null,current.summary+show)),
            h("div",{className:"naraAcctBody"},
              h("div",{className:"naraAcctRail",role:"group","aria-label":"제공자와 계정"},
                shown.length?shown:h("span",{className:"naraAcctNotice",...test("empty-rail")},"등록한 계정이 없어요."),
                access.manage?h(Button,{className:"naraAcctAdd",...test("add"),disabled:locked,onClick:()=>setAdd(true)},"계정 추가"):h("span",{className:"naraAcctNotice"},"계정 관리는 소유자 권한이 필요해요.")),
              h("div",{className:"naraAcctCol"},
                h("div",{className:"naraAcctColHead"},providerNames[draft.i],pending.selected?" · "+pending.selected.alias:""),
                pending.type==="host" && h("div",{className:"naraAcctNotice",role:"status",...test("host-notice")},"서버 기본 로그인으로 대화 중이에요. 프로젝트 기본 계정과는 별개예요."),
                !interrupted && pending.type==="unknown" && h("div",{className:"naraAcctNotice",role:"status",...test("unknown-notice")},"계정을 확인할 수 없어요. 사용할 계정을 골라 주세요."),
                h(SearchInput,{value:query,set:setQuery,hint:"모델 또는 모드 검색",...test("search")}),
                h("div",{className:"modeList naraAcctList",role:"group","aria-label":"모델 목록"},
                  list.length?list:h("p",{className:"modeNote",role:"status"},"일치하는 모델이 없어요.")),
                !interrupted && pending.selected && h("span",{className:"naraAcctBalance"},pending.selected.balance))),
            dirty && !same(draft) && current.info.enabled.length>0 && h("p",{className:"modeNote"},"기존 모드가 새 계정이나 모델에 자동으로 적용되지는 않아요.")),
          h("div",{className:"naraAcctPending",...test("preview-status"),role:interrupted?"alert":"status"},
            interrupted?store.restriction.notice:dirty?(added?"계정을 추가했어요. ":"")+"적용할 선택 · "+pending.summary+next:""),
          h(FormActions,null,h(Button,{...test("cancel"),onClick:close},"취소"),
            h(Button,{...test("apply"),className:"primary",disabled:!dirty,onClick:apply},"적용")))));
  }
  return { cases, views, initial, active, opening, Trigger, Panel };
})();
