const UsageStatus = (() => {
  const samples = {
    normal: { label: "일반", remaining: [72, 48] },
    near: { label: "한 계정 임박", remaining: [12, 48] },
    several: { label: "여러 계정 임박", remaining: [12, 8] },
    exhausted: { label: "소진", remaining: [0, 48] },
    mixed: { label: "소진과 임박", remaining: [0, 12] },
    unknown: { label: "미확인", remaining: [null, null] },
    off: { label: "임박 알림 끔", remaining: [12, 8], threshold: 0 },
  };
  const threshold = (choice = 0) => [20, 15, 10, 0][choice] ?? 20;
  const state = (remaining, limit = threshold()) => {
    if (!Number.isFinite(remaining) || remaining < 0 || remaining > 100) return "unknown";
    if (remaining === 0) return "exhausted";
    return remaining <= limit ? "near" : "normal";
  };
  function summary(values, limit) {
    let exhausted = 0;
    let near = 0;
    for (const value of values) {
      const kind = state(value, limit);
      if (kind === "exhausted") exhausted++;
      if (kind === "near") near++;
    }
    const labels = [];
    if (exhausted) labels.push(exhausted + "개 소진");
    if (near) labels.push(near + "개 임박");
    return {
      kind: exhausted && near ? "mixed" : exhausted ? "exhausted" : near ? "near" : "normal",
      text: labels.join(" · "),
    };
  }
  function Indicator({ remaining, limit }) {
    const { kind, text } = summary(remaining, limit);
    if (!text) return null;
    return e.jsx("span", {
      className: "usageIndicator warning",
      "data-state": kind,
      children: text,
    });
  }
  function Balance({ remaining, limit }) {
    const kind = state(remaining, limit);
    const labels = {
      unknown: "미확인",
      exhausted: "소진",
      near: "임박 · " + remaining + "% 남음",
      normal: remaining + "% 남음",
    };
    return e.jsx("b", {
      className: kind === "unknown" ? "muted" : kind === "normal" ? "" : "warning",
      "data-state": kind,
      children: labels[kind],
    });
  }
  function Entry({ remaining, limit, onOpen, mobile }) {
    const indicator = e.jsx(Indicator, { remaining, limit });
    return mobile
      ? e.jsx(SettingRow, { title: "사용량", icon: im, onClick: onOpen, children: indicator })
      : e.jsxs(Button, { icon: im, className: "use", onClick: onOpen, children: ["사용량", indicator] });
  }
  return { samples, threshold, state, summary, Indicator, Balance, Entry };
})();
