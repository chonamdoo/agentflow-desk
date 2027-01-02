function SearchInput({ value: l, set: i, hint: r, ...props }) {
  return e.jsxs(NaraControls.Label, {
    className: "search",
    children: [
      e.jsx(fd, { size: 16 }),
      e.jsx(NaraControls.Input, {
        ...props,
        type: "search",
        placeholder: r,
        "aria-label": r,
        value: l,
        onChange: (c) => i(c.target.value),
      }),
    ],
  });
}
