const BaseNaraComposer = createNaraComposer({
  React: React,
  Button: Button,
  Attach: Sa,
  Microphone: fx,
  Send: mx,
});
function ReplyTargetPicker({ value = "모든 봇", options = ["모든 봇", "자동", "한결", "보리", "하루"], onChange, disabled, more, onSelect }) {
  const [open, setOpen] = React.useState(false);
  const choose = next => {
    onChange?.(next);
    setOpen(false);
    onSelect?.();
  };
  if (more) {
    return e.jsxs("div", {
      className: "replyTargetTools",
      "data-part": "reply-target-tools",
      children: [
        e.jsxs("div", {
          className: "replyTargetToolsHeader",
          children: [e.jsx("b", { children: "답장 대상" }), e.jsx("small", { children: value })],
        }),
        e.jsx("div", {
          className: "replyTargetToolsList",
          role: "radiogroup",
          "aria-label": "답장할 봇 선택",
          children: options.map(item =>
            e.jsx(NaraControls.Button, {
              key: item,
              type: "button",
              role: "radio",
              "aria-checked": item === value,
              "aria-pressed": item === value,
              disabled,
              onClick: () => choose(item),
              children: item,
            }),
          ),
        }),
      ],
    });
  }
  return e.jsxs("div", {
    className: "replyTargetWrap",
    children: [
      e.jsxs(NaraControls.Button, {
        type: "button",
        className: "replyTarget",
        "data-part": "reply-target",
        "aria-haspopup": "menu",
        "aria-expanded": open,
        disabled,
        onClick: () => setOpen(v => !v),
        children: ["답장: ", value, e.jsx(Er, { size: 14 })],
      }),
      open &&
        e.jsx("div", {
          className: "replyTargetMenu",
          role: "menu",
          "aria-label": "답장할 봇 선택",
          children: options.map(item =>
            e.jsx(NaraControls.Button, {
              key: item,
              type: "button",
              role: "menuitemradio",
              "aria-checked": item === value,
              "aria-pressed": item === value,
              onClick: () => choose(item),
              children: item,
            }),
          ),
        }),
    ],
  });
}
function NaraComposer({skillPreview,...props}){
  return skillPreview?e.jsx(SkillSelection.Composer,{model:skillPreview,component:BaseNaraComposer,props}):e.jsx(BaseNaraComposer,props);
}
NaraComposer.ReplyTarget = ReplyTargetPicker;

function ConversationInputExample({ network, onSent, ...props }) {
  const [view, open] = React.useState("");
  const [messages, add] = React.useState([]);
  const name = "입력창 예시";
  const attachment = e1(network, name);
  const models = network.models(name);
  const currentModel = models.selected ?? { i:0, x:providerModels[0][0] };
  const disabled = network.blocked || models.busy;
  const text = props.draft.trim();
  const canSend = !disabled && (text || attachment.file);
  const close = () => open("");
  const send = () => {
    if (!canSend) return;
    models.send();
    add([...messages,SentMessage.create(text,attachment.file)]);
    attachment.changeFile("");
    onSent();
  };
  return e.jsxs(e.Fragment,{children:[
    e.jsx(ConversationTail,{messages,models,blocked:network.blocked}),
    e.jsx(Pm,{...attachment,blocked:network.blocked}),
    e.jsx(NaraComposer,{...props,open,send,disabled:!canSend,
      model:e.jsx(ModelModes.Trigger,{choice:currentModel,phone:props.phone,disabled:network.blocked,onOpen:()=>open("model")})}),
    view && e.jsx(ChatArea,{network,view,composer:attachment,values:network.preferences[0],accounts:network.accounts[0],
      draft:props.draft,write:props.write,project:0,dismiss:close,currentModel,
      choose:next=>{ models.choose(next,currentModel,messages.length); close(); }}),
  ]});
}
