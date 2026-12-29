use super::*;
use desk_protocol::PermissionProbeState;

#[derive(Debug, Clone, Default)]
pub(crate) struct PrivacySettingsState {
    pub(crate) diagnostics_preview_open: bool,
    pub(crate) permissions_expanded: bool,
    pub(crate) copy_feedback: Option<(String, bool)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DevicePermissionEntry {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) detail: &'static str,
    pub(crate) state: PermissionProbeState,
    pub(crate) open_pane: Option<&'static str>,
}

pub(crate) fn is_remote_client_connection(
    client_slot: Option<&Arc<Mutex<Option<DeskClient>>>>,
) -> bool {
    client_slot
        .and_then(|slot| slot.lock().ok())
        .and_then(|guard| guard.as_ref().map(|c| c.config().is_remote_attach()))
        .unwrap_or(false)
}

pub(crate) fn build_device_permission_entries(
    status: Option<&ComputerStatusDto>,
    computer_control_available: bool,
    is_remote: bool,
    lang: NaraDisplayLang,
) -> Vec<DevicePermissionEntry> {
    let is_macos = status
        .map(|s| s.platform.eq_ignore_ascii_case("macos"))
        .unwrap_or(IS_MACOS);
    let can_open_host = computer_control_available && is_macos && !is_remote;
    let ax_state = status
        .map(ComputerStatusDto::effective_accessibility_state)
        .unwrap_or(PermissionProbeState::Unverifiable);
    let sr_state = status
        .map(ComputerStatusDto::effective_screen_recording_state)
        .unwrap_or(PermissionProbeState::Unverifiable);

    let unverifiable_detail = lang.text(
        "앱에서 직접 조회할 수 없습니다. 시스템 설정에서 확인하세요.",
        "Cannot be checked directly by the app. Check System Settings.",
    );

    let host_detail =
        |state: PermissionProbeState, normal_ko: &'static str, normal_en: &'static str| {
            if state == PermissionProbeState::Unverifiable {
                lang.text(
                    "헬퍼 응답이 없어 허용 여부를 확인할 수 없습니다.",
                    "Permission state cannot be verified without a helper probe.",
                )
            } else if is_remote {
                lang.text(
                    "연결된 Mac의 상태를 읽기 전용으로 표시합니다.",
                    "Showing the connected Mac's permission state as read-only.",
                )
            } else {
                lang.text(normal_ko, normal_en)
            }
        };

    vec![
        DevicePermissionEntry {
            id: "accessibility",
            label: lang.text("손쉬운 사용", "Accessibility"),
            detail: host_detail(
                ax_state,
                "마우스 클릭과 키보드 입력 제어에 필요합니다.",
                "Needed to control mouse clicks and keyboard input.",
            ),
            state: ax_state,
            open_pane: can_open_host.then_some("accessibility"),
        },
        DevicePermissionEntry {
            id: "screen_recording",
            label: lang.text("화면 기록", "Screen Recording"),
            detail: host_detail(
                sr_state,
                "열려 있는 앱과 화면 내용을 확인하는 데 필요합니다.",
                "Needed to see open apps and screen contents.",
            ),
            state: sr_state,
            open_pane: can_open_host.then_some("screen_recording"),
        },
        DevicePermissionEntry {
            id: "notifications",
            label: lang.text("알림", "Notifications"),
            detail: unverifiable_detail,
            state: PermissionProbeState::Unverifiable,
            open_pane: None,
        },
        DevicePermissionEntry {
            id: "microphone",
            label: lang.text("마이크", "Microphone"),
            detail: unverifiable_detail,
            state: PermissionProbeState::Unverifiable,
            open_pane: None,
        },
        DevicePermissionEntry {
            id: "camera",
            label: lang.text("카메라", "Camera"),
            detail: unverifiable_detail,
            state: PermissionProbeState::Unverifiable,
            open_pane: None,
        },
        DevicePermissionEntry {
            id: "full_disk",
            label: lang.text("전체 디스크 접근", "Full Disk Access"),
            detail: unverifiable_detail,
            state: PermissionProbeState::Unverifiable,
            open_pane: None,
        },
        DevicePermissionEntry {
            id: "automation",
            label: lang.text("자동화", "Automation"),
            detail: unverifiable_detail,
            state: PermissionProbeState::Unverifiable,
            open_pane: None,
        },
        DevicePermissionEntry {
            id: "local_network",
            label: lang.text("로컬 네트워크", "Local Network"),
            detail: unverifiable_detail,
            state: PermissionProbeState::Unverifiable,
            open_pane: None,
        },
        DevicePermissionEntry {
            id: "usb",
            label: lang.text("USB 기기", "USB Devices"),
            detail: unverifiable_detail,
            state: PermissionProbeState::Unverifiable,
            open_pane: None,
        },
        DevicePermissionEntry {
            id: "bluetooth",
            label: "Bluetooth",
            detail: unverifiable_detail,
            state: PermissionProbeState::Unverifiable,
            open_pane: None,
        },
    ]
}

pub(crate) fn build_redacted_diagnostics_preview(
    server_version: &str,
    computer_status: Option<&ComputerStatusDto>,
    capabilities_loaded: bool,
    connected_device_count: usize,
    is_remote: bool,
) -> String {
    let platform = computer_status
        .map(|s| s.platform.as_str())
        .filter(|p| !p.trim().is_empty())
        .unwrap_or(if IS_MACOS { "macos" } else { "unknown" });
    let ax_state = computer_status
        .map(ComputerStatusDto::effective_accessibility_state)
        .unwrap_or(PermissionProbeState::Unverifiable);
    let sr_state = computer_status
        .map(ComputerStatusDto::effective_screen_recording_state)
        .unwrap_or(PermissionProbeState::Unverifiable);
    let permissions_verified = computer_status
        .map(ComputerStatusDto::effective_permissions_verified)
        .unwrap_or(false);
    let session_locked =
        computer_status.and_then(|s| permissions_verified.then_some(s.session_locked));
    let estop_active = computer_status.map(|s| s.estop_active);
    let payload = json!({
        "schema": "afdesk.privacy-diagnostics-preview.v1",
        "redacted": true,
        "autoSent": false,
        "excluded": [
            "conversation_content",
            "account_credentials",
            "api_keys",
            "raw_env",
            "local_helper_path"
        ],
        "usageTelemetry": "not_collected",
        "isRemote": is_remote,
        "serverVersion": if server_version.trim().is_empty() { Value::Null } else { json!(server_version.trim()) },
        "platform": platform,
        "capabilitiesLoaded": capabilities_loaded,
        "connectedDeviceCount": connected_device_count,
        "computerPermissions": {
            "helperAvailable": computer_status.map(|s| s.helper_available),
            "permissionsVerified": permissions_verified,
            "accessibility": ax_state.as_str(),
            "screenRecording": sr_state.as_str(),
            "sessionLocked": session_locked,
            "estopActive": estop_active,
        },
        "searchScope": {
            "mode": "server_host_transcript_search",
            "perDeviceIndexingToggleSupported": false
        }
    });
    serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
}

impl SettingsPane {
    pub(super) fn render_privacy_settings_card(
        &mut self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let is_remote = is_remote_client_connection(self.client_slot.as_ref());
        let computer_control_avail =
            self.is_capability_available(CapabilityId::BotsComputerControl);
        let entries = build_device_permission_entries(
            self.computer_status.as_ref(),
            computer_control_avail,
            is_remote,
            lang,
        );

        let mut stack = render_section_stack();

        let privacy_card = Self::render_section_card(
            palette,
            lang.text("개인정보 · 사용 통계", "Privacy & Usage Statistics"),
            Some(lang.text(
                "익명 사용 통계 수집과 진단 자료 공유는 분리되어 있으며 자동으로 보내지 않습니다.",
                "Usage statistics and diagnostics sharing are separated and never sent automatically.",
            )),
        )
        .child(Self::render_setting_row(
            palette,
            lang.text("익명 사용 통계 공유", "Anonymous usage statistics"),
            Some(
                lang.text(
                    "이 앱과 서버에는 외부 통계 수집·발송 기능이 없습니다. 토큰·비용은 사용량 화면에서 로컬 기록만 확인합니다.",
                    "This app and server do not collect or upload external usage telemetry. Token and cost metrics stay local in Usage.",
                )
                .to_string(),
            ),
            status_pill(
                palette,
                "•",
                lang.text("전송 안 함", "Not sent"),
                StatusTone::Idle,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("진단 자료 미리보기", "Diagnostics preview"),
            Some(
                lang.text(
                    "대화 본문과 계정 정보, 비밀 값은 제외합니다. 복사하기 전에는 나가지 않습니다.",
                    "Excludes conversation content, account details, and secrets. Nothing leaves unless you copy it.",
                )
                .to_string(),
            ),
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(Self::render_action_button(
                    "privacy-diagnostics-toggle",
                    if self.privacy_state.diagnostics_preview_open {
                        lang.text("닫기", "Close")
                    } else {
                        lang.text("미리보기", "Preview")
                    },
                    false,
                    palette,
                    |this, _, cx| {
                        let next_open = !this.privacy_state.diagnostics_preview_open;
                        this.privacy_state.diagnostics_preview_open = next_open;
                        this.privacy_state.copy_feedback = None;
                        if next_open {
                            (this.callbacks.on_refresh_computer_status)();
                        }
                        cx.notify();
                    },
                    cx,
                )),
        ));

        let mut privacy_card = privacy_card;
        if self.privacy_state.diagnostics_preview_open {
            let preview_text = build_redacted_diagnostics_preview(
                &self.server_version,
                self.computer_status.as_ref(),
                self.capabilities.is_some(),
                self.connected_devices.len(),
                is_remote,
            );
            let copy_payload = preview_text.clone();
            let preview_box = well_surface(palette)
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .border_1()
                .border_color(rgba(palette.line))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(status_pill(
                            palette,
                            "•",
                            lang.text(
                                "대화 본문·계정 제외 · 전송 안 됨",
                                "No chats or accounts · Not sent",
                            ),
                            StatusTone::Idle,
                        ))
                        .child(Self::render_action_button(
                            "privacy-diagnostics-copy",
                            lang.text("진단 내용 복사", "Copy preview"),
                            false,
                            palette,
                            move |this, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_payload.clone(),
                                ));
                                this.privacy_state.copy_feedback = Some((
                                    this.display_lang
                                        .text(
                                            "미리보기 내용을 클립보드에 복사했습니다. 외부로 전송되지 않았습니다.",
                                            "Copied preview to clipboard. Nothing was sent externally.",
                                        )
                                        .to_string(),
                                    false,
                                ));
                                cx.notify();
                            },
                            cx,
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child(preview_text),
                );
            privacy_card = privacy_card.child(preview_box);
        }

        if let Some((msg, _is_err)) = &self.privacy_state.copy_feedback {
            privacy_card = privacy_card.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(palette.tint_bg(palette.done))
                    .border_1()
                    .border_color(palette.tint_border(palette.done))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.done))
                    .child(msg.clone()),
            );
        }

        stack = stack.child(privacy_card);

        let perms_row_title = if is_remote {
            lang.text(
                "연결된 Mac에서 사용하는 권한",
                "Permissions on the connected Mac",
            )
        } else {
            lang.text("이 Mac에서 사용하는 권한", "Permissions on this Mac")
        };
        let perms_row_help = if is_remote {
            lang.text(
                "원격 연결에서는 연결된 Mac의 권한 상태를 읽기 전용으로 표시합니다. 설정 열기는 로컬 Mac에서만 제공합니다.",
                "Over a remote connection, permissions for the connected Mac are read-only. Open Settings is available only on the local Mac.",
            )
        } else {
            lang.text(
                "목록을 펼치면 권한별 확인 상태를 볼 수 있습니다. 자동으로 요청하지 않습니다.",
                "Expand to inspect each permission state. Nothing is requested automatically.",
            )
        };

        let mut perms_card = Self::render_section_card(
            palette,
            lang.text("기기별 권한", "Device Permissions"),
            Some(lang.text(
                "직접 확인할 수 있는 권한과 확인할 수 없는 상태를 구분합니다. 설정 열기는 지원되는 로컬 macOS 권한에서만 표시합니다.",
                "Distinguishes verifiable permissions from unverifiable ones. Open Settings is shown only for supported local macOS panes.",
            )),
        )
        .child(Self::render_setting_row(
            palette,
            perms_row_title,
            Some(perms_row_help.to_string()),
            Self::render_action_button(
                "privacy-permissions-toggle",
                if self.privacy_state.permissions_expanded {
                    lang.text("접기", "Hide")
                } else {
                    lang.text("보기", "Show")
                },
                false,
                palette,
                |this, _, cx| {
                    let next_open = !this.privacy_state.permissions_expanded;
                    this.privacy_state.permissions_expanded = next_open;
                    if next_open {
                        (this.callbacks.on_refresh_computer_status)();
                    }
                    cx.notify();
                },
                cx,
            ),
        ));

        if let Some((feedback, is_err)) = &self.computer_feedback {
            let (fb_fg, fb_bg, fb_border) = if *is_err {
                danger_pill_colors(palette)
            } else {
                (
                    rgb(palette.done),
                    palette.tint_bg(palette.done),
                    palette.tint_border(palette.done),
                )
            };
            perms_card = perms_card.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(fb_bg)
                    .border_1()
                    .border_color(fb_border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fb_fg)
                    .child(feedback.clone()),
            );
        }

        if self.privacy_state.permissions_expanded {
            for entry in entries {
                let (glyph, label, tone) = computer_permission_badge(entry.state, lang);
                let mut trailing = div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(status_pill(palette, glyph, label, tone));
                if computer_control_avail && let Some(pane) = entry.open_pane {
                    let pane_owned = pane.to_string();
                    let btn_id = format!("privacy-open-perm-{}", entry.id);
                    trailing = trailing.child(Self::render_action_button(
                        SharedString::from(btn_id),
                        lang.text("설정 열기", "Open Settings"),
                        false,
                        palette,
                        move |this, _, cx| {
                            if !this.is_capability_available(CapabilityId::BotsComputerControl) {
                                cx.notify();
                                return;
                            }
                            if let Some((client, _)) = this.backend_client_and_runtime() {
                                let pane_for_req = pane_owned.clone();
                                let lang = this.display_lang;
                                this.spawn_computer_action(cx, async move {
                                    match client.open_computer_permissions(&pane_for_req).await {
                                        Ok(_) => (
                                            client.get_computer_status().await.ok(),
                                            Ok(lang
                                                .text(
                                                    "시스템 설정 화면을 열었습니다.",
                                                    "Opened System Settings.",
                                                )
                                                .to_string()),
                                        ),
                                        Err(_) => (
                                            None,
                                            Err(lang
                                                .text(
                                                    "시스템 설정 화면을 열지 못했습니다.",
                                                    "Couldn't open System Settings.",
                                                )
                                                .to_string()),
                                        ),
                                    }
                                });
                            } else {
                                (this.callbacks.on_open_computer_permissions)(pane_owned.clone());
                            }
                            cx.notify();
                        },
                        cx,
                    ));
                }
                perms_card = perms_card.child(Self::render_setting_row(
                    palette,
                    entry.label,
                    Some(entry.detail.to_string()),
                    trailing,
                ));
            }
        }
        stack = stack.child(perms_card);

        let search_card = Self::render_section_card(
            palette,
            lang.text("대화 검색 범위", "Conversation Search Scope"),
            Some(lang.text(
                "기기별 검색 범위는 사용 통계 및 진단 공유와 분리되어 있습니다.",
                "Conversation search scope is separate from usage statistics and diagnostics sharing.",
            )),
        )
        .child(Self::render_setting_row(
            palette,
            lang.text("연결된 서버 기록 검색", "Connected server transcript search"),
            Some(
                lang.text(
                    "검색은 연결된 서버의 대화 기록에서만 수행합니다. 현재 서버는 기기별 색인 끄기 설정을 제공하지 않습니다.",
                    "Search runs only against the connected server's transcripts. Per-device indexing toggles are not currently supported by the server.",
                )
                .to_string(),
            ),
            status_pill(
                palette,
                "•",
                lang.text("서버 범위 기준", "Server-scoped"),
                StatusTone::Idle,
            ),
        ));
        stack = stack.child(search_card);

        stack
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_permissions_mark_missing_helper_as_unverifiable_and_gate_open_action() {
        let missing = ComputerStatusDto {
            platform: "macos".to_string(),
            helper_available: false,
            accessibility_granted: false,
            screen_recording_granted: false,
            permissions_verified: Some(false),
            accessibility_state: PermissionProbeState::Unverifiable,
            screen_recording_state: PermissionProbeState::Unverifiable,
            ..Default::default()
        };
        let entries =
            build_device_permission_entries(Some(&missing), false, false, NaraDisplayLang::Ko);
        let ax = entries.iter().find(|e| e.id == "accessibility").unwrap();
        assert_eq!(ax.state, PermissionProbeState::Unverifiable);
        assert!(ax.open_pane.is_none());
        let mic = entries.iter().find(|e| e.id == "microphone").unwrap();
        assert_eq!(mic.state, PermissionProbeState::Unverifiable);
        assert!(mic.open_pane.is_none());

        let linux = ComputerStatusDto {
            platform: "linux".to_string(),
            helper_available: true,
            permissions_verified: Some(true),
            accessibility_state: PermissionProbeState::Denied,
            screen_recording_state: PermissionProbeState::Granted,
            ..Default::default()
        };
        let linux_entries =
            build_device_permission_entries(Some(&linux), true, false, NaraDisplayLang::En);
        let linux_ax = linux_entries
            .iter()
            .find(|e| e.id == "accessibility")
            .unwrap();
        assert_eq!(linux_ax.state, PermissionProbeState::Denied);
        assert!(linux_ax.open_pane.is_none());

        let remote_mac = ComputerStatusDto {
            platform: "macos".to_string(),
            helper_available: true,
            permissions_verified: Some(true),
            accessibility_state: PermissionProbeState::Granted,
            screen_recording_state: PermissionProbeState::Denied,
            ..Default::default()
        };
        let remote_entries =
            build_device_permission_entries(Some(&remote_mac), true, true, NaraDisplayLang::Ko);
        let remote_ax = remote_entries
            .iter()
            .find(|e| e.id == "accessibility")
            .unwrap();
        assert_eq!(remote_ax.state, PermissionProbeState::Granted);
        assert!(remote_ax.open_pane.is_none());

        let local_unavail =
            build_device_permission_entries(Some(&remote_mac), false, false, NaraDisplayLang::Ko);
        let local_unavail_ax = local_unavail
            .iter()
            .find(|e| e.id == "accessibility")
            .unwrap();
        assert_eq!(local_unavail_ax.state, PermissionProbeState::Granted);
        assert!(local_unavail_ax.open_pane.is_none());

        let local_avail =
            build_device_permission_entries(Some(&remote_mac), true, false, NaraDisplayLang::Ko);
        let local_avail_ax = local_avail
            .iter()
            .find(|e| e.id == "accessibility")
            .unwrap();
        assert_eq!(local_avail_ax.open_pane, Some("accessibility"));
    }

    #[test]
    fn redacted_diagnostics_preview_excludes_sensitive_paths_and_reflects_updates() {
        let initial = ComputerStatusDto {
            platform: "macos".to_string(),
            helper_available: true,
            helper_path: Some("/Users/secret/path/helper".to_string()),
            permissions_verified: Some(true),
            accessibility_state: PermissionProbeState::Denied,
            screen_recording_state: PermissionProbeState::Denied,
            ..Default::default()
        };
        let before = build_redacted_diagnostics_preview("0.7.14", Some(&initial), true, 1, false);
        assert!(!before.contains("/Users/secret/path/helper"));
        let before_val: Value = serde_json::from_str(&before).expect("valid json");
        assert_eq!(before_val["redacted"], json!(true));
        assert_eq!(before_val["autoSent"], json!(false));
        assert_eq!(before_val["usageTelemetry"], json!("not_collected"));
        assert_eq!(before_val["isRemote"], json!(false));
        assert_eq!(
            before_val["computerPermissions"]["accessibility"],
            json!("denied")
        );
        assert_eq!(
            before_val["searchScope"]["perDeviceIndexingToggleSupported"],
            json!(false)
        );

        let updated = ComputerStatusDto {
            accessibility_state: PermissionProbeState::Granted,
            screen_recording_state: PermissionProbeState::Granted,
            ..initial
        };
        let after = build_redacted_diagnostics_preview("0.7.15", Some(&updated), true, 3, true);
        let after_val: Value = serde_json::from_str(&after).expect("valid json");
        assert_eq!(after_val["isRemote"], json!(true));
        assert_eq!(after_val["connectedDeviceCount"], json!(3));
        assert_eq!(
            after_val["computerPermissions"]["accessibility"],
            json!("granted")
        );
    }

    #[test]
    fn settings_overlay_keywords_include_privacy_and_diagnostics() {
        let keywords = crate::settings_overlay::settings_link_keywords(
            crate::SettingsPage::Native(SettingsTab::General),
        );
        assert!(keywords.contains("개인정보"));
        assert!(keywords.contains("기기 권한"));
        assert!(keywords.contains("진단"));
        assert!(keywords.contains("검색 범위"));
    }
}
