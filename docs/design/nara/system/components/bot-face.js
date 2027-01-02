const resolveBotPreset = (l, i) => NaraBots.resolvePreset(l, i);
function BotFace({ id: l, preset: i }) {
  return NaraBots.renderFace(React.createElement, { id: l, preset: i, seed: true });
}
function BotPresetPicker({ value: l, apply: i, disabled: r = !1 }) {
  return e.jsx("div", {
    className: "profileGrid",
    role: "group",
    "aria-label": "봇 캐릭터",
    children: botPresets.map(([c], u) =>
      e.jsx(
        Button,
        {
          title: c,
          disabled: r,
          "aria-pressed": u === l,
          onClick: () => i(u),
          children: e.jsx(BotFace, { preset: u }),
        },
        c,
      ),
    ),
  });
}
