function SettingGroup({ children, label }) {
  return React.createElement("section", { "data-part":"settings-group", "aria-label":label, className:"settingGroup" }, children);
}
function SettingRow({ title, sub, children, icon, onClick, selected, art, trigger, next = true, titlePolicy, descriptionPolicy = "body" }) {
  const kind = NaraText.kind(children, onClick, sub, art);
  const limited = kind === "toggle" || kind === "link";
  const policy = titlePolicy ?? (limited && typeof title === "string" ? "label" : "body");
  return e.jsxs(onClick ? NaraControls.Button : "div", {
    ...trigger,
    onClick,
    type: onClick ? "button" : undefined,
    className: joinClasses("row", selected && "on"),
    "data-row-kind": kind,
    "data-part": "settings-row",
    "data-row-lines": sub ? "detail" : policy === "label" ? "single" : "content",
    children: [
      icon && e.jsx(icon, { size: 19 }),
      art,
      e.jsxs("div", {
        className: "grow",
        children: [
          e.jsx(NaraText, { as: "b", policy, children:NaraText.example(title) }),
          sub && e.jsx(NaraText, { as: "small", policy: descriptionPolicy, children:sub }),
        ],
      }),
      children,
      onClick && next && e.jsx(Bi, { size: 15, "aria-hidden": true }),
    ],
  });
}
const SettingsSection = (l, i, r, props) =>
  e.jsxs("section", {
    ...props,
    children: [
      e.jsxs("div", { className: "between subtitle", children: [e.jsx("h3", { children: l }), r] }),
      i,
    ],
  });
function StatusListButton({ prefix, title, status, active, onSelect, tone }) {
  return e.jsxs(NaraControls.Button, {
    type: "button",
    className: joinClasses("statusListButton", active && "on"),
    "data-part": "status-list-button",
    "aria-pressed": active,
    onClick: onSelect,
    children: [
      prefix && e.jsx(NaraText, { policy:"fixed", children:prefix }),
      e.jsx(NaraText, { children:title }),
      e.jsx(NaraText, { as:"strong", policy:"fixed", style:tone, children:status }),
    ],
  });
}
