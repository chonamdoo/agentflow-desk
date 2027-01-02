function SurfaceCard({ children: l, style: i, ...r }) {
  return e.jsx("div", {
    ...r,
    style: {
      border: "1px solid var(--line)",
      borderRadius: "var(--r2)",
      background: "var(--card)",
      padding: "var(--s3u)",
      display: "grid",
      gap: "var(--s2u)",
      minWidth: 0,
      ...i,
    },
    children: l,
  });
}

const cc = {
  background: "var(--s2)",
  border: "1px solid var(--line)",
  borderRadius: "var(--s2u)",
  padding: "7px 10px",
  color: "var(--fg)",
  width: "100%",
  minWidth: 0,
};
const MC = {
  background: "var(--s2)",
  color: "var(--fg)",
  minHeight: "var(--control-hit, var(--sz-control-normal))",
  padding: "var(--s1_5u) var(--s3u)",
  borderRadius: "var(--sz-control-radius)",
};
const ZM = {
  background: "var(--solid)",
  color: "var(--ink)",
  minHeight: "var(--control-hit, var(--sz-control-normal))",
  padding: "var(--s1_5u) var(--s3u)",
  borderRadius: "var(--sz-control-radius)",
  fontWeight: 600,
};
const Wt = { display: "flex", flexWrap: "wrap", gap: "var(--s2u)", alignItems: "center", minWidth: 0 };
const On = {
  display: "flex",
  justifyContent: "space-between",
  alignItems: "baseline",
  flexWrap: "wrap",
  gap: "var(--s2u)",
  padding: "4px 0",
  borderBottom: "1px solid var(--line)",
};
const Wl = { display: "grid", gap: 5, fontSize: 13, color: "var(--fg2)", minWidth: 0 };
const Rm = {
  display: "grid",
  gridTemplateColumns: "repeat(auto-fit, minmax(min(220px, 100%), 1fr))",
  gap: 10,
  minWidth: 0,
};
const EM = (l) => ({
  ...MC,
  background: l ? "var(--sel)" : "var(--s1)",
  color: l ? "var(--fg)" : "var(--fg3)",
  border: l ? "1px solid var(--edge)" : "1px solid var(--line)",
});
function DetailAction({ primary: l, active: i, danger: r, children: c, style: u, ...d }) {
  return e.jsx(NaraControls.Button, {
    type: "button",
    className: l ? "primary" : i ? "on" : void 0,
    style: {
      ...(l ? ZM : i ? EM(!0) : MC),
      ...(r ? { color: "var(--red)", border: "1px solid var(--line)" } : null),
      ...u,
    },
    ...d,
    children: c,
  });
}
