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

class PanelSurface extends React.Component {
  getSnapshotBeforeUpdate(previous) {
    const field = previous.inputRef?.current;
    if (!field || previous.placement === this.props.placement || document.activeElement !== field) return null;
    return [field.selectionStart, field.selectionEnd, field.selectionDirection];
  }

  componentDidUpdate(previous, state, range) {
    const field = this.props.inputRef?.current;
    if (!field || !range) return;
    field.focus({ preventScroll:true });
    field.setSelectionRange(...range);
  }

  render() {
    const { placement, label, dismiss, children, inputRef, ...props } = this.props;
    const panel = e.jsx("aside", { ...props, "aria-label": label, "data-placement": placement, children });
    if (placement === "docked" || placement === "column") return panel;
    const cls = placement === "sheet-bottom" ? "taskSheetFrame" : "other";
    return e.jsx(ModalDialog, { cls:cls+" panelSurface", label, dismiss, children:panel });
  }
}
