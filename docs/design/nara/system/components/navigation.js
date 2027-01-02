const NaraNavigation = (() => {
  const h = (...args) => React.createElement(...args);
  const cases = {
    ready:"기본",
    pinned:"고정한 항목",
    many:"고정한 대화 5개",
    active:"끝나지 않은 작업",
    blocked:"삭제를 지원하지 않음",
    check:"작업 확인 실패",
    failure:"처리 실패 후 재시도",
  };
  const sample = () => urlParams.get("menuCase") || "ready";
  const times = [["지금","24분","1시간"],["2시간","어제"],["월요일"]];
  const general = [["이번 주 작업 정리","어제"],["회의록 요약","월요일"]];
  const threads = () => [
    ...defaultConversations.flatMap((items,p)=>items.map((key,n)=>({key,p,time:times[p]?.[n]||"지금",id:"conversation-"+p+"-"+n}))),
    ...general.map(([key,time],n)=>({key,p:-1,time,id:"general-"+n})),
  ];
  function initialPins() {
    if (sample()==="many") return threads().slice(0,5).map(row=>row.key);
    return urlParams.get("pinned")==="1" || ["pinned","drawerTop"].includes(currentScreen) || sample()==="pinned" && MenuExamples.kind==="thread" ? [defaultThreadTitle] : [];
  }
  const targets = new WeakMap();
  const connect = options => node => { if (node) targets.set(node,options); };
  const bot = (list,n) => ({
    id:"nara-bot-"+(n+1), name:list[n][0], preset:resolveBotPreset(list,n),
  });
  function useLibrary(network) {
    const [hidden,hide] = React.useState([]);
    const [removed,remove] = React.useState([]);
    const [names,rename] = React.useState({});
    const [manual,arrange] = React.useState([]);
    const [favorites,favor] = React.useState(()=>sample()==="pinned"&&MenuExamples.kind==="project"?[0]:[]);
    const [prompt,show] = React.useState(null);
    const [folded,fold] = React.useState(false);
    const items = threads().filter(row=>!hidden.includes(row.id)&&!removed.includes(row.p));
    const pinned = network.pins.filter(key=>items.some(row=>row.key===key));
    const visible = defaultProjects.map((_,p)=>p).filter(p=>!removed.includes(p));
    const order = [...new Set([...manual,...visible])].filter(p=>visible.includes(p));
    const projects = [...favorites,...order.filter(p=>!favorites.includes(p))].filter(p=>visible.includes(p));
    const title = key => names[key]??key;
    const find = key => items.find(row=>row.key===key);
    const group = p=>items.filter(row=>row.p===p);
    const toggle = key=>{
      if (!pinned.includes(key)) fold(false);
      network.togglePin(key);
    };
    const thread = (key,open) => {
      const item = find(key);
      if(!item)return null;
      const locked=network.blocked||sample()==="active";
      const data={...item,name:title(key),pinned:pinned.includes(key),locked,
        canDelete:sample()!=="blocked",blocked:network.blocked,
        choose:(id,announce)=>{
          if(id==="thr-open"){ open(); return; }
          if(id==="thr-pin"){
            toggle(key);
            announce(data.pinned?"대화 고정을 풀었어요.":"대화를 고정했어요.");
            return;
          }
          if(id==="thr-link"||id.startsWith("thr-json")||id.startsWith("thr-md")){
            share(data,id,announce);
            return;
          }
          if(id==="thr-delete"&&(!data.canDelete||locked))return;
          show({id,name:data.name,locked,apply:value=>{
            if(id==="thr-rename") {
              rename(prev=>({...prev,[key]:value}));
              announce("대화 이름을 바꿨어요.");
            } else {
              if(pinned.includes(key))toggle(key);
              hide(prev=>[...prev,item.id]);
              if(network.conversation[0]===key)leave();
              announce(id==="thr-delete"?"대화를 삭제했어요.":"대화를 보관했어요.");
            }
            show(null);
          }});
        }
      };
      return data;
    };
    const leave = ()=>{
      network.conversation[1]("새 대화");
      network.project[1](-1);
    };
    const project = p=>{
      const name=defaultProjects[p], starred=favorites.includes(p);
      const peers=projects.filter(index=>favorites.includes(index)===starred);
      const pos=peers.indexOf(p);
      if(pos<0)return null;
      return {id:"project-"+p,name,pinned:starred,first:pos===0,last:pos===peers.length-1,blocked:network.blocked,
        choose:(id,announce)=>{
          if(id==="prj-pin"){
            favor(starred?favorites.filter(v=>v!==p):[p,...favorites]);
            announce(starred?"프로젝트 고정을 풀었어요.":"프로젝트를 고정했어요.");
          } else if(id==="prj-delete"){
            show({id,name,locked:sample()==="active",apply:()=>{
              group(p).filter(row=>pinned.includes(row.key)).forEach(row=>toggle(row.key));
              remove(prev=>[...prev,p]);
              favor(prev=>prev.filter(index=>index!==p));
              if(network.project[0]===p)leave();
              show(null);
              announce("목록에서 프로젝트를 제거했어요. 파일은 그대로예요.");
            }});
          } else {
            const dest=pos+(id==="prj-up"?-1:1);
            if(dest<0||dest>=peers.length)return;
            [peers[pos],peers[dest]]=[peers[dest],p];
            if(starred)favor(peers);
            else arrange([...favorites,...peers]);
            announce("프로젝트를 "+(dest+1)+"번째로 옮겼어요.");
          }
        }};
    };
    return { title,find,group,pinned,toggle,folded,fold,thread,project,projects,favorites,
      prompt:prompt&&h(Prompt,{...prompt,cancel:()=>show(null),disabled:network.blocked}) };
  }
  function Pins({library,projectOnly,render}) {
    const {folded,fold,find}=library;
    const keys=library.pinned.filter(key=>!projectOnly||find(key).p>=0);
    const many=keys.length>=5;
    if(!keys.length)return null;
    const label="고정됨 · "+keys.length;
    return h("section",{className:"pinarea","data-part":"pinned-threads"},
      many?h(Button,{className:"caption pinFold","aria-expanded":!folded,onClick:()=>fold(!folded)},
        label,h(folded?Bi:Er,{size:14})):h("div",{className:"caption"},label),
      (!many||!folded)&&keys.map(key=>render(key,find(key))));
  }
  function Label({library,name,showProject}) {
    const item=library.find(name);
    return h("span",{className:"threadName grow"},
      h(NaraText,{className:"cut",policy:"label"},library.title(name)),
      showProject&&item?.p>=0&&h(NaraText,{as:"small",policy:"label"},defaultProjects[item.p]));
  }
  async function share(item,id,announce) {
    const json=id.includes("json");
    const messages=item.messages??Ov.flatMap(([request,response,time])=>[
      {role:"user",text:request},{role:"assistant",text:response,time},
    ]).filter(row=>typeof row.text==="string");
    const text=id==="thr-link"?"/sessions/"+encodeURIComponent(item.id)
      :json?JSON.stringify({title:item.name,messages},null,2)
      :["# "+item.name,...messages.map(row=>(row.role==="user"?"나":"봇")+"\n\n"+row.text)].join("\n\n");
    if(!id.endsWith("-dl")){
      const result=await SentMessage.copy(text);
      announce(result.message);
      return;
    }
    const a=document.createElement("a");
    const file=new Blob([text],{type:json?"application/json":"text/markdown;charset=utf-8"});
    a.href=URL.createObjectURL(file);
    a.download=item.id+(json?".json":".md");
    a.click();
    setTimeout(()=>URL.revokeObjectURL(a.href),1000);
    announce("내려받기를 요청했어요.");
  }
  const prompts={
    "thr-rename":["대화 이름 바꾸기","바꾸기",""],
    "thr-archive":["대화를 보관할까요?","보관","목록과 고정에서 빠져요. 대화는 보관함에서 다시 꺼낼 수 있어요. 변경이 없는 임시 작업 폴더는 바로 정리될 수 있어요."],
    "thr-delete":["대화를 영구 삭제할까요?","영구 삭제","메시지를 복구할 수 없어요. 변경이 없는 임시 작업 폴더는 바로 정리될 수 있어요."],
    "prj-delete":["프로젝트를 제거할까요?","목록에서 제거","Nara 목록에서만 제거해요. 컴퓨터에 있는 파일은 그대로 남아요."],
  };
  function Prompt({id,name,locked,disabled,cancel,apply}) {
    const [title,action,detail]=prompts[id];
    const [draft,edit]=React.useState(name);
    const [failed,error]=React.useState(false);
    const [unknown,check]=React.useState(sample()==="check"&&id==="prj-delete");
    const renaming=id==="thr-rename";
    const stop=disabled||locked&&!renaming||renaming&&(!draft.trim()||draft.trim()===name);
    const commit=()=>{
      if(stop)return;
      if(unknown){check(false);return}
      if(sample()==="failure"&&!failed){error(true);return}
      apply(draft.trim());
    };
    return h(ModalDialog,{cls:"navigationPrompt",label:title,dismiss:cancel},
      h(NaraControls.Form,{className:"flowBody flowLines",onSubmit:event=>{event.preventDefault();commit()}},
        h("h3",null,title),
        renaming?h(FormInput,{label:"대화 이름",value:draft,onChange:edit,maxLength:200,autoFocus:true})
          :h(React.Fragment,null,h("b",null,name),h("p",null,detail)),
        (disabled||locked&&!renaming||failed||unknown)&&h("p",{role:"alert"},
          disabled?"연결을 확인해 주세요.":locked?"끝나지 않은 작업이 있어요. 먼저 작업을 확인해 주세요.":
          unknown?"진행 중인 작업을 확인하지 못했어요.":"저장하지 못했어요. 이전 상태를 유지했어요."),
        h("div",{className:"textActions"},
          h(Button,{type:"button",className:"textAction",onClick:cancel},"취소"),
          h(Button,{type:"submit",disabled:!!stop,className:"textAction","data-priority":id==="thr-delete"&&!failed?"danger":"primary"},
            unknown?"작업 다시 확인":failed?"다시 시도":action))));
  }
  return {cases,initialPins,targets,connect,bot,useLibrary,Pins,Label,Prompt,share};
})();
