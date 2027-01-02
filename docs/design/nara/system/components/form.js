function FormSection({ title: l, hint: i, children: r }) {
  return e.jsxs("section", {
    className: "naraSection",
    children: [
      (l || i) &&
        e.jsxs("header", {
          children: [l && e.jsx("h3", { children: l }), i && e.jsx("p", { children: i })],
        }),
      e.jsx("div", { className: "naraFields", children: r }),
    ],
  });
}
function FormItem({ title: l, sub: i, children: r, onClick: c, disabled: u, avatar: d }) {
  const h = c ? NaraControls.Button : "div",
    x = Number.isInteger(d) ? botPresets[d] : null;
  return e.jsxs(h, {
    className: "naraItem",
    "data-row-kind": c && !r ? "link" : "mixed",
    "data-row-lines": i ? "detail" : c && !r && typeof l === "string" ? "single" : "content",
    onClick: c,
    disabled: u,
    "aria-label": c && typeof l == "string" ? l : void 0,
    children: [
      x && NaraBots.renderFace(React.createElement, { preset:d, size:36, seed:true }),
      e.jsxs("span", {
        className: "naraName",
        children: [e.jsx(NaraText, { as:"strong", policy: c && typeof l === "string" ? "label" : "body", children: l }), i && e.jsx(NaraText, { as:"small", policy:"body", children: i })],
      }),
      r,
      c && e.jsx(Bi, { size: 16, "aria-hidden": !0 }),
    ],
  });
}
function FormActions({ children: l }) {
  return e.jsx("div", { className: "naraActions", children: l });
}
function FormNotice({ children: l }) {
  return l
    ? e.jsxs("div", {
        role: "status",
        className: "naraNotice",
        children: [e.jsx(L0, { size: 16, "aria-hidden": !0 }), e.jsx("span", { children: l })],
      })
    : null;
}
function FormInput({ label: l, value: i, onChange: r, multiline: c, ...u }) {
  const d = c ? NaraControls.Multiline : NaraControls.Input;
  return e.jsxs(NaraControls.Label, {
    className: "naraField",
    children: [
      l,
      e.jsx(d, { ...u, rows: c ? 3 : void 0, value: i, onChange: (h) => r(h.target.value) }),
    ],
  });
}
function FormSelect({ label: l, value: i, onChange: r, options: c, ...u }) {
  return e.jsxs(NaraControls.Label, {
    className: "naraField",
    children: [
      l,
      e.jsx(NaraControls.Select, {
        ...u,
        value: i,
        onChange: (d) => r(d.target.value),
        children: c.map((d) => {
          const v = typeof d === "object" && d !== null ? d.value : d,
            lb = typeof d === "object" && d !== null ? d.label : d;
          return e.jsx(NaraControls.Option, { value: v, children: lb }, v);
        }),
      }),
    ],
  });
}
