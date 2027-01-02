const NaraThreadTools = (() => {
  const h = (...args) => React.createElement(...args);
  const messages = [
    {role:"user",text:"저장할 때 앱이 죽는대",time:"13:10"},
    {role:"assistant",text:"먼저 저장 방식과 파일을 여는 순서를 확인할게요.",time:"14:02"},
    {role:"user",text:"오류가 나는 부분만 고쳐 줘.",time:"14:10"},
  ];
  const item = name => ({id:"fitness-save",name,messages});
  const quoted = scope => scope==="고른 글" ? "저장 방식과 파일을 여는 순서"
    : scope==="앞뒤까지" ? messages.map(row=>(row.role==="user"?"나":"봇")+" · "+row.text).join("\n")
    : messages[1].text;
  const paths = {
    side:["사이드 챗","이 대화에 글을 남기지 않고 따로 물어봐요.","질문"],
    quote:["이 답으로 이어 묻기","인용한 답을 붙여서 물어봐요.","메시지"],
    duplicate:["같은 내용으로 새 대화","원래 대화는 그대로 남아요.","첫 메시지"],
    task:["새 작업으로 맡기기","맡길 내용과 완료 기준을 확인해 주세요.","작업 내용"],
    project:["프로젝트로 키우기","새 프로젝트를 만들기 전에 목적을 적어 주세요.","설명"],
    note:["메모나 제품 문서로","대화에서 옮길 내용을 골라 수정해 주세요.","문서 내용"],
    automate:["자동화로 만들기","주기와 실행 계정은 다음 단계에서 정해요.","반복할 요청"],
    issue:["이슈로 만들기","실제 이슈를 등록하기 전에 내용을 확인해 주세요.","설명"],
    review:["다른 모델에게 검토받기","파일을 수정하지 않고 의견을 받아요. 검토는 최대 세 번 진행해요.","검토할 내용"],
    restart:["새로 시작","새로 시작하면 앞 대화는 보관함으로 옮겨요.","첫 메시지"],
  };
  function Draft({kind,name,text,save,initial,cancel}) {
    const [title,hint,field]=paths[kind];
    const [draft,write]=React.useState(initial??(kind==="restart"?"":text));
    const [kept,stored]=React.useState(false);
    return h(FormSection,{title,hint},
      h(FormItem,{title:"원래 대화",sub:name}),
      h(FormInput,{label:field,value:draft,multiline:true,onChange:value=>{write(value);stored(false)}}),
      h(FormActions,null,h(Button,{onClick:cancel},"돌아가기"),
        h(Button,{className:"primary",disabled:!draft.trim()||kept,onClick:()=>{save(draft);stored(true)}},kept?"초안 저장됨":"초안 저장")),
      kept&&h(FormNotice,null,"이 화면에 초안을 보관했어요. 아직 보내지 않았어요."));
  }
  function usePage({network,mobile,name="운동 저장할 때 앱이 죽음",text=messages[0].text,rename,permission,space}) {
    const [page,open]=React.useState(null);
    const [drafts,save]=React.useState({});
    const back=()=>open(null);
    const closeWith=callback=>value=>{callback?.(value);back()};
    const draft=Object.hasOwn(paths,page);
    const title=page&&(draft?paths[page][0]:detailRegistry[page][2]);
    const content=page&&(draft?h(Draft,{kind:page,name,text,initial:drafts[page],cancel:back,
        save:value=>save({...drafts,[page]:value})})
      :h(detailModules["./details/"+detailRegistry[page][0]+".jsx"],{index:page,network,mobile,threadName:name,onName:closeWith(rename),onPermission:closeWith(permission),space}));
    return {open,back,dialog:page&&h(NaraDetailDialog,{title,mobile,network,dismiss:back,number:page},content)};
  }
  return {item,quoted,usePage};
})();
