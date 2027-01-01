function ModalDialog({ dismiss: l, children: i, label: r, cls: c = "", trigger }) {
  const u = React.useRef(null);
  React.useLayoutEffect(() => {
    const d = u.current;
    const before = document.activeElement;
    d.showModal();
    d.focus({ preventScroll:true });
    return () => {
      d.close();
      if (before?.isConnected && !before.closest("[inert],[hidden]")) before.focus({ preventScroll:true });
    };
  }, []);
  return (
    e.jsx(NaraControls.Dialog, {
      ...trigger,
      ref: u,
      className: c,
      "aria-label": r,
      onCancel: (d) => {
        if (d.target !== d.currentTarget) return;
        d.stopPropagation();
        d.preventDefault();
        l();
      },
      onClick: (d) => {
        d.target === d.currentTarget && c !== "flowPhone" && l();
      },
      children: e.jsx("div", { className: "inside", children: i }),
    })
  );
}
