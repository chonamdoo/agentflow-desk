const NaraDeviceSettings = (() => {
  const h = (...args)=>React.createElement(...args);
  const cases = {
    ready:["기본",629,635,766,767],
    empty:["연결 또는 백업 없음",629,635,766],
    denied:["권한 없음",629,635,766,767],
    pending:["처리 중",629,635,766,767],
    failed:["요청 실패",629,635,766,767],
    damaged:["검사 오류",635,767],
    unavailable:["지원 안 함",635,767],
    sample:["검증용 예시",767],
  };
  const state=()=>urlParams.get("deviceCase")||"ready";
  const button=(name,onClick,props={})=>h(Button,{onClick,...props},name);
  const notice=(text,error=false)=>h("div",{className:"naraNotice",role:error?"alert":"status"},text);
  function Confirm({title,children,close,act,label,danger=false}) {
    return h(ModalDialog,{cls:"navigationPrompt",label:title,dismiss:close},
      h("div",{className:"flowBody flowLines"},
        h("h3",null,title),children,
        h("div",{className:"textActions"},
          button("취소",close,{className:"textAction"}),
          button(label,act,{className:"textAction","data-priority":danger?"danger":"primary"}))));
  }
  function SignOut({clear,locked=false}) {
    const [open,show]=React.useState(false);
    const dismiss=()=>show(false);
    const forbidden=locked||!NaraAccountFlow.access().owner;
    return h(React.Fragment,null,
      forbidden&&notice("기기 연결을 끊으려면 소유자가 이 컴퓨터에서 설정을 열어야 해요."),
      h(FormActions,null,button("모든 기기 로그아웃",()=>show(true),{
        className:"textAction","data-priority":"danger",disabled:forbidden,
      })),
      open&&h(Confirm,{title:"모든 기기에서 로그아웃할까요?",label:"모두 로그아웃",
        close:dismiss,danger:true,act:()=>{dismiss();clear()}},
        h("p",null,"연결한 기기와 시험용 컴퓨터에서 다시 연결해야 해요.")));
  }
  function Nodes({sample}) {
    const [connected,set]=React.useState(sample!=="empty");
    const [error,fail]=React.useState(false);
    const [message,announce]=React.useState("");
    const [scope,select]=React.useState("기기 시험용 컴퓨터");
    const projects=["workout-app","billing-server"];
    const [selected,choose]=React.useState(projects);
    const [command,show]=React.useState(false);
    const locked=sample==="denied"||!NaraAccountFlow.access().owner;
    const pending=sample==="pending";
    function clear(all=false){
      if(sample==="failed"&&!error){fail(true);return}
      fail(false);set(false);show(false);
      announce(all?"모든 기기에서 로그아웃했어요.":"qa-mac-mini의 연결을 끊었어요.");
    }
    return h(React.Fragment,null,
      connected&&h(FormSection,{title:"기기 시험용 컴퓨터"},
        h("div",{"data-testid":"qa-node-row"},h(FormItem,{title:"qa-mac-mini",sub:"iOS · Android · 1분 전 연결"}),
          h(FormActions,null,button(pending?"연결 끊는 중":error?"다시 시도":"연결 끊기",()=>clear(),{
            "data-testid":"qa-node-disconnect",disabled:locked||pending,"aria-label":"qa-mac-mini 연결 끊기",
          })))),
      error&&notice("서버에 아직 연결되어 있어요. 연결을 끊지 못했어요.",true),
      message&&notice(message),
      h(FormSection,{title:"기기 연결"},
        h(FormSelect,{label:"연결 대상 종류",value:scope,options:["모바일 기기","기기 시험용 컴퓨터"],
          onChange:value=>{show(false);select(value)},"data-testid":"tailscale-pair-scope",disabled:locked||pending}),
        scope==="모바일 기기"?notice("휴대폰 연결에서 QR 코드를 열 수 있어요."):
          h("div",{"data-testid":"qa-node-projects"},projects.map(project=>h(SettingRow,{key:project,title:project},
            h(ToggleSwitch,{on:selected.includes(project),label:project,disabled:locked||pending,
              update:on=>{show(false);choose(on?[...selected,project]:selected.filter(name=>name!==project))}}))),
            h(FormActions,null,button("연결 명령 만들기",()=>show(true),{disabled:!selected.length||locked||pending})),
            command&&h("code",null,"qa-node pair --token <연결 코드> --projects "+selected.join(",")+" && qa-node run"))),
      connected&&h(SignOut,{locked:locked||pending,clear:()=>clear(true)}));
  }
  function Backups({sample}) {
    const [list,change]=React.useState(sample==="empty"?[]:["backup-20261229.db"]);
    const [picked,select]=React.useState("");
    const [ready,allow]=React.useState("");
    const [message,announce]=React.useState("");
    const disabled=sample==="denied"||!NaraAccountFlow.access().owner;
    const pending=sample==="pending";
    const failed=sample==="failed";
    const cancel=()=>select("");
    if(sample==="unavailable")return notice("이 서버는 백업을 지원하지 않아요.");
    const create=()=>{
      if(failed){announce("저장 공간이 부족해요. 이전 백업은 그대로예요.");return}
      change(["backup-20270101-"+String(list.length+1).padStart(2,"0")+".db",...list]);
    };
    const check=()=>{
      allow("");cancel();
      if(sample==="damaged"||failed){announce("파일 검사를 통과하지 못해 복원 명령을 만들지 않았어요.");return}
      announce("");allow(picked);
    };
    const text="af-desk-host host restore --backup "+ready;
    return h(React.Fragment,null,
      h(FormSection,{title:"백업",hint:"복원하기 전에 서버에서 파일을 검사해요."},
        disabled&&notice("소유자가 이 컴퓨터에서만 백업과 복원 명령을 요청할 수 있어요."),
        h(FormActions,null,button(pending?"백업 중":"지금 백업",create,{disabled:disabled||pending})),
        !list.length&&notice("아직 백업이 없어요."),
        list.map((name,i)=>h(FormItem,{key:name,title:name,sub:i+1===list.length&&name==="backup-20261229.db"?"12월 29일":"오늘"},
          button("복원…",()=>{announce("");allow("");select(name)},{disabled:disabled||pending}))),
        sample!=="empty"&&h(FormItem,{title:"backup-20261222.db",sub:"손상됨 · 복원할 수 없어요."})),
      picked&&h(Confirm,{title:"복원 명령을 만들까요?",label:"확인",act:check,close:cancel},
        h("b",null,picked),h("p",null,"파일을 검사해요. 여기서는 데이터를 바꾸지 않아요.")),
      ready&&h(FormSection,{title:"복원 명령",hint:"서버를 끈 뒤에 실행할 명령이에요."},
        h("code",{"data-testid":"backup-restore-command"},text),
        h(FormActions,null,button("명령 복사",async()=>announce((await SentMessage.copy(text)).message)))),
      message&&notice(message,!ready));
  }
  function Inventory({sample}) {
    const [state,set]=React.useState(sample);
    const [status,announce]=React.useState("");
    const timer=React.useRef();
    React.useEffect(()=>()=>clearTimeout(timer.current),[]);
    const empty=sample==="empty";
    const refresh=()=>{
      set("pending");announce("");
      timer.current=setTimeout(()=>{set("ready");announce("새 목록을 불러왔어요.")},500);
    };
    const download=()=>{
      const bundle={studios:empty?[]:[{name:"운동 기록",id:"fitness"}],generatedAt:"2027-01-01T05:10:00Z"};
      const url=URL.createObjectURL(new Blob([JSON.stringify({bundle},null,2)],{type:"application/json"}));
      const link=document.createElement("a");
      link.download="studio-backup-inventory-"+bundle.generatedAt.slice(0,10)+".json";
      link.href=url;link.click();
      setTimeout(()=>URL.revokeObjectURL(url),1000);
      announce("목록을 내려받도록 요청했어요.");
    };
    const available=state==="ready"||state==="empty";
    return h(FormSection,{title:"스튜디오 백업 목록",hint:"저장된 항목의 목록이에요. 복원용 파일과는 달라요."},
      available?h(FormItem,{title:empty?"저장된 스튜디오가 없어요.":"운동 기록",sub:"1월 1일 오후 2:10 기준"}):
        notice(state==="pending"?"목록을 불러오는 중이에요.":state==="denied"?"목록을 볼 권한이 없어요.":"목록을 불러오지 못했어요.",state!=="pending"),
      h(FormActions,null,
        button("목록 새로고침",refresh,{"data-testid":"studio-backup-manifest-refresh",disabled:state==="pending"||state==="denied"}),
        available&&button("목록 내려받기",download,{"data-testid":"studio-backup-download-inventory"})),
      status&&notice(status));
  }
  function Verify({sample}){
    const example=["sample","pending","failed","damaged"].includes(sample);
    const [entry,pick]=React.useState(example?{name:"studio-backup.json",size:1082,example:true}:null);
    const [error,report]=React.useState("");
    const [result,set]=React.useState("");
    const [busy,hold]=React.useState(sample==="pending");
    const selection=React.useRef(0);
    const timer=React.useRef();
    React.useEffect(()=>()=>{selection.current++;clearTimeout(timer.current)},[]);
    const choose=async event=>{
      const file=event.target.files[0];
      const id=++selection.current;
      pick(null);set("");report("");
      if(!file)return;
      if(file.size>1048576)return report("파일이 너무 커요. 최대 1 MiB(1,048,576바이트)예요.");
      if(!/\.json$/i.test(file.name))return report("JSON 형식의 파일을 선택해 주세요.");
      try{
        const data=JSON.parse(await file.text());
        if(id!==selection.current)return;
        if(data?.bundle)return report("스튜디오 목록은 검증할 수 없어요. 백업 파일을 골라 주세요.");
        if(data?.schema!==1 || data.kind!=="agentflow.studio.backup_manifest" ||
           !Array.isArray(data.files)||data.files.length>2048||!Number.isInteger(data.fileCount)||
           !Number.isInteger(data.totalBytes)||typeof data.manifestSha256!=="string"||typeof data.createdAt!=="string") {
          return report("지원하는 스튜디오 백업 형식이 아니에요.");
        }
        pick({name:file.name,size:file.size});
      }catch{
        if(id===selection.current)report("JSON 파일을 읽을 수 없어요. 형식을 확인해 주세요.");
      }
    };
    const check=()=>{
      if(!entry||busy)return;
      report("");hold(true);set("");
      timer.current=setTimeout(()=>{
        hold(false);
        if(!entry.example)return set("파일 형식만 확인했어요. 시안에서는 서버로 보내거나 복원 가능 여부를 판정하지 않아요.");
        if(sample==="failed")return report("서버에 연결하지 못했어요. 파일은 그대로예요.");
        if(sample==="damaged")return report("필수 목록 파일이 없고 전체 파일 크기가 맞지 않아요.");
        set("예시 파일의 검증을 통과했어요. 내용을 복원하지 않았어요.");
      },400);
    };
    if(sample==="unavailable"||sample==="denied")return notice(sample==="denied"?"백업을 확인할 권한이 없어요.":"이 서버는 백업 검증을 지원하지 않아요.");
    return h(FormSection,{title:"스튜디오 백업 검증",hint:"백업 JSON 한 개를 선택하세요. 최대 1 MiB예요."},
      h(NaraControls.Label,{className:"naraField"},"백업 파일",
        h(NaraControls.Input,{type:"file","data-testid":"studio-backup-file-input",disabled:busy,accept:".json,application/json",onChange:choose})),
      entry&&h(FormItem,{title:entry.name,sub:entry.size.toLocaleString("ko-KR")+"바이트"}),
      error&&notice(error,true),result&&notice(result),
      h(FormActions,null,button(busy?"검증 중":"검증 실행",check,{className:"primary",disabled:!entry||busy,
        "data-testid":"studio-backup-verify-submit"})));
  }
  function Section({line}){
    const part={629:Nodes,635:Backups,766:Inventory,767:Verify}[line];
    const sample=cases[state()]?.includes(line)?state():"ready";
    return h("div",{className:"flowLines deviceSettings","data-part":"device-settings","data-case":sample},h(part,{sample}));
  }
  return {Section,SignOut,Confirm,cases};
})();
