use super::NaraDisplayLang;

macro_rules! define_ui_copy_keys {
    ($($variant:ident => ($name:literal, $ko:literal, $en:literal $(,)?)),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum UiCopyKey {
            $($variant),*
        }

        impl UiCopyKey {
            pub const ALL: &'static [UiCopyKey] = &[
                $(UiCopyKey::$variant),*
            ];

            pub const fn key_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),*
                }
            }

            pub const fn ko(self) -> &'static str {
                match self {
                    $(Self::$variant => $ko),*
                }
            }

            pub const fn en(self) -> &'static str {
                match self {
                    $(Self::$variant => $en),*
                }
            }

            pub const fn text(self, lang: NaraDisplayLang) -> &'static str {
                match lang {
                    NaraDisplayLang::Ko => self.ko(),
                    NaraDisplayLang::En => self.en(),
                }
            }
        }
    };
}

define_ui_copy_keys!(
    ShellSetup => ("shell.setup", "초기 설정", "Setup"),
    ShellConfirm => ("shell.confirm", "확인", "Review"),
    ShellChat => ("shell.chat", "대화", "Chat"),
    ShellConnections => ("shell.connections", "연결 · 채널", "Connections & Channels"),
    ShellSchedule => ("shell.schedule", "일정", "Schedule"),
    ShellHealthStudio => ("shell.health_studio", "운영 점검", "Operations"),
    ShellReports => ("shell.reports", "사용량 · 리포트", "Usage & Reports"),
    ShellAutomations => ("shell.automations", "자동화 관리", "Automations"),
    ShellFactoryIncidents => ("shell.factory_incidents", "팩토리 · 장애", "Factory & Incidents"),
    ShellStudiosThink => ("shell.studios_think", "스튜디오 · 생각", "Studios & Think"),
    ShellSettings => ("shell.settings", "설정", "Settings"),
    ShellSettingsClose => ("shell.settings_close", "설정 닫기", "Close settings"),
    ShellSettingsBack => ("shell.settings_back", "← 앱으로 돌아가기", "← Back to app"),
    ShellSettingsSearch => ("shell.settings_search", "설정 검색", "Search settings"),
    ShellAgentConfig => ("shell.agent_config", "에이전트 구성", "Agent Config"),
    ShellProject => ("shell.project", "프로젝트", "Project"),
    ShellStatusAllStopped => ("shell.status.all_stopped", "전체 정지", "All stopped"),
    ShellStatusReconnecting => ("shell.status.reconnecting", "다시 연결 중…", "Reconnecting…"),
    ShellStatusDisconnected => ("shell.status.disconnected", "연결이 끊겼어요", "Disconnected"),
    ShellStatusReconnectAction => ("shell.status.reconnect_action", "다시 연결", "Reconnect"),
    ShellStatusRunning => ("shell.status.running", "실행 중", "Running"),
    ShellStatusReady => ("shell.status.ready", "준비됨", "Ready"),
    ShellStatusBeforeStart => ("shell.status.before_start", "시작 전", "Not started"),
    ShellQaDevice => ("shell.qa_device", "QA · 기기", "QA · Device"),
    ShellQaDeviceClose => ("shell.qa_device_close", "QA · 기기 닫기", "Close QA · Device"),
    ShellSidebarToggle => ("shell.sidebar_toggle", "왼쪽 목록", "Sidebar"),
    ShellSidebarCollapse => ("shell.sidebar_collapse", "사이드바 접기", "Collapse sidebar"),
    ShellRightPanel => ("shell.right_panel", "오른쪽 목록", "Right panel"),
    ShellWorkPanel => ("shell.work_panel", "작업 패널", "Work panel"),
    ShellThreadPanel => ("shell.thread_panel", "스레드", "Thread"),
    ShellThreadBlockedByMirror => ("shell.thread_blocked_by_mirror", "좁은 창에서 실행 화면이 열려 있어 스레드 칸을 닫아 두었어요", "Thread panel is closed while the live screen is open in a narrow window"),
    ShellPinConversation => ("shell.pin_conversation", "대화 고정", "Pin conversation"),
    ShellPinDisabledHint => ("shell.pin_disabled_hint", "대화를 시작하면 고정할 수 있어요", "Start a conversation to pin it"),
    ShellWorkPanelUnavailable => ("shell.work_panel_unavailable", "대화 화면에서만 작업 패널을 열 수 있어요", "Work panel is only available in a conversation"),
    ShellWorkPanelGeneralUnavailable => ("shell.work_panel_general_unavailable", "프로젝트 대화에서만 작업 패널을 열 수 있어요", "Work panel is only available in a project conversation"),
    ShellNewBot => ("shell.new_bot", "새 봇", "New bot"),
    ShellStartFreshHome => ("shell.start_fresh_home", "새 대화로 비우기", "Start fresh conversation"),
    ShellWorkingCount => ("shell.working_count", "작업 중", "Working"),
    ComposerOfflineKeepDraft => ("composer.offline_keep_draft", "글은 남겨 두고, 이어지면 보낼 수 있어요", "Your draft is saved and can be sent when reconnected"),
    ComposerMicDisabledHint => ("composer.mic_disabled_hint", "연결된 대화에서만 말하기를 쓸 수 있어요", "Voice input requires a connected conversation"),
    ShellDiffPr => ("shell.diff_pr", "Diff · PR", "Diff · PR"),
    ShellDiffBranch => ("shell.diff_branch", "브랜치", "Branch"),
    ShellNoDiffChanges => ("shell.no_diff_changes", "변경 사항 없음", "No changes"),
    SidebarSearchPlaceholder => ("sidebar.search_placeholder", "대화·프로젝트 검색", "Search chats & projects"),
    SidebarNoMatchingChats => ("sidebar.no_matching_chats", "맞는 대화가 없어요.", "No matching conversations."),
    SidebarShowAll => ("sidebar.show_all", "전체 보기", "Show all"),
    SidebarEmptyTitle => ("sidebar.empty_title", "아직 대화가 없어요", "No conversations yet"),
    SidebarEmptySearch => ("sidebar.empty_search", "검색 결과가 없어요", "No matching results"),
    SidebarMoreActions => ("sidebar.more_actions", "추가 작업", "More actions"),
    SidebarOpenInWeb => ("sidebar.open_in_web", "웹으로 열기", "Open in web"),
    SidebarThemeLight => ("sidebar.theme_light", "라이트 테마", "Light theme"),
    SidebarThemeDark => ("sidebar.theme_dark", "다크 테마", "Dark theme"),
    SidebarSearchHistory => ("sidebar.search_history", "대화 기록 검색", "Search history"),
    SidebarNewChat => ("sidebar.new_chat", "새 대화", "New chat"),
    SidebarSearch => ("sidebar.search", "검색", "Search"),
    SidebarStopAll => ("sidebar.stop_all", "모두 멈추기", "Stop all"),
    SidebarStoppedAll => ("sidebar.stopped_all", "모두 멈춤", "All stopped"),
    SidebarTools => ("sidebar.tools", "작업 도구", "Tools"),
    SidebarUsage => ("sidebar.usage", "사용량", "Usage"),
    SidebarProjectlessChat => ("sidebar.projectless_chat", "프로젝트 없이 대화", "Chat without a project"),
    SidebarBots => ("sidebar.bots", "봇", "Bots"),
    SidebarProjects => ("sidebar.projects", "프로젝트", "Projects"),
    SidebarInbox => ("sidebar.inbox", "확인 필요", "Inbox"),
    SidebarReports => ("sidebar.reports", "사용량 · 리포트", "Usage & Reports"),
    SidebarSchedule => ("sidebar.schedule", "일정", "Schedule"),
    SidebarAutomations => ("sidebar.automations", "자동화", "Automations"),
    SidebarConnections => ("sidebar.connections", "연결 · 채널", "Connections"),
    SidebarOperations => ("sidebar.operations", "운영 점검", "Operations"),
    SidebarFactoryIncidents => ("sidebar.factory_incidents", "팩토리 · 장애", "Factory & Incidents"),
    SidebarPinned => ("sidebar.pinned", "고정됨", "Pinned"),
    SidebarRecent => ("sidebar.recent", "최근 대화", "Recent"),
    SidebarRooms => ("sidebar.rooms", "대화방", "Rooms"),
    SidebarShowMore => ("sidebar.show_more", "더 보기", "Show more"),
    SidebarShowLess => ("sidebar.show_less", "접기", "Show less"),
    ProjectTabChat => ("project.tab_chat", "대화", "Chat"),
    ProjectTabTasksPr => ("project.tab_tasks_pr", "작업 · PR", "Tasks · PR"),
    ProjectTabQa => ("project.tab_qa", "QA", "QA"),
    ProjectTabFactory => ("project.tab_factory", "팩토리 · 장애", "Factory & Incidents"),
    ProjectWorkflows => ("project.workflows", "작업 흐름", "Workflows"),
    ProjectNewTask => ("project.new_task", "새 작업", "New task"),
    ProjectRemove => ("project.remove", "프로젝트 제거", "Remove project"),
    SettingsGroupPersonal => ("settings.group.personal", "개인 설정", "Personal"),
    SettingsGroupWorkspace => ("settings.group.workspace", "작업 공간", "Workspace"),
    SettingsGroupSystem => ("settings.group.system", "시스템", "System"),
    SettingsGroupMe => ("settings.group.me", "나", "Me"),
    SettingsGroupWork => ("settings.group.work", "일하기", "Work"),
    SettingsGroupConnections => ("settings.group.connections", "연결", "Connections"),
    SettingsGroupOther => ("settings.group.other", "기타", "Other"),
    SettingsSearchEmpty => ("settings.search.empty", "검색 결과가 없어요.", "No matching settings."),
    SettingsBackToList => ("settings.nav.back_to_list", "← 목록으로", "← Settings list"),
    SettingsPhoneOptInTitle => ("settings.phone.optin.title", "Tailscale 원격 접속을 켤까요?", "Turn on Tailscale remote access?"),
    SettingsPhoneOptInBody => ("settings.phone.optin.body", "원격 접속은 기본으로 꺼져 있습니다. 켜면 이 Mac으로 HTTPS 연결을 열고 일회용 QR 코드를 만듭니다.", "Remote access stays off by default. Turning it on opens an HTTPS link to this Mac and creates a one-time QR code."),
    SettingsPhoneOptInConfirm => ("settings.phone.optin.confirm", "켜고 QR 만들기", "Turn on & create QR"),
    SettingsPhoneQrHide => ("settings.phone.qr.hide", "숨기기", "Hide"),
    SettingsPhoneQrHideNotice => ("settings.phone.qr.hide_notice", "숨겨도 이미 발급한 코드는 만료 전까지 유효합니다.", "Hiding only clears this screen. Issued codes stay valid until expiry."),
    SettingsRemoteLocalOnlyNotice => ("settings.remote.local_only_notice", "네이티브 폴더 선택 · 로컬 키체인 · Mac 로컬 브라우저 연동이 비활성화되어 있습니다.", "Native folder picker, local keychain, and Mac local browser actions are disabled while viewing remotely."),
    SettingsTabGeneral => ("settings.tab.general", "일반", "General"),
    SettingsTabModels => ("settings.tab.models", "모델 · 프로바이더", "Models & Providers"),
    SettingsTabCodeReview => ("settings.tab.code_review", "코드 리뷰", "Code Review"),
    SettingsTabEnvironment => ("settings.tab.environment", "시크릿 · 환경", "Secrets & Environment"),
    SettingsTabMedia => ("settings.tab.media", "미디어 · 음성", "Media & Voice"),
    SettingsTabUpdatesNetwork => ("settings.tab.updates_network", "업데이트 · 네트워크", "Updates & Network"),
    SettingsTabShortcuts => ("settings.tab.shortcuts", "단축키", "Shortcuts"),
    SettingsTabAbout => ("settings.tab.about", "정보", "About"),
    SettingsLinkGeneralTitle => ("settings.link.general.title", "일반", "General"),
    SettingsLinkGeneralDetail => ("settings.link.general.detail", "테마와 색상, 개인정보·기기 권한, 대화 방식과 앱 정보", "Theme, colors, privacy, device permissions, chat behavior, and app info"),
    SettingsLinkMediaTitle => ("settings.link.media.title", "알림과 음성", "Alerts & Voice"),
    SettingsLinkMediaDetail => ("settings.link.media.detail", "알림음, 받아쓰기, 음성 읽기와 이미지 생성", "Sounds, dictation, speech output, and image generation"),
    SettingsLinkShortcutsTitle => ("settings.link.shortcuts.title", "단축키", "Shortcuts"),
    SettingsLinkShortcutsDetail => ("settings.link.shortcuts.detail", "화면 이동, 패널과 작성기 키보드 조작", "Navigation, panels, and composer keyboard shortcuts"),
    SettingsLinkModelsTitle => ("settings.link.models.title", "프로바이더와 계정", "Providers & Accounts"),
    SettingsLinkModelsDetail => ("settings.link.models.detail", "기본 모델, 보조 모델, 프로바이더와 계정 추가", "Default models, helpers, providers, and accounts"),
    SettingsLinkCodeReviewTitle => ("settings.link.code_review.title", "코드 리뷰", "Code Review"),
    SettingsLinkCodeReviewDetail => ("settings.link.code_review.detail", "병렬 리뷰, 계정별 리뷰어 슬롯, 대체 순서와 라운드", "Parallel review, reviewer slots, fallbacks, and rounds"),
    SettingsLinkReviewOutcomesTitle => ("settings.link.review_outcomes.title", "코드 리뷰 평가", "Review Outcomes"),
    SettingsLinkReviewOutcomesDetail => ("settings.link.review_outcomes.detail", "프로젝트별 후속 수정과 모델별 리뷰 결과", "Follow-up fixes and review results by model"),
    SettingsLinkEnvironmentTitle => ("settings.link.environment.title", "권한과 프로젝트", "Permissions & Projects"),
    SettingsLinkEnvironmentDetail => ("settings.link.environment.detail", "실행 권한, 프로젝트 환경, 시크릿과 GitHub", "Execution permissions, environments, secrets, and GitHub"),
    SettingsLinkBotsTitle => ("settings.link.bots.title", "봇 관리", "Bots"),
    SettingsLinkBotsDetail => ("settings.link.bots.detail", "프로필, 색상과 자동화", "Profiles, colors, and automations"),
    SettingsLinkFlowTitle => ("settings.link.flow.title", "작업 흐름과 에이전트", "Workflows & Agents"),
    SettingsLinkFlowDetail => ("settings.link.flow.detail", "프로젝트 지침, 작업 단계, 팩토리와 예약 작업", "Project instructions, stages, factory, and schedules"),
    SettingsLinkConnectionsTitle => ("settings.link.connections.title", "연결", "Connections"),
    SettingsLinkConnectionsDetail => ("settings.link.connections.detail", "도구 MCP, 메신저·이메일 채널, 외부 봇 연결", "Tool MCPs, messenger & email channels, external bots"),
    SettingsLinkUsageTitle => ("settings.link.usage.title", "사용량과 예산", "Usage & Budget"),
    SettingsLinkUsageDetail => ("settings.link.usage.detail", "리포트, 비용, 예산 알림과 CSV 내보내기", "Reports, costs, budget alerts, and CSV export"),
    SettingsLinkUpdatesTitle => ("settings.link.updates.title", "서버와 업데이트", "Server & Updates"),
    SettingsLinkUpdatesDetail => ("settings.link.updates.detail", "네트워크, 앱 업데이트와 문제 해결 정보", "Network, app updates, and diagnostics"),
    SettingsLinkAboutTitle => ("settings.link.about.title", "정보", "About"),
    SettingsLinkAboutDetail => ("settings.link.about.detail", "앱·서버·도구 버전, 오픈소스 고지, 개인정보와 진단", "App, server, and CLI versions, open-source notices, privacy, and diagnostics"),
    SettingsLinkDevicesTitle => ("settings.link.devices.title", "휴대폰과 기기", "Phone & Devices"),
    SettingsLinkDevicesDetail => ("settings.link.devices.detail", "휴대폰 QR 연결, Tailscale 원격 접속과 연결된 기기", "Phone QR pairing, Tailscale remote access, and paired devices"),
    SettingsAppearanceTitle => ("settings.appearance.title", "외관 · 언어", "Appearance & Language"),
    SettingsAppearanceDesc => ("settings.appearance.desc", "화면 테마와 인터페이스 언어를 설정합니다.", "Choose your theme and interface language."),
    SettingsThemeRow => ("settings.theme.row", "화면 테마", "Theme"),
    SettingsThemeDark => ("settings.theme.dark", "다크", "Dark"),
    SettingsThemeLight => ("settings.theme.light", "라이트", "Light"),
    SettingsThemeToggle => ("settings.theme.toggle", "테마 전환", "Switch theme"),
    SettingsLanguageRow => ("settings.language.row", "표시 언어", "Display language"),
    SettingsLanguageDesc => ("settings.language.desc", "같은 서버의 Mac·웹 메뉴와 봇·그룹방의 기본 답변에 적용돼요. 받아쓰기 언어는 그대로예요.", "Applies to Mac and web menus on this server and default replies in bots and group rooms. Dictation language stays the same."),
    SettingsLanguageKo => ("settings.language.ko", "한국어", "한국어"),
    SettingsLanguageEn => ("settings.language.en", "English", "English"),
    SettingsLoadingRetry => ("settings.loading_retry", "설정을 불러오는 중입니다. 잠시 후 다시 시도해 주세요.", "Loading settings. Please try again shortly."),
    SettingsToggleOn => ("settings.toggle.on", "켜짐", "On"),
    SettingsToggleOff => ("settings.toggle.off", "꺼짐", "Off"),
    SettingsFollowupsTitle => ("settings.followups.title", "후속 제안 · 세션", "Follow-ups & Sessions"),
    SettingsFollowupsDesc => ("settings.followups.desc", "자동 후속 제안과 재시도·PR 피드백 동작을 제어합니다.", "Control follow-up suggestions, retries, and PR feedback."),
    SettingsFollowupsEnabled => ("settings.followups.enabled", "후속 제안 표시", "Show follow-up suggestions"),
    SettingsFollowupsEnabledDesc => ("settings.followups.enabled_desc", "응답 완료 후 다음 작업 제안을 버튼으로 표시합니다.", "Display suggested next steps after responses finish."),
    SettingsFollowupsSendOnClick => ("settings.followups.send_on_click", "클릭 시 즉시 전송", "Send on click"),
    SettingsFollowupsSendOnClickDesc => ("settings.followups.send_on_click_desc", "꺼두면 작성창에만 채우고 직접 전송합니다.", "When off, clicking fills the composer instead of sending."),
    SettingsPrFeedback => ("settings.pr_feedback.title", "PR 피드백 자동 전달", "Forward PR feedback"),
    SettingsPrFeedbackDesc => ("settings.pr_feedback.desc", "연결된 PR 리뷰 댓글과 실패 로그를 세션에 전달합니다.", "Send linked PR review comments and failure logs to the session."),
    SettingsAutoRetry => ("settings.auto_retry.title", "세션 자동 재시도", "Auto-retry sessions"),
    SettingsAutoRetryDesc => ("settings.auto_retry.desc", "일시적 오류 발생 시 작업을 자동으로 다시 시도합니다.", "Automatically retry tasks after transient failures."),
    SettingsCompactionTitle => ("settings.compaction.title", "자동 컨텍스트 압축", "Auto context compaction"),
    SettingsCompactionDesc => ("settings.compaction.desc", "컨텍스트 사용률이 임계값에 도달하면 오래된 대화를 요약합니다.", "Summarize older messages when context usage hits the threshold."),
    SettingsIdleCompactionTitle => ("settings.idle_compaction.title", "쉬는 대화 미리 압축", "Idle compaction"),
    SettingsIdleCompactionClarification => ("settings.idle_compaction.clarification", "지금은 1시간 캐시를 쓴 Claude 대화에만 적용돼요.", "Currently applies only to Claude conversations using 1-hour cache."),
    SettingsIdleCompactionSaved => ("settings.idle_compaction.saved", "유휴 압축 설정을 저장했습니다.", "Saved idle compaction settings."),
    SettingsIdleCompactionRangeError => ("settings.idle_compaction.range_error", "40부터 90까지의 정수를 넣어 주세요.", "Enter a whole number between 40 and 90."),
    SettingsShortcutsTitle => ("settings.shortcuts.title", "키보드 단축키", "Keyboard shortcuts"),
    SettingsShortcutsDesc => ("settings.shortcuts.desc", "주요 화면 이동과 편집에 쓰는 단축키 목록입니다.", "Shortcuts for navigation, panels, and composing."),
    SettingsSave => ("settings.action.save", "저장", "Save"),
    SettingsSaving => ("settings.action.saving", "저장 중", "Saving"),
    SettingsCancel => ("settings.action.cancel", "취소", "Cancel"),
    SettingsRefresh => ("settings.action.refresh", "새로고침", "Refresh"),
    SettingsApply => ("settings.action.apply", "적용", "Apply"),
    SettingsDelete => ("settings.action.delete", "삭제", "Delete"),
    SettingsAdd => ("settings.action.add", "추가", "Add"),
    SettingsEdit => ("settings.action.edit", "편집", "Edit"),
    SettingsClose => ("settings.action.close", "닫기", "Close"),
    SettingsOpen => ("settings.action.open", "열기", "Open"),
    SettingsEnabled => ("settings.state.enabled", "사용 중", "Enabled"),
    SettingsDisabled => ("settings.state.disabled", "비활성", "Disabled"),
    SettingsResponseStyleTitle => ("settings.response_style.title", "응답 말투", "Response style"),
    SettingsResponseStyleDesc => ("settings.response_style.desc", "에이전트 답변의 기본 톤과 형식을 선택합니다.", "Choose the default tone and format for agent replies."),
    SettingsComputerControlTitle => ("settings.computer_control.title", "컴퓨터 제어 · 권한", "Computer control & permissions"),
    SettingsComputerControlDesc => ("settings.computer_control.desc", "로컬 자동화에 필요한 macOS 권한 상태를 확인합니다.", "Check macOS permissions required for local automation."),
    SettingsDefaultsTitle => ("settings.defaults.title", "기본 동작", "Defaults"),
    SettingsAutomationsTitle => ("settings.automations.title", "자동화 기본 설정", "Automation defaults"),
    SettingsUpdatesTitle => ("settings.updates.title", "앱 업데이트", "App updates"),
    SettingsNetworkTitle => ("settings.network.title", "네트워크 · 원격 접속", "Network & Remote Access"),
    SettingsSecretsTitle => ("settings.secrets.title", "시크릿 · 환경 변수", "Secrets & Environment Variables"),
    SettingsProjectsTitle => ("settings.projects.title", "프로젝트 설정", "Project settings"),
    SettingsMediaVoiceTitle => ("settings.media.title", "음성 · 받아쓰기", "Voice & Dictation"),
    SettingsNotificationsTitle => ("settings.notifications.title", "알림", "Notifications"),
    SettingsImageGenTitle => ("settings.image_gen.title", "이미지 생성", "Image generation"),
    SettingsCodeReviewTitle => ("settings.code_review.title", "코드 리뷰 정책", "Code review policy"),
    SettingsModelsTitle => ("settings.models.title", "모델 · 프로바이더", "Models & Providers"),
    FactoryStopUnknown => ("factory.stop.unknown", "자동 실행 상태 확인 필요", "Automation status needs check"),
    FactoryStopReading => ("factory.stop.reading", "자동 실행 상태 확인 중", "Checking automation status"),
    FactoryStopStopping => ("factory.stop.stopping", "전체 정지 요청 중", "Requesting global stop"),
    FactoryStopResuming => ("factory.stop.resuming", "전체 정지 해제 요청 중", "Requesting resume"),
    FactoryStopOn => ("factory.stop.on", "전체 정지 상태", "Global stop active"),
    FactoryStopOff => ("factory.stop.off", "자동 실행 켜짐", "Automation running"),
    FactoryActionStop => ("factory.action.stop", "전체 정지", "Stop all"),
    FactoryActionCheck => ("factory.action.check", "상태 확인", "Check status"),
    FactoryActionResume => ("factory.action.resume", "전체 정지 해제", "Resume all"),
    ToolsDiffTitle => ("tools.diff.title", "변경 사항", "Changes"),
    ToolsDiffEmpty => ("tools.diff.empty", "표시할 변경 사항이 없어요.", "No changes to show."),
    ToolsGitTitle => ("tools.git.title", "Git · 브랜치", "Git & Branch"),
    ToolsAutomationsTitle => ("tools.automations.title", "자동화", "Automations"),
    ToolsAutomationsEmpty => ("tools.automations.empty", "등록된 자동화가 없어요.", "No automations configured."),
    ToolsScheduleTitle => ("tools.schedule.title", "일정", "Schedule"),
    ToolsScheduleEmpty => ("tools.schedule.empty", "예정된 일정이 없어요.", "No scheduled items."),
    ToolsIncidentsTitle => ("tools.incidents.title", "팩토리 · 장애", "Factory & Incidents"),
    ToolsIncidentsEmpty => ("tools.incidents.empty", "열린 장애가 없어요.", "No open incidents."),
    InboxTitle => ("inbox.title", "확인 필요", "Inbox"),
    InboxEmpty => ("inbox.empty", "확인할 항목이 없어요.", "Nothing to review."),
    ReportsTitle => ("reports.title", "사용량 · 리포트", "Usage & Reports"),
    ReportsEmpty => ("reports.empty", "표시할 사용량 데이터가 없어요.", "No usage data yet."),
    ChatSend => ("chat.send", "전송", "Send"),
    ChatStop => ("chat.stop", "중단", "Stop"),
    ChatEmpty => ("chat.empty", "메시지를 입력해 대화를 시작하세요.", "Type a message to start a conversation."),
    DialogCancel => ("dialog.cancel", "취소", "Cancel"),
    DialogConfirm => ("dialog.confirm", "확인", "Confirm"),
    DialogClose => ("dialog.close", "닫기", "Close"),
    DialogCreate => ("dialog.create", "만들기", "Create"),
    DialogRetry => ("dialog.retry", "다시 시도", "Retry"),
    DialogLoading => ("dialog.loading", "불러오는 중…", "Loading…"),
);

pub fn has_hangul(text: &str) -> bool {
    text.chars().any(|ch| {
        let code = u32::from(ch);
        (0xAC00..=0xD7A3).contains(&code)
            || (0x1100..=0x11FF).contains(&code)
            || (0x3130..=0x318F).contains(&code)
    })
}

pub const fn ui_copy(lang: NaraDisplayLang, key: UiCopyKey) -> &'static str {
    key.text(lang)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::nara::{
        ConversationFilter, NaraAutonomyLevel, NaraBotFaceShape, NaraPartId, NaraSentStatus,
        NaraStalledReason, ServerSourceKind,
    };

    const LANGUAGE_NATIVE_NAME_KEYS: &[UiCopyKey] = &[UiCopyKey::SettingsLanguageKo];

    #[test]
    fn every_ui_copy_key_is_unique_non_empty_and_hangul_free_in_english() {
        let mut seen = HashSet::new();
        let mut missing_en = Vec::new();
        let mut hangul_in_en = Vec::new();
        let mut missing_ko = Vec::new();

        for &key in UiCopyKey::ALL {
            assert!(
                seen.insert(key.key_name()),
                "duplicate UiCopyKey name: {}",
                key.key_name()
            );
            let ko = key.ko();
            let en = key.en();
            if ko.trim().is_empty() {
                missing_ko.push(key.key_name());
            }
            if en.trim().is_empty() {
                missing_en.push(key.key_name());
            }
            if !LANGUAGE_NATIVE_NAME_KEYS.contains(&key) && has_hangul(en) {
                hangul_in_en.push((key.key_name(), en));
            }
            assert_eq!(ui_copy(NaraDisplayLang::Ko, key), ko);
            assert_eq!(ui_copy(NaraDisplayLang::En, key), en);
        }

        assert!(missing_ko.is_empty(), "empty ko copy: {missing_ko:?}");
        assert!(missing_en.is_empty(), "empty en copy: {missing_en:?}");
        assert!(
            hangul_in_en.is_empty(),
            "Hangul leaked into English UI copy: {hangul_in_en:?}"
        );
    }

    #[test]
    fn desk_ui_kit_localized_enums_have_no_hangul_in_english() {
        for part in NaraPartId::ALL {
            assert!(!part.label(NaraDisplayLang::Ko).trim().is_empty());
            let en = part.label(NaraDisplayLang::En);
            assert!(!en.trim().is_empty());
            assert!(!has_hangul(en), "Hangul in NaraPartId::En: {en}");
        }
        for filter in ConversationFilter::ALL {
            assert!(!filter.label(NaraDisplayLang::Ko).trim().is_empty());
            let en = filter.label(NaraDisplayLang::En);
            assert!(!en.trim().is_empty());
            assert!(!has_hangul(en), "Hangul in ConversationFilter::En: {en}");
        }
        for level in NaraAutonomyLevel::ALL {
            assert!(!level.label(NaraDisplayLang::Ko).trim().is_empty());
            assert!(!level.hint(NaraDisplayLang::Ko).trim().is_empty());
            let en_label = level.label(NaraDisplayLang::En);
            let en_hint = level.hint(NaraDisplayLang::En);
            assert!(!en_label.trim().is_empty() && !has_hangul(en_label));
            assert!(!en_hint.trim().is_empty() && !has_hangul(en_hint));
        }
        for reason in [
            NaraStalledReason::NoScope,
            NaraStalledReason::Unsupported,
            NaraStalledReason::NeedsPerson,
            NaraStalledReason::ProviderNotLocked,
            NaraStalledReason::BackedOff,
            NaraStalledReason::Stalled,
            NaraStalledReason::Other,
        ] {
            for s in [
                reason.label(NaraDisplayLang::En),
                reason.reason(NaraDisplayLang::En),
                reason.next_step(NaraDisplayLang::En),
            ] {
                assert!(!s.trim().is_empty() && !has_hangul(s), "Hangul: {s}");
            }
        }
        for status in [
            NaraSentStatus::Queued,
            NaraSentStatus::Sending,
            NaraSentStatus::Sent,
            NaraSentStatus::Read,
            NaraSentStatus::Resolved,
            NaraSentStatus::Failed,
            NaraSentStatus::Unknown,
            NaraSentStatus::Recalled,
        ] {
            let en = status.label(NaraDisplayLang::En);
            assert!(!en.trim().is_empty() && !has_hangul(en));
            if let Some(action) = status.action_label(NaraDisplayLang::En) {
                assert!(!action.trim().is_empty() && !has_hangul(action));
            }
        }
        for source in [
            ServerSourceKind::Project,
            ServerSourceKind::Agent,
            ServerSourceKind::Host,
        ] {
            let en = source.label(NaraDisplayLang::En);
            assert!(!en.trim().is_empty() && !has_hangul(en));
        }
        for shape in [
            NaraBotFaceShape::Circle,
            NaraBotFaceShape::Drop,
            NaraBotFaceShape::Tri,
            NaraBotFaceShape::Cloud,
        ] {
            let en = shape.label(NaraDisplayLang::En);
            assert!(!en.trim().is_empty() && !has_hangul(en));
        }
    }
}
