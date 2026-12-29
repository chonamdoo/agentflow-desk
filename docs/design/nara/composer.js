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
  return function NaraComposer({ voice, phone, draft, write, open, send, disabled, label, placeholder, file, model, onKeyDown }) {
    const action = (icon, title, onClick, props) =>
      h(Button, { icon, title, onClick, className: phone ? "inputTool" : "", ...props });
    const attach = action(Attach, "첨부", () => open("attach"));
    const message = h("textarea", {
      rows: phone ? 1 : 2, "aria-label": "메시지", value: draft, placeholder, onKeyDown,
      onChange: event => write(event.target.value)
    });
    const mic = action(Microphone, "말하기", () => open("listen"));
    const submit = action(Send, label, send, { className: phone ? "" : "send", disabled });
    const frame = {
      "data-part": "input",
      "data-theme": document.documentElement.classList.contains("light") ? "light" : "dark"
    };
    if (voice) return h("div", { ...frame, className: "voiceComposer" },
      h(recording), h("div", { className: "proofActions" },
        h(Button, { onClick: voice.cancel }, "취소"),
        h(Button, { className: "primary", onClick: voice.finish, disabled }, "녹음 완료")));
    return phone
      ? h("div", { ...frame, className: "phonewrite" }, attach, message, mic, submit)
      : h("div", { className: "compose" }, h("div", frame, file, message,
          h("div", { className: "line" }, attach, h("span", { className: "grow" }), model, mic, submit)));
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
