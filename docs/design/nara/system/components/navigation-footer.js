function NavigationFooter({ usage, updateState, settingsOpen, onOpen }) {
  return e.jsxs("footer", {
    children: [
      e.jsx(UsageStatus.Entry, { ...usage, onOpen: () => onOpen("usage") }),
      e.jsx(UpdateStatus.Entry, {
        status: updateState,
        active: settingsOpen,
        onOpen: () => onOpen("settings"),
      }),
    ],
  });
}
