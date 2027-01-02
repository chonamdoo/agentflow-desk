const SkillSelection=(()=>{
  const h=(...args)=>React.createElement(...args);
  const {items,itemName,identity,source}=SkillAccess;
  const catalog=["local","write","check","rules","long","design","diagnose"];
  const message="지난달 고객 의견을 요약하고 안내문을 작성해 줘.";
  const pins=model=>model.context.pins??model.sample.pins??[];
  const draftText=sample=>sample?.composer&&!sample.emptyDraft&&!sample.sent?(sample.prefix||"")+message:"";
  function useSession(network){
    const active=flowExample?.sample.composer;
    const example=NaraFlows.useCase(AgentSkills,active?flowExample.key:"draft");
    const same=network.conversation[0]===defaultThreadTitle&&network.project[0]===0;
    const selection=React.useState(active&&flowExample.sample.open||false);
    const [open,show]=selection;
    React.useEffect(()=>{
      if(!active||same)return;
      show(false);
      example.go("pickSwitch",{pins:[]});
    },[active,same]);
    return active&&same?{...example,open,show,blocked:network.blocked,draft:network.shared,write:network.share}:null;
  }
  const keysInOrder=(values)=>[...new Set(values)];
  function selectionFor(text,selected){
    const match=text.match(/^\s*\/skill:([^ \t\r\n\f\v]*)[ \t\r\n\f\v]*/);
    const first=match && catalog.find(k=>items[k][3]===match[1]);
    const rest=match?text.slice(match[0].length):text;
    const chosen=keysInOrder(first?[first,...selected]:selected);
    const invalid=Boolean(match&&!first);
    const more=Boolean(match&&rest.startsWith("/skill:"));
    const duplicate=first&&selected.includes(first);
    const note=invalid?"이 스킬을 확인할 수 없어요. 이름을 고치거나 첫 명령을 지워 주세요.":
      more?"첫 명령만 지정했어요. 나머지는 목록에서 추가해 주세요.":
      duplicate?"입력한 명령과 고른 항목이 같아 한 번만 요청해요.":
      first?"첫 명령의 스킬을 먼저 요청해요.":"";
    return {first,chosen,invalid,more,note,rest};
  }
  const direct=(text,selected)=>selectionFor(text,selected).chosen;
  function Picker({model,onCancel,apply,initial=pins(model)}){
    const {sample}=model;
    const [choices,set]=React.useState(initial);
    const [query,search]=React.useState(sample.query||"");
    const {chosen,first}=selectionFor(model.draft??draftText(sample),choices);
    const [page,move]=React.useState(sample.page||0);
    const visible=catalog.filter(id=>items[id].join(" ").toLocaleLowerCase().includes(query.toLocaleLowerCase().trim()));
    const perPage=4;
    const reset=()=>{search("");move(0)};
    const toggle=id=>set(before=>before.includes(id)?before.filter(k=>k!==id):[...before,id]);
    const actions=h(NaraFlows.Actions,{items:[["취소","cancel"],[chosen.length?chosen.length+"개 적용":"지정 없이 계속","apply"]],
      go:key=>key==="cancel"?onCancel():apply(choices)});
    const list=h("div",{className:"flowLines skillChoices"},
      h(SearchInput,{value:query,set:q=>{search(q);move(0)},hint:"이름과 설명 검색"}),
      h("small",{className:"flowNote",role:"status"},chosen.length?
        "선택 순서 · "+chosen.map((id,i)=>(i+1)+". "+itemName(id)).join(" · "):"한 번의 요청에 여러 개를 고를 수 있어요."),
      first&&h("small",{className:"flowNote"},itemName(first)+"는 입력한 명령으로 지정했어요. 빼려면 입력창에서 첫 명령을 지워 주세요."),
      visible.length?h("div",{className:"unit"},visible.slice(page*perPage,(page+1)*perPage).map(id=>
        h(NaraControls.Label,{key:id,className:"flowOption skillChoice"},
          h(NaraControls.Input,{type:"checkbox","data-id":id,checked:chosen.includes(id),disabled:id===first,onChange:()=>toggle(id)}),
          h("span",null,h("b",null,itemName(id)),h("small",null,identity(id)),h("small",null,items[id][4]))))):
        h("div",{className:"flowBar"},h("p",{role:"status"},"일치하는 스킬이 없어요."),h(Button,{className:"textAction",onClick:reset},"검색 지우기")),
      visible.length>perPage&&h("div",{className:"flowBar"},
        h(Button,{className:"textAction",disabled:page===0,onClick:()=>move(page-1)},"이전"),
        h("small",null,(page+1)+" / "+Math.ceil(visible.length/perPage)),
        h(Button,{className:"textAction",disabled:(page+1)*perPage>=visible.length,onClick:()=>move(page+1)},"다음")));
    return h("div",{className:"skillSelection flowBody","data-part":"skill-selection"},
      h("h3",null,"이번 요청에 쓸 스킬"),list,actions);
  }
  function Receipt({model}){
    const {sample,current,context}=model;
    const chosen=pins(model);
    const absent=current==="pickMissing",some=current==="partialSent";
    return h(React.Fragment,null,
      h(SentMessage,{text:context.text||message,sentAt:"13:08"}),
      h(NaraFlows.Notice,{title:sample.message,tone:absent||some?"warning":"normal"},
        chosen.length>0&&h("details",{className:"flowDetails"},
          h("summary",null,"직접 지정 "+chosen.length+"개"),
          h(NaraFlows.Facts,{rows:chosen.map((id,i)=>[(i+1)+". "+itemName(id),
            source(id)+" · "+(absent||some&&i===1?"누락":some?"본문 전달":"요청함")])}))));
  }
  function Story({model}){
    const {sample,current,go}=model;
    const catalogView=typeof flowExample==="undefined"||!flowExample?.sample?.composer;
    if(sample.sent)return h(Receipt,{model});
    if(catalogView&&sample.open)return h(Picker,{model,onCancel:()=>go("draft",{}),apply:next=>go(next.length?"pair":"noneSelected",{pins:next})});
    const {chosen,invalid,more,note,rest}=selectionFor(model.draft??draftText(sample),pins(model));
    const warning=sample.hold||invalid||more;
    const title=sample.hold?sample.message:note||(sample.prefix?
      (chosen.length?"이번 요청에 고른 스킬이에요.":"직접 지정한 항목이 없어요."):sample.message);
    const actions=invalid&&!sample.hold?[["명령 지우기","clearCommand"]]:sample.actions;
    return h(React.Fragment,null,
      h(NaraFlows.Notice,{tone:warning?"warning":"normal",title,actions,
        go:key=>{
          if(key==="clearCommand"){
            if(model.write)model.write(rest);
            else go("noneSelected",{pins:[]});
            return;
          }
          if(key==="pick"&&model.show){model.show(true);return}
          go(key,{pins:key==="pickProvider"?chosen:[]})
        }},chosen.length&&!sample.hold?h("details",{className:"flowDetails"},
          h("summary",null,"선택한 순서 확인"),
          h(NaraFlows.Facts,{rows:chosen.map((id,i)=>[(i+1)+". "+itemName(id),source(id)])})):null),
      catalogView&&!sample.locked&&h(NaraFlows.Actions,{items:[["스킬 고르기","pick"]],go:key=>go(key,{pins:chosen})}));
  }
  function Composer({model,component,props}){
    const {sample,open,show,go,blocked,current}=model;
    const anchor=React.useRef(null);
    const {chosen:selected,invalid}=selectionFor(props.draft,pins(model));
    const onCancel=()=>{
      show(false);
      requestAnimationFrame(()=>anchor.current?.querySelector("button")?.focus({preventScroll:true}));
    };
    const apply=values=>{
      const final=direct(props.draft,values);
      go(final.length?"pair":"noneSelected",{pins:values});
      onCancel();
    };
    const disabled=Boolean(blocked||props.disabled||sample.hold||!sample.sent&&invalid);
    const send=()=>{
      if(disabled)return;
      if(sample.sent||!selected.length){props.send();return}
      go("pickSent",{text:props.draft,pins:selected});
      props.write("");
    };
    const keyDown=ev=>{
      if(ev.key==="Enter"&&!ev.shiftKey&&!ev.nativeEvent.isComposing){ev.preventDefault();send()}
    };
    return h(React.Fragment,null,
      !sample.locked&&!sample.sent&&h("div",{className:"skillStrip",ref:anchor,"data-part":"skill-strip"},
        h(Button,{onClick:()=>show(true),"aria-haspopup":"dialog","aria-expanded":open,disabled:blocked,className:"textAction"},
          h("span",null,selected.length?"스킬 "+selected.length+"개":"스킬 선택"),
          selected.length>0&&h(NaraText,{policy:"label"},selected.map(itemName).join(" · ")),h(Bi,{size:14,"aria-hidden":true}))),
      h(component,{...props,disabled,send,onKeyDown:keyDown}),
      open&&h(ModalDialog,{label:"이번 요청에 쓸 스킬",cls:"flowDialog skillPicker",dismiss:onCancel},
        h(Picker,{model,apply,onCancel})));
  }
  const commands=[
    ["/btw","하던 일은 두고 잠깐 물어보기"],
    ["/compact","앞 내용 줄이기"],
    ["/swarm","여럿이 나눠 하기"]
  ];
  function Commands({slash=false,back}){
    const [draft,write]=React.useState(slash?"/":"");
    const [picked,setPicked]=React.useState([]);
    const [open,show]=React.useState(false);
    const [status,tell]=React.useState("");
    const command=commands.find(([key])=>key===draft.trim().split(/\s/)[0]);
    const chosen=direct(draft,picked);
    const toggle=visible=>{show(visible);tell("")};
    const apply=values=>{setPicked(values);toggle(false);tell(values.length?"이번 요청에 쓸 스킬을 골랐어요.":"선택을 지웠어요.")};
    if(open)return h(Picker,{model:{sample:{},draft},initial:picked,apply,onCancel:()=>toggle(false)});
    return h("div",{className:"flowBody flowLines","data-part":"request-tools"},
      back&&h(NaraFlows.Actions,{items:[["첨부로 돌아가기","back"]],go:back}),
      h(FormInput,{label:"보낼 말",value:draft,onChange:t=>{write(t);tell("")},multiline:true}),
      h(SettingGroup,null,
        h(SettingRow,{title:"스킬 고르기",trigger:{"aria-label":"스킬 고르기"},sub:chosen.length?chosen.map(itemName).join(" · "):"필요한 스킬을 여러 개 고를 수 있어요.",onClick:()=>toggle(true)},chosen.length||null)),
      chosen.length>0&&h(NaraFlows.Facts,{rows:chosen.map((id,i)=>[(i+1)+". "+itemName(id),source(id)])}),
      h("h3",null,"명령"),
      h(SettingGroup,null,commands.map(([key,text])=>h(SettingRow,{
        title:key,sub:text,key,trigger:{"aria-label":key},onClick:()=>{
          const rest=draft.replace(/^\s*\/[^\s]*\s*/,"");
          write(key+" "+rest);tell(key+" 항목을 입력창에 넣었어요.");
        }}))),
      status&&h("p",{className:"flowNote",role:"status"},status),
      command&&h(NaraFlows.Actions,{items:[["적용하기","apply"]],go:()=>tell(command[0]+" 실행을 준비했어요.")}));
  }
  return {useSession,draftText,Story,Composer,Picker,direct,Commands};
})();
