import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

/// Server-authored Authority card for the Bot Built-in Browser (`BB-6`).
/// Renders verified URL/origin, authenticated screenshot thumbnail, step trail,
/// CAPTCHA/human-wall banner (zero bypass button), and separates untrusted web extracts.
public struct BotBrowserCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let botId: String
    private let activity: BotBrowserActivityState
    private let canResolveWall: Bool
    private let wallRequest: BrowserWallRequest?
    private let loadScreenshot: ((String) async throws -> Data)?
    private let onResolveWall: ((_ action: String, _ runId: String?, _ wallAt: String) -> Void)?

    @State private var stepsExpanded = false
    @State private var wallPostponed = false
    @State private var screenshotData: Data?
    @State private var screenshotError: String?
    @State private var isPreviewSheetPresented = false

    public init(
        botId: String,
        activity: BotBrowserActivityState,
        canResolveWall: Bool,
        wallRequest: BrowserWallRequest? = nil,
        loadScreenshot: ((String) async throws -> Data)? = nil,
        onResolveWall: ((_ action: String, _ runId: String?, _ wallAt: String) -> Void)? = nil
    ) {
        self.botId = botId
        self.activity = activity
        self.canResolveWall = canResolveWall
        self.wallRequest = wallRequest
        self.loadScreenshot = loadScreenshot
        self.onResolveWall = onResolveWall
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let cardShape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        let urlShape = RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            // Authority Card (s2 + 1px top hl + solid 20% fg border + lift-1 + r-xl=16)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "globe")
                        .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                        .foregroundStyle(palette.fg2)
                    Text(UserFacingCopy.builtInBrowserTitle)
                        .font(AgentFlowFont.xxs.weight(.bold))
                        .foregroundStyle(palette.fg2)
                    Spacer(minLength: 0)
                    capabilityPill(palette: palette)
                }

                if let url = activity.currentUrl, !url.isEmpty {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Image(systemName: "lock.fill")
                            .font(.system(size: AgentFlowLegacyTypeSize.v10, weight: .semibold))
                            .foregroundStyle(palette.fg3)
                        Text(url)
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.fg)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    .padding(.horizontal, AgentFlowLegacySpace.v9)
                    .padding(.vertical, AgentFlowLegacySpace.v5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(urlShape.fill(palette.sunk))
                    .overlay(urlShape.strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
                    .accessibilityIdentifier("bot-browser-verified-url")
                }

                if let artifactId = activity.activeScreenshotArtifactId {
                    screenshotSection(artifactId: artifactId, palette: palette)
                }

                if let wall = activity.wallAlert {
                    if wallPostponed {
                        postponedWall(wall, palette: palette)
                    } else {
                        wallBanner(wall, palette: palette)
                    }
                }

                if !activity.steps.isEmpty {
                    DisclosureGroup(isExpanded: $stepsExpanded) {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                            ForEach(activity.steps) { step in
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Circle()
                                        .fill(palette.color(for: step.status.tone))
                                        .frame(width: 7, height: 7)
                                    Text(step.kind.labelKo)
                                        .font(AgentFlowFont.xxs.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                    Text(step.title ?? step.origin)
                                        .font(AgentFlowFont.monoXxs)
                                        .foregroundStyle(palette.fg3)
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                    Spacer(minLength: 0)
                                    Text(step.status.labelKo)
                                        .font(AgentFlowFont.xxxs)
                                        .foregroundStyle(palette.badgeTextColor(for: step.status.tone, isDark: colorScheme == .dark))
                                }
                            }
                        }
                        .padding(.top, AgentFlowSpace.u1)
                    } label: {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            Text("브라우저 단계 기록 (\(activity.steps.count))")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                            if let last = activity.steps.last {
                                Text("· \(last.kind.labelKo)")
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                            }
                        }
                    }
                    .tint(palette.fg3)
                }
            }
            .padding(AgentFlowSpace.u3)
            .background(
                cardShape.fill(
                    palette.s2.shadow(
                        .drop(
                            color: AgentFlowElevation.lift1.shadowColor(isDark: colorScheme == .dark),
                            radius: AgentFlowElevation.lift1.shadowRadius(isDark: colorScheme == .dark),
                            x: 0,
                            y: AgentFlowElevation.lift1.shadowY()
                        )
                    )
                )
            )
            .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.xl, color: palette.hl))
            .overlay(cardShape.strokeBorder(palette.fg.opacity(0.20), lineWidth: AgentFlowBorder.hairline))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("bot-browser-authority-card")

            // Untrusted web extract separation (.bot-prose: 4% fg tint + dashed 22% fg border + mono + r-lg=12)
            ForEach(activity.webExtracts) { extract in
                BotProseCard(
                    agentName: "웹 페이지 추출 (\(extract.origin))",
                    text: extract.text
                )
                .accessibilityIdentifier("bot-browser-untrusted-extract")
            }
        }
        .task(id: activity.activeScreenshotArtifactId) {
            guard let artifactId = activity.activeScreenshotArtifactId,
                  let loadScreenshot else {
                screenshotData = nil
                screenshotError = nil
                return
            }
            do {
                screenshotError = nil
                screenshotData = try await loadScreenshot(artifactId)
            } catch {
                screenshotError = UserFacingCopy.errorMessageKo(error)
            }
        }
        .onChange(of: activity.wallAlert) { _, nextWall in
            if nextWall != nil {
                wallPostponed = false
            }
        }
        .onChange(of: wallRequest?.failureMessage) { _, failure in
            if failure != nil,
               let wall = activity.wallAlert,
               wallRequest?.answers(runId: wall.runId, wallAt: wall.at) == true {
                wallPostponed = false
            }
        }
        .sheet(isPresented: $isPreviewSheetPresented) {
            screenshotPreviewSheet(palette: palette)
        }
    }

    private func capabilityPill(palette: AgentFlowPalette) -> some View {
        let tone: StatusTone = activity.wallAlert != nil ? .needs : (activity.capabilities.readEnabled ? .done : .idle)
        let tint = palette.color(for: tone)
        let textColor = palette.badgeTextColor(for: tone, isDark: colorScheme == .dark)
        return Text(activity.capabilities.statusLabelKo)
            .font(AgentFlowFont.xxxs.weight(.semibold))
            .foregroundStyle(textColor)
            .padding(.horizontal, AgentFlowSpace.u2)
            .padding(.vertical, AgentFlowLegacySpace.v3)
            .background(Capsule(style: .continuous).fill(tint.opacity(0.15)))
            .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.30), lineWidth: AgentFlowBorder.hairline))
            .accessibilityIdentifier("bot-browser-capability-pill")
    }

    @ViewBuilder
    private func screenshotSection(artifactId: String, palette: AgentFlowPalette) -> some View {
        let thumbShape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        if let data = screenshotData, let image = platformImage(from: data) {
            Button {
                isPreviewSheetPresented = true
            } label: {
                ZStack(alignment: .bottomTrailing) {
                    image
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .frame(maxWidth: .infinity, maxHeight: 190)
                        .clipShape(thumbShape)
                    Text("확대 보기")
                        .font(AgentFlowFont.xxxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .padding(.vertical, AgentFlowSpace.u1)
                        .background(Capsule(style: .continuous).fill(palette.s2.opacity(0.92)))
                        .padding(AgentFlowSpace.u2)
                }
                .background(thumbShape.fill(palette.sunk))
                .overlay(thumbShape.strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
            }
            .buttonStyle(TactileCardButtonStyle())
            .accessibilityIdentifier("bot-browser-screenshot-thumbnail")
        } else if let screenshotError {
            Text("화면 미리보기를 불러오지 못했습니다: \(screenshotError)")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
        } else {
            HStack(spacing: AgentFlowSpace.u2) {
                ProgressView().controlSize(.small)
                Text("화면 불러오는 중… (\(String(artifactId.prefix(12))))")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            .padding(AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(thumbShape.fill(palette.sunk))
        }
    }

    private func postponedWall(_ wall: BotBrowserWallAlert, palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        return Button {
            wallPostponed = false
        } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("나중에 하기로 했어요 · \(wall.wallKind.labelKo)")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: "chevron.down")
                    .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                    .foregroundStyle(palette.fg2)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowLayout.controlMinHeight)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .accessibilityHint("다시 펴기")
        .accessibilityIdentifier("bot-browser-wall-postponed")
    }

    private func wallBanner(_ wall: BotBrowserWallAlert, palette: AgentFlowPalette) -> some View {
        let wallShape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        let request = wallRequest?.answers(runId: wall.runId, wallAt: wall.at) == true ? wallRequest : nil
        let locked = !canResolveWall || onResolveWall == nil || request?.blocksAnswer == true
        return HStack(spacing: 0) {
            Rectangle()
                .fill(palette.ember)
                .frame(width: 4)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Text(UserFacingCopy.needsConfirmationLabel)
                        .font(AgentFlowFont.xxxs.weight(.bold))
                        .foregroundStyle(palette.emberInk)
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .padding(.vertical, AgentFlowSpace.u0_5)
                        .background(Capsule(style: .continuous).fill(palette.ember))
                    Text(wall.wallKind.labelKo)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                    Spacer(minLength: 0)
                }
                Text(BotBrowserWallAlert.canonicalTitleKo)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Text(wall.url)
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(2)
                    .truncationMode(.middle)
                Text(BotBrowserWallAlert.guideKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)

                if let failure = request?.failureMessage {
                    InlineNotice(tone: .failed, title: "요청을 처리하지 못했어요", detail: failure)
                        .accessibilityElement(children: .combine)
                        .accessibilityIdentifier("bot-browser-wall-failure")
                }

                Button {
                    onResolveWall?("finish", wall.runId, wall.at)
                } label: {
                    Text(wallLabel("finish", request, idle: "작업 끝내기", sending: "끝내는 중…", accepted: "작업을 끝냈어요")).frame(maxWidth: .infinity)
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(locked)
                .accessibilityIdentifier("bot-browser-wall-finish")

                HStack(spacing: AgentFlowSpace.u2) {
                    Button {
                        guard let runId = wall.runId else { return }
                        onResolveWall?("abort", runId, wall.at)
                    } label: {
                        Text(wallLabel("abort", request, idle: "그만두기", sending: "그만두는 중…", accepted: "그만뒀어요")).frame(maxWidth: .infinity)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(locked || wall.runId == nil)
                    .accessibilityIdentifier("bot-browser-wall-abort")

                    Button {
                        wallPostponed = true
                    } label: {
                        Text("나중에").frame(maxWidth: .infinity)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("bot-browser-wall-later")
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(wallShape.fill(palette.ember.opacity(0.10)))
        .clipShape(wallShape)
        .overlay(wallShape.strokeBorder(palette.ember.opacity(0.45), lineWidth: AgentFlowBorder.hairline))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("bot-browser-wall-banner")
    }

    private func wallLabel(
        _ action: String, _ request: BrowserWallRequest?, idle: String, sending: String, accepted: String
    ) -> String {
        guard let request, request.action == action else { return idle }
        switch request.phase {
        case .sending: return sending
        case .accepted: return accepted
        case .failed: return idle
        }
    }

    private func screenshotPreviewSheet(palette: AgentFlowPalette) -> some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: AgentFlowSpace.u3) {
                    if let url = activity.currentUrl {
                        Text(url)
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.fg2)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if let data = screenshotData, let image = platformImage(from: data) {
                        image
                            .resizable()
                            .aspectRatio(contentMode: .fit)
                            .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous))
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .background(palette.bg.ignoresSafeArea())
            .navigationTitle("브라우저 화면")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("닫기") { isPreviewSheetPresented = false }
                }
            }
        }
        .presentationCornerRadius(AgentFlowRadius.xl2)
    }

    private func platformImage(from data: Data) -> Image? {
        #if canImport(UIKit)
        return UIImage(data: data).map(Image.init(uiImage:))
        #elseif canImport(AppKit)
        return NSImage(data: data).map(Image.init(nsImage:))
        #else
        return nil
        #endif
    }
}
