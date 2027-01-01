const BaseNaraComposer = createNaraComposer({
  React: React,
  Button: Button,
  Attach: Sa,
  Microphone: fx,
  Send: mx,
});
function NaraComposer({skillPreview,...props}){
  return skillPreview?e.jsx(SkillSelection.Composer,{model:skillPreview,component:BaseNaraComposer,props}):e.jsx(BaseNaraComposer,props);
}

function ConversationInputExample({ network, onSent, ...props }) {
  const [view, open] = React.useState("");
  const [messages, add] = React.useState([]);
  const name = "입력창 예시";
  const attachment = e1(network, name);
  const models = network.models(name);
  const currentModel = models.selected ?? { i:0, x:providerModels[0][0] };
  const disabled = network.blocked || models.busy;
  const text = [attachment.file,props.draft.trim()].filter(Boolean).join(" · ");
  const close = () => open("");
  const send = () => {
    if (disabled || !text) return;
    models.send();
    add([...messages,SentMessage.create(text)]);
    attachment.changeFile("");
    onSent();
  };
  return e.jsxs(e.Fragment,{children:[
    e.jsx(ConversationTail,{messages,models,blocked:network.blocked}),
    e.jsx(Pm,{...attachment,blocked:network.blocked}),
    e.jsx(NaraComposer,{...props,open,send,disabled:disabled || !text,
      model:e.jsx(ModelModes.Trigger,{choice:currentModel,phone:props.phone,disabled:network.blocked,onOpen:()=>open("model")})}),
    view && e.jsx(ChatArea,{network,view,composer:attachment,values:network.preferences[0],accounts:network.accounts[0],
      draft:props.draft,write:props.write,project:0,dismiss:close,currentModel,
      choose:next=>{ models.choose(next,currentModel,messages.length); close(); }}),
  ]});
}
