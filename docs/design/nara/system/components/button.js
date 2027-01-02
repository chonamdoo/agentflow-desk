function Button({
  icon: l,
  title: i,
  onClick: r,
  children: c,
  className: u = "",
  active: d,
  size: h = 17,
  ...x
}) {
  return e.jsxs(NaraControls.Button, {
    type: "button",
    title: i,
    "aria-label": i,
    className: joinClasses(!c && "icon", d && "on", u),
    onClick: r,
    ...x,
    children: [l && e.jsx(l, { size: h }), c],
  });
}
const CloseButton = (l, i = "닫기") => e.jsx(Button, { title: i, icon: or, onClick: l });
