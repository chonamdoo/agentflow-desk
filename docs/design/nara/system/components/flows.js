const NaraFlows = (() => {
  const entries = {};
  const h=(...args)=>React.createElement(...args);
  function register(design) {
    entries[design.screen]=design;
    return design;
  }
  function resolve(query) {
    const flow=Object.hasOwn(entries,query.get("example"))?entries[query.get("example")]:null;
    if(!flow)return null;
    const name=query.get(flow.param);
    const key=Object.hasOwn(flow.cases,name)?name:flow.initial;
    return {flow,key,sample:flow.cases[key]};
  }
  function useCase(flow,initial) {
    const [current,change]=React.useState(initial);
    const sample=flow.cases[current];
    const [context,setContext]=React.useState({});
    const go=(key,values)=>{
      if(!Object.hasOwn(flow.cases,key))return;
      if(values)setContext(values);
      change(key);
    };
    return {flow,current,sample,go,origin:initial,context};
  }
  function Actions({items,go,disabled}) {
    if(!items?.length)return null;
    return h("div",{className:"textActions","data-part":"inline-actions"},items.map(([title,next,locked,testId],i)=>
      h(Button,{type:"button",key:next+"-"+i,className:"textAction","data-next":next,"data-testid":testId,
        "data-priority":i===items.length-1?"primary":"secondary",disabled:locked||disabled,onClick:()=>go(next)},title)));
  }
  function Notice({title,sub,tone="normal",actions,go,children}) {
    const icon=tone==="done"?"ok":tone==="warning"?"warn":"continueChat";
    return h("section",{className:"flowNotice","data-tone":tone,"data-part":"conversation-notice"},
      h("div",{className:"flowLine"},
        h("svg",{viewBox:"0 0 24 24","aria-hidden":true,fill:"none",stroke:"currentColor",strokeWidth:1.7,strokeLinecap:"round",strokeLinejoin:"round"},
          h("path",{d:NaraIcons.paths[icon]})),
        h("div",{role:"status","aria-atomic":true},title,sub&&h("small",null,sub))),
      children,h(Actions,{items:actions,go}));
  }
  function Facts({rows}) {
    return h("dl",{className:"flowFacts"},rows.map(([key,value])=>h(React.Fragment,{key},h("dt",null,key),h("dd",null,value))));
  }
  function Example({flow,initial}) {
    const model=useCase(flow,initial);
    return h(flow.View,{model,key:model.current});
  }
  function Story({model,phone,messages,models,blocked}) {
    const {sample,flow,current}=model;
    const scroll=React.useRef(null);
    React.useLayoutEffect(()=>{
      if(messages.length && scroll.current)scroll.current.scrollTop=scroll.current.scrollHeight;
    },[messages.length]);
    const prompt=flow.cases[model.origin]?.request ?? sample.request ?? flow.request;
    const body=h("article",{className:"flowStory","data-flow":flow.screen},
      prompt && h(SentMessage,{text:prompt,sentAt:sample.time || "13:08"}),
      sample.intro&&h("p",{className:"flowContext"},sample.intro),
      h(flow.View,{model,key:current}),
      h(ConversationTail,{messages,models,blocked}));
    return phone?body:h("div",{className:"scroll",ref:scroll},body);
  }
  function Chat(props) {
    const {flow,key}=resolve(urlParams);
    const model=useCase(flow,key);
    return h(Story,{...props,model:props.preview||model});
  }
  return {entries,register,resolve,useCase,Notice,Actions,Chat,Facts,Example};
})();
