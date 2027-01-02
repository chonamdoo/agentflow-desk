function createNaraComposer({ React, Button, Attach, Microphone, Send }) {
  const { createElement: h, useEffect, useState } = React;
  const recording = () => {
    const [start] = useState(() => performance.now());
    const [elapsed, tick] = useState(0);
    useEffect(() => {
      const timer = setInterval(() => tick(Math.floor((performance.now() - start) / 1000)), 1000);
      return () => clearInterval(timer);
    }, [start]);
    const pad = number => String(number).padStart(2, "0");
    return h("div", { className: "voiceLevel" },
      h("div", { className: "voiceClock" },
        h("b", { role: "status" }, "녹음 중"),
        h("time", { role: "timer" }, pad(Math.floor(elapsed / 60)) + ":" + pad(elapsed % 60))),
      h("nara-waveform", { "aria-hidden": "true" }));
  };
  function useRoom(frame, phone, model, replyTarget, voice) {
    const [layout, change] = useState({ density: "full", inlineReply: true });
    const account = Boolean(model?.props.choice?.account);
    const hasReply = Boolean(replyTarget);
    React.useLayoutEffect(() => {
      const box = frame.current;
      if (!box || !phone || voice) return;
      const resize = () => {
        const style = getComputedStyle(box);
        const read = name => parseFloat(style.getPropertyValue(name)) || 0;
        const width = box.clientWidth - read("padding-left") - read("padding-right");
        if (!width || width < 0) return;
        const gap = read("column-gap");
        const slot = read("--sz-compose-tool") + gap;
        const textMin = read("--sz-compose-text");
        const picker = model ? slot + (account ? read("--sz-compose-badge") : 0) : 0;
        const needed = read("--sz-mode-mark-max") + gap;
        const replyNeed = hasReply ? 112 + gap : 0;
        const minReplyText = Math.min(textMin, 112);
        const inlineReply = hasReply && width - slot * 2 - replyNeed >= minReplyText;
        const room = width - textMin - slot * 2 - (inlineReply ? replyNeed : 0);
        const density = room < picker ? "essential" : room < picker + slot ? "model"
          : model && room - slot < needed ? "icons" : "full";
        change(prev => prev.density === density && prev.inlineReply === inlineReply ? prev : { density, inlineReply });
      };
      resize();
      const observer = new ResizeObserver(resize);
      observer.observe(box);
      return () => observer.disconnect();
    }, [phone, account, Boolean(model), hasReply, voice]);
    return phone ? layout : { density: "full", inlineReply: hasReply };
  }
  function Tools({model, replyTarget, attach, talk, close}) {
    const choose = action => { close(); action(); };
    return h(ModalDialog, {label:"입력 도구", cls:"composerTools", dismiss:close},
      h("div", {className:"flowBody flowLines", "data-part":"composer-tools"},
        h("div",{className:"flowBar"},h("h3",null,"입력 도구"),
          h(Button,{className:"textAction",onClick:close},"닫기")),
        h(SettingGroup,{label:"사용할 도구"},
          h(SettingRow,{title:"첨부",icon:Attach,onClick:()=>choose(attach)}),
          replyTarget && React.cloneElement(replyTarget,{more:true,onSelect:close}),
          model && React.cloneElement(model,{more:true,onOpen:()=>choose(model.props.onOpen)}),
          h(SettingRow,{title:"말하기",sub:NaraVoiceInput.locationText(),
            trigger:{"aria-label":"말하기","aria-description":NaraVoiceInput.locationText()},icon:Microphone,onClick:()=>choose(talk)}))));
  }
  return function NaraComposer({ theme, voice, phone, draft, write, open, send, disabled, label, placeholder, file, model, replyTarget, onKeyDown, target }) {
    const box = React.useRef(null);
    const { density, inlineReply } = useRoom(box, phone, model, replyTarget, voice);
    const [tools, show] = useState(false);
    const compact = density === "essential" || density === "model";
    const hiddenModel = density === "essential" && model;
    const hiddenReply = Boolean(phone && replyTarget && !inlineReply);
    const hasToolsMenu = compact || hiddenReply;
    const close = () => show(false);
    useEffect(() => { show(false); }, [density, inlineReply, voice]);
    const add = () => {
      if (box.current?.dispatchEvent(new CustomEvent("nara-attach", {bubbles:true,cancelable:true}))) open("attach");
    };
    const speak = () => open("listen");
    const action = (icon, title, onClick, props) =>
      h(Button, { icon, title, onClick, className: phone ? "inputTool" : "", ...props });
    const attach = hasToolsMenu
      ? action(Attach, "첨부 및 입력 도구", () => show(true), {"aria-haspopup":"dialog","aria-expanded":tools,"data-more":"composer"})
      : action(Attach, "첨부", add);
    const message = h("textarea", {
      rows: phone ? 1 : 2, "aria-label": target || "메시지", value: draft, placeholder:phone ? "메시지 입력" : placeholder, onKeyDown,
      onChange: event => write(event.target.value)
    });
    const mic = action(Microphone, "말하기", speak);
    const submit = action(Send, label, send, { className: phone ? "phoneSubmit" : "send", disabled });
    const frame = {
      ref:box, "data-density":density, "data-part": "input",
      "data-theme": theme
    };
    if (voice) return h("div", { ...frame, className: "voiceComposer" },
      h(recording), h("div", { className: "proofActions" },
        h(Button, { onClick: voice.cancel }, "취소"),
        h(Button, { className: "primary", onClick: voice.finish, disabled }, "녹음 완료")));
    return phone
      ? h(React.Fragment,null, h("div", { ...frame, className: "phonewrite" }, attach, inlineReply && replyTarget, message, !hiddenModel && model, !compact && mic, submit),
          hasToolsMenu && tools && h(Tools, { model:hiddenModel, replyTarget:hiddenReply ? replyTarget : null, attach:add, talk:speak, close }))
      : h("div", { className: "compose" }, h("div", frame, file, message,
          h("div", { className: "line" }, attach, replyTarget, h("span", { className: "grow" }), model, mic, submit)));
  };
}

class NaraWaveform extends HTMLElement {
  connectedCallback() {
    if (this.childElementCount) return;
    const levels = [3,5,9,15,12,8,4,3,6,18,27,23,14,19,31,26,17,8,12,5,3,4,7,13,18,12,6,5,8,20,30,36,27,21,14,18,10,6,3,6,11,18,15,10,20,29,21,12,7,4];
    for (const [index, level] of levels.entries()) {
      const bar = document.createElement("i");
      bar.style.setProperty("--sample", level / Math.max(...levels));
      bar.style.setProperty("--phase", -index);
      this.append(bar);
    }
  }
}
customElements.define("nara-waveform", NaraWaveform);
