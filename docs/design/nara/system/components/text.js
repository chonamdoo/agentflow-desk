const NaraText = (() => {
  const examples = {
    "알림 잠시 끄기": "새 메시지를 받은 뒤 모든 기기에서 알림 잠시 끄기",
    "확인이 필요한 요청": "응답 기한이 지나기 전에 확인이 필요한 요청과 승인 알림",
    "기기 알림 권한": "기기 알림 권한과 잠금 화면에서의 미리보기 설정",
    "녹음 전 안내": "녹음 전에 처리 위치와 권한을 확인해야 하는 경우",
    "알림 · 말하기": "알림과 말하기 및 음성 입력에 사용하는 기기 설정",
    "알림과 음성": "알림과 음성 입력에 사용하는 기기 설정과 이용 권한",
    "확인 필요": "메시지와 승인 요청 중 직접 확인이 필요한 항목",
    "대화 완료": "대화 완료",
    "업데이트": "앱과 명령줄 도구의 버전과 업데이트 알림",
    "프로바이더와 계정": "모든 프로젝트의 기본 프로바이더와 연결한 계정",
  };
  const example = (title, length = urlParams.get("labelExample")) => {
    if (typeof title !== "string" || !Object.hasOwn(examples, title)) return title;
    if (length === "token") return examples[title].replaceAll(" ","") + "ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890";
    return length === "long" ? examples[title] : title;
  };
  const policies = {
    label: ["한 줄", "항목 이름·대화 제목", "화살표와 스위치 자리를 남겨 두고 끝을 …로 줄여요."],
    preview: ["최대 두 줄", "목록 미리 보기", "상세 화면에서 전체 글을 읽을 수 있을 때만 두 줄에서 줄여요."],
    value: ["한 줄", "선택한 이름·경로", "선택 아이콘 앞에서 줄이고 목록을 열면 원문이 보여요."],
    fixed: ["한 줄 유지", "시간·수치·버전", "수치는 줄이지 않아요. 자리가 모자라면 한 덩어리로 다음 줄에 놓아요."],
    action: ["한두 줄", "버튼·메뉴", "뜻을 모두 표시해요. 먼저 버튼을 아래로 보내고 긴 문구는 줄을 나눠요."],
    body: ["전체 표시", "설명·오류·권한·확인·대화", "글이 길면 내용만큼 늘려요. 닫기와 확인은 따로 두고 본문에서 스크롤해요."],
  };
  function Text({ as = "span", policy = "label", children, ...props }) {
    const title = ["label", "preview", "value"].includes(policy) && typeof children === "string" ? children : undefined;
    return e.jsx(as, { title, "data-label-policy":policy, ...props, children });
  }
  function kind(content, navigate, sub, art) {
    const type = content?.type;
    if (type === ToggleSwitch) return "toggle";
    if (type === SelectField || type === SegmentControl) return "choice";
    if (navigate && !art) return "link";
    if (content || art) return "mixed";
    return "static";
  }
  return Object.assign(Text, { policies, kind, example });
})();
