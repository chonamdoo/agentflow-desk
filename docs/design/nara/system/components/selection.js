function toggleProps({ label, on, disabled, ...props }) {
  return {
    ...props, type: "button", role: "switch", "aria-label": label, "aria-checked": Boolean(on),
    "data-control": "switch", "data-control-state": disabled ? "disabled" : on ? "selected" : "idle",
    className: "switch sw", disabled: Boolean(disabled),
  };
}
function ToggleSwitch({ update, ...options }) {
  return e.jsx(NaraControls.Button, {
    ...toggleProps({ ...options, label: NaraText.example(options.label) }),
    onClick: () => update?.(!options.on),
    children: e.jsx("i", { "aria-hidden": true }),
  });
}
function switchMarkup(options) {
  const node = document.createElement("button");
  const { className, disabled, ...attributes } = toggleProps(options);
  node.className = className;
  node.disabled = disabled;
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, String(value));
  const knob = document.createElement("i");
  knob.setAttribute("aria-hidden", "true");
  node.append(knob);
  return node.outerHTML;
}
function SwitchRow({ label, sub, ...props }) {
  const description = React.useId();
  return e.jsx(SettingRow, {
    title: label,
    sub: sub && e.jsx("span", { id:description, children:sub }),
    children: e.jsx(ToggleSwitch, { label, "aria-describedby": sub ? description : undefined, ...props }),
  });
}
function SegmentControl({ labels, choices, label, active, set, disabled = false, variant }) {
  const items = choices ?? labels.map((text, value) => ({ value, text }));
  return e.jsx("div", {
    className: variant ? "naraChoices" : "segment",
    "data-variant": variant,
    role: label ? "group" : undefined,
    "aria-label": label,
    children: items.map(({ value, text, testId }) =>
      e.jsx(
        Button,
        {
          active: !variant && value === active,
          disabled,
          "data-testid": testId,
          "aria-pressed": value === active,
          onClick: () => set(value),
          children: variant ? e.jsx("span", { children: text }) : text,
        },
        choices ? value : text,
      ),
    ),
  });
}
function SelectField({ list: l, index: i = 0, set: r, label: c, disabled, groups, compact }) {
  const option = d => e.jsx(NaraControls.Option,{value:d,children:l[d]},d);
  return e.jsxs(NaraControls.Label, {
    className: "select",
    "data-compact":compact||undefined,
    children: [
      e.jsx(NaraText, { policy: "value", children: l[i] }),
      e.jsx(Er, { size: 14, "aria-hidden": true }),
      e.jsx(NaraControls.Select, {
        disabled,
        "aria-label": c,
        onKeyDown: (u) => {
          u.key === "Escape" &&
            CSS.supports("selector(select:open)") &&
            u.currentTarget.matches(":open") &&
            (u.preventDefault(),
            u.stopPropagation(),
            u.currentTarget.blur(),
            u.currentTarget.focus({ preventScroll: !0 }));
        },
        value: i,
        onChange: (u) => r(+u.target.value),
        children: groups?.length
          ? groups.map(([label,indices])=>e.jsx("optgroup",{label,children:indices.map(option)},label))
          : l.map((_,d)=>option(d)),
      }),
    ],
  });
}
