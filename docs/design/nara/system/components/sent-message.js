const SentMessage = (() => {
  const states = {
    sent: "보낸 메시지 복사",
    copied: "복사됨",
    failed: "다시 복사",
  };
  const clock = new Intl.DateTimeFormat("ko-KR", { hour: "numeric", minute: "2-digit", hour12: true });
  function time(value) {
    if (typeof value === "string" && /^([01]?[0-9]|2[0-3]):[0-5][0-9]$/.test(value)) {
      const [h, m] = value.split(":").map(Number);
      return { dateTime: value.padStart(5, "0"), label: clock.format(new Date(2000, 0, 1, h, m)) };
    }
    if (value == null || value === "") return null;
    const sent = new Date(value);
    if (!Number.isFinite(sent.getTime())) return null;
    return { dateTime: sent.toISOString(), label: clock.format(sent) };
  }
  function create(text, file) {
    return { text, file, sentAt: Date.now() };
  }
  async function copy(text) {
    if (!navigator.clipboard?.writeText) return { ok: false, message: "이 화면에서는 복사할 수 없어요." };
    try {
      await navigator.clipboard.writeText(text);
      return { ok: true, message: "복사했어요." };
    } catch {
      return { ok: false, message: "복사하지 못했어요. 권한을 확인해 주세요." };
    }
  }
  function Footer({ sentAt, text, initial = "sent" }) {
    const [state, setState] = React.useState(initial);
    const sent = time(sentAt);
    const timer = React.useRef();
    React.useEffect(() => () => clearTimeout(timer.current), []);
    const handleCopy = async (event) => {
      event.stopPropagation();
      const result = await copy(text);
      document.dispatchEvent(new CustomEvent("nara-copy-result", { detail: result }));
      setState(result.ok ? "copied" : "failed");
      clearTimeout(timer.current);
      timer.current = setTimeout(() => setState("sent"), 2000);
    };
    return e.jsxs("div", {
      className: "naraMineCopyRow",
      "data-part": "sent-message-footer",
      "data-state": state,
      children: [
        sent && e.jsx("time", { dateTime: sent.dateTime, "aria-label": "보낸 시각 " + sent.label, children: sent.label }),
        text && e.jsx(Button, {
          className: "naraMineCopyBtn",
          "data-testid": "sent-msg-copy-btn",
          "data-copied": String(state === "copied"),
          title: states[state],
          onClick: handleCopy,
          children: e.jsx("svg", {
            "aria-hidden": true, width: 14, height: 14, viewBox: "0 0 24 24", stroke: "currentColor",
            fill: "none", strokeWidth: 1.7, strokeLinejoin: "round", strokeLinecap: "round",
            children: e.jsx("path", { d: NaraIcons.paths[state === "copied" ? "ok" : state === "failed" ? "warn" : "copy"] }),
          }),
        }),
      ],
    });
  }
  function Message({ text, file, sentAt, className, initial, children }) {
    return e.jsxs(e.Fragment, {
      children: [
        e.jsx("div", { className: joinClasses("mine", className), "data-part": "sent-message", children: children ?? (file ? [file,text].filter(Boolean).join(" · ") : text) }),
        e.jsx(Footer, { sentAt, text, initial }),
      ],
    });
  }
  function mount(container, text, sentAt) {
    const slot = document.createElement("div");
    slot.className = "sentSlot";
    container.append(slot);
    ReactDOM.createRoot(slot).render(React.createElement(Message, { text, sentAt }));
  }
  return Object.assign(Message, { Footer, states, create, copy, time, mount });
})();
