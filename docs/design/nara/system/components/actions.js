const InlineActions = (() => {
  const cases = {
    cancelChange: { primary: "변경 취소" },
    retryHandoff: { secondary: "변경 취소", primary: "다시 시도" },
    retryWithModel: { secondary: (model) => model + " 계속 사용", primary: "다시 시도" },
    retry: { primary: "다시 시도" },
    resume: { secondary: "멈추기", primary: "계속하기" },
    retryTask: { secondary: "결과 보기", primary: "실패한 작업만 다시 시도" },
    inspect: { primary: "내용 확인" },
    review: { secondary: "수정 요청", primary: "검토하기" },
    usageLimit: { secondary: "한도 상세 보기", primary: "다른 계정으로 시작" },
    confirmAlternate: { secondary: "취소", primary: "새 대화 시작" },
    returnToThread: { primary: "원래 대화로 돌아가기" },
    resetPermissions: { secondary: "취소", primary: "두 권한 초기화" },
    copyDiagnostics: { secondary: "취소", primary: "복사 확인" },
    cancel: { primary: "취소" },
  };
  function Actions({ kind, value, onPrimary, onSecondary, disabled, primaryTitle, secondaryTitle, primaryId, secondaryId }) {
    const config = cases[kind];
    if (!config) return null;
    const action = (name, handler, title) => {
      if (!handler || !config[name]) return null;
      const label = typeof config[name] === "function" ? config[name](value) : config[name];
      return e.jsx(Button, {
        className: "textAction",
        "data-priority": name,
        "data-testid": name === "primary" ? primaryId : secondaryId,
        disabled,
        onClick: handler,
        title,
        "aria-label": title && title !== label ? label+" · "+title : undefined,
        children: label,
      });
    };
    return e.jsxs("div", {
      "data-part": "inline-actions",
      "data-kind": kind,
      className: "textActions",
      children: [action("secondary", onSecondary, secondaryTitle), action("primary", onPrimary, primaryTitle)],
    });
  }
  return Object.assign(Actions, { cases });
})();
