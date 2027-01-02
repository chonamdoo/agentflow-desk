const NotificationSave = (() => {
  const examples = {
    normal: "정상", denied: "저장 실패", repeated: "다시 실패", mismatch: "값 불일치", switched: "서버 변경",
  };
  function useSave(edge, commit) {
    const example = urlParams.get("noticeSave") || (edge ? "denied" : "normal");
    const [failed, setFailed] = React.useState(() =>
      ["denied", "repeated"].includes(example) ? { automation:false } : null);
    const [status, setStatus] = React.useState(() => failed ? "denied" : example);
    const [message, say] = React.useState("");
    const [detail, report] = React.useState("");
    const timer = React.useRef(null);
    React.useEffect(() => () => clearTimeout(timer.current), []);
    const save = (changes, summary, names) => {
      if (timer.current) return;
      if (!Object.keys(changes).length) {
        say("이미 같은 분류 구성이에요.");
        return;
      }
      if (failed) {
        setFailed(prev => ({ ...prev, ...changes }));
        setStatus("denied");
        say("");
        return;
      }
      apply(changes, summary, names);
    };
    function apply(changes, summary, names) {
      for (const [key, value] of Object.entries(changes)) commit("_nc_" + key, value);
      report("저장한 항목 · " + names(changes));
      setStatus("saved");
      setFailed(null);
      say(summary);
    }
    const retry = names => {
      if (!failed || timer.current) return;
      setStatus("saving");
      say("");
      timer.current = setTimeout(() => {
        timer.current = null;
        if (example === "repeated") setStatus("repeated");
        else apply(failed, "알림 설정을 저장했어요.", names);
      }, 650);
    };
    return { status, save, busy:status === "saving", failed, retry, say, message, detail };
  }
  function Notice({ state, names }) {
    const { status, busy, failed } = state;
    const message = {
      denied: "저장하지 못해 이전 값을 유지했어요.",
      repeated: "다시 저장하지 못했어요. 연결을 확인해 주세요.",
      saving: "변경한 항목만 다시 저장하고 있어요.",
      mismatch: "저장 결과가 달라 서버에서 확인한 값을 표시해요.",
      switched: "서버가 바뀌어 이전 서버의 변경을 적용하지 않았어요.",
      saved: state.message,
    }[status];
    if (!message) return null;
    const error = ["denied", "repeated", "mismatch"].includes(status);
    return React.createElement("div", { className:"netline noticeSave" + (error ? " isError" : ""),
      "data-part":"notification-save", "data-case":status },
      React.createElement("span", { className:"netlabel", role:"status" },
        message, failed && React.createElement("small", null, "저장할 항목 · " + names(failed))),
      failed && React.createElement(InlineActions, { kind:"retry", primaryId:"notifications-retry-btn",
        disabled:busy, onPrimary:()=>state.retry(names) }));
  }
  return { examples, useSave, Notice };
})();
