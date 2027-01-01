const SettingsDetail = (() => {
  const pages = {
    permissionScope: ["safety", "실제 허용 범위"],
    suggestFollowup: ["conversation", "보조 모델과 추가 요청"],
    readReply: ["voice", "답변 읽기"],
    aboutVersions: ["about", "정보"],
    aboutHelp: ["about", "오픈소스 고지"],
    limitCard: ["conversation", "대화 속 한도 카드"],
  };
  function entry(page) {
    const review = urlParams.get("settingsReview");
    if (Object.hasOwn(pages, review) && pages[review][0] === page) return review;
    return "";
  }
  function Panel(props) {
    return e.jsx(["suggestFollowup", "readReply"].includes(props.name) ? AssistantExamples.Panel : StaticPanel, props);
  }
  function StaticPanel({ name, values = {}, set, navigate }) {
    const ref = React.useRef();
    const handlers = React.useRef();
    handlers.current = { navigate, set };
    React.useLayoutEffect(() => {
      const mount = {
        permissionScope: mountAccessDetails,
        limitCard: mountAccessDetails,
        aboutVersions: mountAboutDetails,
        aboutHelp: mountAboutDetails,
      }[name];
      const host = ref.current;
      const cleanup = mount(host, {
        review: name,
        values,
        update: (key, value) => handlers.current.set?.(key, value),
        navigate: (screen) => handlers.current.navigate?.(screen),
      });
      return () => {
        cleanup?.();
        host.replaceChildren();
      };
    }, [name]);
    return e.jsx("div", { ref, className: "settingsDetail", "data-part": name });
  }
  return { Panel, pages, entry };
})();
