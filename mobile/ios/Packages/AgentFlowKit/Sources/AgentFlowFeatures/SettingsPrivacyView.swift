import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(AVFoundation)
import AVFoundation
#endif
#if canImport(UIKit)
import UIKit
#endif
#if canImport(UserNotifications)
import UserNotifications
#endif

public enum PrivacyPermissionState: String, Sendable, Equatable {
    case granted
    case denied
    case prompt
    case unverifiable

    public var labelKo: String {
        switch self {
        case .granted: "허용됨"
        case .denied: "차단됨"
        case .prompt: "요청 전"
        case .unverifiable: "확인할 수 없음"
        }
    }
}

public struct PrivacyPermissionRow: Identifiable, Sendable, Equatable {
    public let id: String
    public let label: String
    public let detail: String
    public let state: PrivacyPermissionState
    public let canOpenAppSettings: Bool

    public init(
        id: String,
        label: String,
        detail: String,
        state: PrivacyPermissionState,
        canOpenAppSettings: Bool
    ) {
        self.id = id
        self.label = label
        self.detail = detail
        self.state = state
        self.canOpenAppSettings = canOpenAppSettings
    }
}

public enum PrivacySettingsModel {
    public static func buildPermissionRows(
        notifications: PrivacyPermissionState,
        microphone: PrivacyPermissionState,
        camera: PrivacyPermissionState,
        canOpenAppSettings: Bool
    ) -> [PrivacyPermissionRow] {
        let hostUnknown = "연결된 컴퓨터의 권한 상태를 이 화면에서 직접 확인할 수 없습니다."
        let deviceNote = "이 기기의 시스템 설정에서 조회한 상태입니다."
        let unknownNote = "이 환경에서 상태를 조회할 수 없습니다. 기기 설정에서 직접 확인하세요."
        return [
            PrivacyPermissionRow(
                id: "notifications",
                label: "알림",
                detail: notifications == .unverifiable ? unknownNote : deviceNote,
                state: notifications,
                canOpenAppSettings: canOpenAppSettings && notifications != .unverifiable
            ),
            PrivacyPermissionRow(
                id: "microphone",
                label: "마이크",
                detail: microphone == .unverifiable ? unknownNote : deviceNote,
                state: microphone,
                canOpenAppSettings: canOpenAppSettings && microphone != .unverifiable
            ),
            PrivacyPermissionRow(
                id: "camera",
                label: "카메라",
                detail: camera == .unverifiable ? unknownNote : deviceNote,
                state: camera,
                canOpenAppSettings: canOpenAppSettings && camera != .unverifiable
            ),
            PrivacyPermissionRow(
                id: "host_accessibility",
                label: "손쉬운 사용 (호스트)",
                detail: hostUnknown,
                state: .unverifiable,
                canOpenAppSettings: false
            ),
            PrivacyPermissionRow(
                id: "host_screen_recording",
                label: "화면 기록 (호스트)",
                detail: hostUnknown,
                state: .unverifiable,
                canOpenAppSettings: false
            ),
            PrivacyPermissionRow(
                id: "local_network",
                label: "로컬 네트워크",
                detail: unknownNote,
                state: .unverifiable,
                canOpenAppSettings: false
            ),
            PrivacyPermissionRow(
                id: "bluetooth",
                label: "Bluetooth",
                detail: unknownNote,
                state: .unverifiable,
                canOpenAppSettings: false
            )
        ]
    }

    public static func buildRedactedDiagnosticsPreview(
        connected: Bool,
        scopeRawValue: String?,
        permissions: [PrivacyPermissionRow]
    ) -> String {
        let permMap = Dictionary(uniqueKeysWithValues: permissions.map { ($0.id, $0.state.rawValue) })
        let payload: [String: Any] = [
            "schema": "afdesk.privacy-diagnostics-preview.v1",
            "platform": "ios",
            "redacted": true,
            "autoSent": false,
            "excluded": [
                "conversation_content",
                "account_credentials",
                "api_keys",
                "raw_env",
                "local_paths"
            ],
            "usageTelemetry": "not_collected",
            "connected": connected,
            "searchScope": [
                "mode": "server_host_transcript_search",
                "scope": scopeRawValue ?? "none",
                "perDeviceIndexingToggleSupported": false
            ],
            "permissions": permMap
        ]
        guard let data = try? JSONSerialization.data(
            withJSONObject: payload,
            options: [.prettyPrinted, .sortedKeys]
        ), let text = String(data: data, encoding: .utf8) else {
            return "{}"
        }
        return text
    }

    public static func shouldRefreshPermissions(
        permissionsExpanded: Bool,
        previewOpen: Bool
    ) -> Bool {
        permissionsExpanded || previewOpen
    }

    #if canImport(UserNotifications)
    public static func mapNotificationStatus(_ status: UNAuthorizationStatus) -> PrivacyPermissionState {
        switch status {
        case .authorized, .provisional, .ephemeral: .granted
        case .denied: .denied
        case .notDetermined: .prompt
        @unknown default: .unverifiable
        }
    }
    #endif
}

struct SettingsPrivacyView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    let connection: ConnectionStore
    let router: AppRouter

    @State private var previewOpen = false
    @State private var permissionsExpanded = false
    @State private var permissionsLoading = false
    @State private var copyFeedback: String?
    @State private var notificationsState: PrivacyPermissionState = .unverifiable
    @State private var microphoneState: PrivacyPermissionState = .unverifiable
    @State private var cameraState: PrivacyPermissionState = .unverifiable

    private var canOpenSettings: Bool {
        #if os(iOS)
        true
        #else
        false
        #endif
    }

    private var rows: [PrivacyPermissionRow] {
        PrivacySettingsModel.buildPermissionRows(
            notifications: notificationsState,
            microphone: microphoneState,
            camera: cameraState,
            canOpenAppSettings: canOpenSettings
        )
    }

    private var previewText: String {
        PrivacySettingsModel.buildRedactedDiagnosticsPreview(
            connected: connection.state.activeProfile != nil,
            scopeRawValue: connection.state.activeProfile?.scope.rawValue,
            permissions: rows
        )
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                SectionHeading(text: "개인정보 · 사용 통계")
                KeyValueCard(rows: [
                    ("익명 사용 통계 공유", "전송 안 함")
                ])
                Text("이 앱과 서버에는 외부 통계 수집·발송 기능이 없습니다. 토큰과 비용은 사용량 화면에서 로컬 기록만 확인합니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                Button("사용량 보기") {
                    router.isUsagePresented = true
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
            }

            Divider()

            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                SectionHeading(text: "진단 자료 미리보기")
                Text("대화 본문과 계정 정보, 비밀 값은 제외합니다. 복사하기 전에는 외부로 나가지 않습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(previewOpen ? "닫기" : "미리보기") {
                        copyFeedback = nil
                        previewOpen.toggle()
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("privacy-diagnostics-preview-toggle")

                    if previewOpen {
                        Button("진단 내용 복사") {
                            #if canImport(UIKit)
                            UIPasteboard.general.string = previewText
                            copyFeedback = "클립보드에 복사했습니다. 외부로 전송되지 않았습니다."
                            #else
                            copyFeedback = "이 환경에서는 클립보드 복사를 지원하지 않습니다."
                            #endif
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(permissionsLoading)
                        .accessibilityIdentifier("privacy-diagnostics-copy-btn")
                    }
                }
                if previewOpen {
                    if permissionsLoading {
                        ProgressView("권한 상태를 확인하는 중")
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(AgentFlowSpace.u3)
                            .agentFlowCard()
                    } else {
                        Text(previewText)
                            .font(AgentFlowFont.xxs.monospaced())
                            .foregroundStyle(palette.fg2)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(AgentFlowSpace.u3)
                            .agentFlowCard()
                    }
                }
                if let copyFeedback {
                    Text(copyFeedback)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.done)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Divider()

            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                SectionHeading(text: "기기별 권한")
                Button(permissionsExpanded ? "권한 목록 접기" : "권한 목록 보기") {
                    permissionsExpanded.toggle()
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("privacy-permissions-toggle")

                if permissionsExpanded {
                    ForEach(rows) { row in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Text(row.label)
                                        .font(AgentFlowFont.ui.weight(.medium))
                                        .foregroundStyle(palette.fg)
                                        .lineLimit(1)
                                        .fixedSize(horizontal: true, vertical: false)
                                    Spacer(minLength: AgentFlowSpace.u2)
                                    Text(row.state.labelKo)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(statusColor(row.state, palette: palette))
                                        .lineLimit(1)
                                        .fixedSize(horizontal: true, vertical: false)
                                }
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                    Text(row.label)
                                        .font(AgentFlowFont.ui.weight(.medium))
                                        .foregroundStyle(palette.fg)
                                        .fixedSize(horizontal: false, vertical: true)
                                    Text(row.state.labelKo)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(statusColor(row.state, palette: palette))
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            Text(row.detail)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .fixedSize(horizontal: false, vertical: true)
                            if row.canOpenAppSettings {
                                Button("설정 열기") {
                                    #if os(iOS) && canImport(UIKit)
                                    if let url = URL(string: UIApplication.openSettingsURLString) {
                                        UIApplication.shared.open(url)
                                    }
                                    #endif
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                            }
                        }
                        .padding(AgentFlowSpace.u3)
                        .agentFlowCard()
                    }
                }
            }

            Divider()

            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                SectionHeading(text: "대화 검색 범위")
                KeyValueCard(rows: [
                    ("검색 방식", "서버 기록 기준"),
                    ("권한 범위", connection.state.activeProfile?.scope.localizedLabelKo ?? "연결 안 됨")
                ])
                Text("검색은 연결된 서버의 대화 기록에서만 수행합니다. 현재 서버는 기기별 색인 끄기 설정을 제공하지 않습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .task(id: PrivacySettingsModel.shouldRefreshPermissions(permissionsExpanded: permissionsExpanded, previewOpen: previewOpen)) {
            if PrivacySettingsModel.shouldRefreshPermissions(permissionsExpanded: permissionsExpanded, previewOpen: previewOpen) {
                await refreshReadOnlyPermissionStates()
            }
        }
        .onChange(of: scenePhase) { _, nextPhase in
            if nextPhase == .active && PrivacySettingsModel.shouldRefreshPermissions(permissionsExpanded: permissionsExpanded, previewOpen: previewOpen) {
                Task { await refreshReadOnlyPermissionStates() }
            }
        }
    }

    private func statusColor(_ state: PrivacyPermissionState, palette: AgentFlowPalette) -> Color {
        switch state {
        case .granted: palette.done
        case .denied: palette.needs
        case .prompt, .unverifiable: palette.fg3
        }
    }

    @MainActor
    private func refreshReadOnlyPermissionStates() async {
        permissionsLoading = true
        defer { permissionsLoading = false }
        #if canImport(UserNotifications)
        if Bundle.main.bundleURL.pathExtension == "app" {
            let settings = await UNUserNotificationCenter.current().notificationSettings()
            notificationsState = PrivacySettingsModel.mapNotificationStatus(settings.authorizationStatus)
        } else {
            notificationsState = .unverifiable
        }
        #else
        notificationsState = .unverifiable
        #endif

        #if os(iOS) && canImport(AVFoundation)
        microphoneState = switch AVAudioApplication.shared.recordPermission {
        case .granted: .granted
        case .denied: .denied
        case .undetermined: .prompt
        @unknown default: .unverifiable
        }
        cameraState = switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized: .granted
        case .denied, .restricted: .denied
        case .notDetermined: .prompt
        @unknown default: .unverifiable
        }
        #else
        microphoneState = .unverifiable
        cameraState = .unverifiable
        #endif
    }
}
