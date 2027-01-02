const MenuExamples = (() => {
  const h = React.createElement;
  const kinds = { menuThread:"thread", menuProject:"project", menuBot:"bot", menuMessage:"message" };
  const example = urlParams.get("menuExample");
  const kind = Object.hasOwn(kinds, example) ? kinds[example] : "";
  const first = example === "firstProject";
  const side = ["thread", "project", "bot"].includes(kind);
  const tag = (type, valid = true, target) => target
    ? {
        ref: NaraNavigation.connect(target),
        "data-menu-anchor": type,
        "data-target-id": target.id,
        "aria-haspopup": "menu",
        ...(valid && kind === type ? { "data-testid": "trigger-" + type, "aria-expanded": false } : {}),
      }
    : {};
  function useFirstProject() {
    const [state, set] = React.useState(first ? "empty" : "ready");
    const [name, edit] = React.useState("");
    const open = () => set("adding");
    const dismiss = () => set("empty");
    const skip = () => set("skipped");
    const create = () => { if (name.trim()) set("created"); };
    return { state, name, edit, open, dismiss, skip, create, active: state === "empty" || state === "adding" };
  }
  function FirstProject({ value, mobile, separate }) {
    const adding = value.state === "adding";
    return h("section",{ className:"naraFirstProjectCenter", "data-part":"empty-project", "data-testid":"first-project-empty" },
      separate && h("div",{className:"caption between projectCaption"},
        "프로젝트",h(Button,{title:"프로젝트 추가", "data-testid":"sidebar-add-project",icon:Sa,onClick:value.open})),
      h("h1",null,adding?"프로젝트 추가":"첫 프로젝트를 추가하세요"),
      h("p",null,"프로젝트마다 대화와 작업이 따로 모여요."),
      adding ? h(NaraControls.Form,{ className:"firstProjectForm", onSubmit:event=>{event.preventDefault();value.create()} },
        h(NaraControls.Label,null,"프로젝트 이름",h(NaraControls.Input,{
          autoFocus:true,value:value.name,placeholder:"이름 입력",onChange:event=>value.edit(event.target.value) })),
        h(FormActions,null,h(Button,{type:"button",onClick:value.dismiss},"취소"),
          h(Button,{className:"primary",type:"submit",disabled:!value.name.trim()},"추가")))
      : h(FormActions,null,h(Button,{className:"primary",onClick:value.open},"프로젝트 추가"),
          h(Button,{className:"textAction",onClick:value.skip},"프로젝트 없이 시작")));
  }
  function BotLabel({ name }) {
    return h(React.Fragment,null,h(NaraText,{className:"cut"},name),
      h("small",{className:"menuBotStatus", "data-part":"bot-status"},urlParams.get("botPaused")==="0"?"활성":"멈춤"));
  }
  return { kind, first, side, tag, useFirstProject, FirstProject, BotLabel };
})();
