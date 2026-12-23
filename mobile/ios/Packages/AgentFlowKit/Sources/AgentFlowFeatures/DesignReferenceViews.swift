import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// 디자인 기준: reference pages that render the app's real components and enums.
public enum DesignReference: Hashable, Sendable {
    case statusBadges
    case botCharacters
    case workingCard
    case tabNavigation
    case tokens

    public var title: String {
        switch self {
        case .statusBadges: return "상태 배지"
        case .botCharacters: return "봇 캐릭터"
        case .workingCard: return "답변 중"
        case .tabNavigation: return "탭 네비게이션"
        case .tokens: return "토큰·탭 타깃"
        }
    }
}

private struct ReferenceScroll<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    @ViewBuilder let content: Content

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) { content }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle(title)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
    }
}

public struct StatusBadgesReferenceView: View {
    public init() {}

    public var body: some View {
        ReferenceScroll(title: DesignReference.statusBadges.title) {
            SectionHeading(text: "작업 상태 \(CardState.allCases.count)종")
            FlowRow { ForEach(CardState.allCases, id: \.self) { CardStateBadge(state: $0) } }
            SectionHeading(text: "색을 지워도 구분됩니다")
            FlowRow { ForEach(CardState.allCases, id: \.self) { CardStateBadge(state: $0) } }
                .saturation(0)
            SectionHeading(text: "대기 사유 \(WaitingKind.allCases.count)종")
            FlowRow { ForEach(WaitingKind.allCases, id: \.self) { WaitingKindChip(kind: $0) } }
        }
    }
}

public struct BotCharactersReferenceView: View {
    @Environment(\.colorScheme) private var colorScheme

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return ReferenceScroll(title: DesignReference.botCharacters.title) {
            SectionHeading(text: "상태 \(BotCharacterState.allCases.count)종")
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 96), spacing: AgentFlowSpace.u3)], spacing: AgentFlowSpace.u3) {
                ForEach(BotCharacterState.allCases, id: \.self) { state in
                    VStack(spacing: AgentFlowSpace.u1_5) {
                        BotCharacterView(seed: "reference-\(state.rawValue)", state: state, size: 56, groundColor: palette.bg)
                        Text(state.localizedLabelKo).font(AgentFlowFont.xxs).foregroundStyle(.secondary)
                            .lineLimit(1).minimumScaleFactor(0.7)
                    }
                    .frame(maxWidth: .infinity)
                }
            }
            SectionHeading(text: "16px 행")
            HStack(spacing: AgentFlowSpace.u2) {
                ForEach(BotCharacterState.allCases, id: \.self) { state in
                    BotCharacterView(seed: "reference-\(state.rawValue)", state: state, size: 16, groundColor: palette.bg)
                }
            }
            SectionHeading(text: "기본 아바타 \(BotProfilePreset.allCases.count)종")
            LazyVGrid(columns: [GridItem(.adaptive(minimum: AgentFlowComponentSize.controlLg))], spacing: AgentFlowSpace.u2) {
                ForEach(BotProfilePreset.allCases, id: \.self) { preset in
                    BotCharacterView(seed: "preset:\(preset.rawValue)", preset: preset, state: .idle, size: AgentFlowComponentSize.avatarMd, groundColor: palette.bg)
                }
            }
        }
    }
}

public struct TabNavigationReferenceView: View {
    public init() {}

    public var body: some View {
        GeometryReader { geometry in
            let layout = AgentFlowTabLayout(windowWidth: geometry.size.width)
            ReferenceScroll(title: DesignReference.tabNavigation.title) {
                ForEach(layout.destinations, id: \.self) { tab in
                    SectionHeading(text: "\(tab.navigationTitle) 선택")
                    AgentFlowTabBar(selection: tab, layout: layout, confirmationsBadgeCount: tab == .confirmations ? 3 : 0) { _ in }
                        .allowsHitTesting(false)
                }
            }
        }
    }
}

public struct TokensReferenceView: View {
    @Environment(\.colorScheme) private var colorScheme

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let device = Self.deviceMetrics
        return ReferenceScroll(title: DesignReference.tokens.title) {
                SectionHeading(text: "바탕")
                LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible()), GridItem(.flexible())], spacing: AgentFlowLegacySpace.v9) {
                    ForEach([
                        ("bg", palette.bg),
                        ("sunk", palette.sunk),
                        ("s1", palette.s1),
                        ("s2", palette.s2),
                        ("s3", palette.s3)
                    ], id: \.0) { item in
                        VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v5) {
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(item.1)
                                .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.md, color: palette.hl))
                                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                                .frame(height: 38)
                            Text(item.0).font(AgentFlowFont.monoXxs).foregroundStyle(palette.fg4)
                        }
                    }
                }
                SectionHeading(text: "상태색")
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: AgentFlowLegacySpace.v9), count: 5), spacing: AgentFlowLegacySpace.v9) {
                    ForEach(StatusTone.allCases, id: \.self) { tone in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.color(for: tone))
                                .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.md, color: palette.hl))
                                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                                .frame(height: 30)
                            Text(tone.rawValue).font(AgentFlowFont.monoXxs).foregroundStyle(palette.fg4).lineLimit(1)
                        }
                    }
                }
                SectionHeading(text: "이 기기")
                KeyValueCard(rows: [
                    ("화면", "\(Int(device.size.width)) × \(Int(device.size.height)) pt"),
                    ("safe area 위", "\(Int(device.insets.top)) pt"),
                    ("safe area 아래", "\(Int(device.insets.bottom)) pt"),
                    ("safe area 좌·우", "\(Int(device.insets.leading)) · \(Int(device.insets.trailing)) pt")
                ])
                SectionHeading(text: "간격")
                ForEach([("u1", AgentFlowSpace.u1), ("u2", AgentFlowSpace.u2), ("u3", AgentFlowSpace.u3), ("u4", AgentFlowSpace.u4),
                         ("u5", AgentFlowSpace.u5), ("u6", AgentFlowSpace.u6), ("u7", AgentFlowSpace.u7), ("u8", AgentFlowSpace.u8)], id: \.0) { item in
                    HStack(spacing: AgentFlowSpace.u3) {
                        Text(item.0).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3).frame(width: 28, alignment: .leading)
                        RoundedRectangle(cornerRadius: AgentFlowLegacyRadius.v2).fill(palette.running).frame(width: item.1, height: 10)
                        Text("\(Int(item.1)) pt").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                    }
                }
                SectionHeading(text: "탭 타깃")
                HStack(spacing: AgentFlowSpace.u3) {
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .strokeBorder(palette.running, lineWidth: AgentFlowBorder.progressRing)
                        .frame(width: 44, height: 44)
                    Text("최소 44 × 44 pt. 칩·버튼·행은 이보다 작게 만들지 않습니다.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                }
                SectionHeading(text: "모서리")
                FlowRow {
                    ForEach([("xs", AgentFlowRadius.xs), ("sm", AgentFlowRadius.sm), ("md", AgentFlowRadius.md), ("lg", AgentFlowRadius.lg), ("xl", AgentFlowRadius.xl), ("2xl", AgentFlowRadius.xl2)], id: \.0) { item in
                        VStack(spacing: AgentFlowSpace.u1) {
                            RoundedRectangle(cornerRadius: item.1, style: .continuous).fill(palette.s3).frame(width: 44, height: 44)
                            Text("\(item.0) \(Int(item.1))").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                        }
                    }
                }
        }
    }

    /// Real window size and safe-area insets of this device.
    private static var deviceMetrics: (size: CGSize, insets: EdgeInsets) {
        #if canImport(UIKit)
        let window = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }.flatMap(\.windows).first { $0.isKeyWindow }
        if let window {
            let i = window.safeAreaInsets
            return (window.bounds.size, EdgeInsets(top: i.top, leading: i.left, bottom: i.bottom, trailing: i.right))
        }
        #endif
        return (.zero, EdgeInsets())
    }
}

/// Wrapping row of badges.
private struct FlowRow<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) { content }
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

public struct WorkingCardReferenceView: View {
    public init() {}

    public var body: some View {
        let studioIdentity = BotVisualIdentity(silhouette: .egg, hueIndex: 4)
        let coderIdentity = BotVisualIdentity(silhouette: .hex, hueIndex: 2)
        let sampleDetails = WorkingDetailPayload(
            fullCommand: "swift test --filter WorkingCardTests && git status -sb",
            readFiles: [
                WorkingReadFile(path: "src/auth/login.tsx", lineCount: 142),
                WorkingReadFile(path: "src/auth/usePassword.ts", lineCount: 38),
                WorkingReadFile(path: "src/ui/Input.tsx", lineCount: 96)
            ],
            timeBreakdown: WorkingTimeBreakdown(thinkingSeconds: 1.1, commandSeconds: 1.2, writingSeconds: 1.9)
        )

        ReferenceScroll(title: DesignReference.workingCard.title) {
            SectionHeading(text: "봇 대화 vs 프로젝트 작업")
            WorkingCardView(
                model: WorkingCardModel(
                    id: "ref-bot-tools",
                    botName: "Content Studio",
                    botIdentity: studioIdentity,
                    stage: .usingTools,
                    state: .running,
                    elapsedSeconds: 9,
                    steps: [
                        WorkingStep(id: "s1", kind: .thinking, label: "무엇을 할지 고르는 중", status: .done),
                        WorkingStep(id: "s2", kind: .file, label: "파일 3개 읽음", detail: "src/auth/login.tsx · +2", status: .done),
                        WorkingStep(id: "s3", kind: .command, label: "명령 1개 실행 중", detail: "swift test --filter WorkingCardTests", status: .running)
                    ]
                ),
                onStop: {}
            )

            WorkingCardView(
                model: WorkingCardModel(
                    id: "ref-plain-tools",
                    isPlain: true,
                    stage: .usingTools,
                    state: .running,
                    elapsedSeconds: 9,
                    steps: [
                        WorkingStep(id: "p1", kind: .thinking, label: "무엇을 할지 고르는 중", status: .done),
                        WorkingStep(id: "p2", kind: .file, label: "파일 3개 읽음", detail: "src/auth/login.tsx · +2", status: .done),
                        WorkingStep(id: "p3", kind: .command, label: "명령 1개 실행 중", detail: "swift test --filter WorkingCardTests", status: .running)
                    ]
                ),
                onStop: {}
            )

            SectionHeading(text: "다섯 단계")
            WorkingCardView(
                model: WorkingCardModel(
                    id: "ref-thinking",
                    botName: "Content Studio",
                    botIdentity: studioIdentity,
                    stage: .thinking,
                    state: .running,
                    elapsedSeconds: 1,
                    steps: [WorkingStep(id: "t1", kind: .thinking, label: "무엇을 할지 고르는 중", status: .running)]
                ),
                onStop: {}
            )

            WorkingCardView(
                model: WorkingCardModel(
                    id: "ref-writing",
                    botName: "Content Studio",
                    botIdentity: studioIdentity,
                    stage: .writing,
                    state: .running,
                    elapsedSeconds: 14,
                    steps: [
                        WorkingStep(id: "w1", kind: .thinking, label: "무엇을 할지 고르는 중", status: .done),
                        WorkingStep(id: "w2", kind: .file, label: "파일 3개 읽음", detail: "src/auth/login.tsx · +2", status: .done),
                        WorkingStep(id: "w3", kind: .command, label: "명령 1개 실행함", detail: "종료 코드 0 · 1.2초", status: .done)
                    ],
                    streamingText: "비밀번호 보기 버튼이 안 먹는 원인을 찾았습니다. 눌렀을 때 상태는 바뀌는데 입력칸의 종류를 같이 바꾸지 않아서 화면에는 변화가 없었습니다. 고치려면"
                ),
                onStop: {}
            )

            WorkingCardView(
                model: WorkingCardModel(
                    id: "ref-done",
                    botName: "Content Studio",
                    botIdentity: studioIdentity,
                    stage: .done,
                    state: .done,
                    elapsedSeconds: 4.2,
                    doneSummary: "완료 · 명령 1개 · 파일 3개",
                    steps: [
                        WorkingStep(id: "d1", kind: .thinking, label: "무엇을 할지 고름", status: .done),
                        WorkingStep(id: "d2", kind: .file, label: "파일 3개 읽음", status: .done),
                        WorkingStep(id: "d3", kind: .command, label: "명령 1개 실행함", detail: "종료 코드 0", status: .done)
                    ],
                    details: sampleDetails
                ),
                initiallyExpanded: true
            )

            SectionHeading(text: "늦을 때 · 멈출 때 · 실패할 때")
            WorkingCardView(
                model: WorkingCardModel(
                    id: "ref-late",
                    botName: "Content Studio",
                    botIdentity: studioIdentity,
                    stage: .usingTools,
                    state: .late,
                    elapsedSeconds: 42,
                    steps: [WorkingStep(id: "l1", kind: .command, label: "명령 1개 실행 중", detail: "swift test --filter WorkingCardTests", status: .running)],
                    note: .lateSilence(seconds: 20)
                ),
                onStop: {}
            )

            WorkingCardView(
                model: WorkingCardModel(
                    id: "ref-stopped",
                    botName: "Content Studio",
                    botIdentity: studioIdentity,
                    stage: .usingTools,
                    state: .stopped,
                    elapsedSeconds: 28,
                    steps: [
                        WorkingStep(id: "st1", kind: .file, label: "파일 3개 읽음", detail: "src/auth/login.tsx · +2", status: .done),
                        WorkingStep(id: "st2", kind: .command, label: "명령 1개 실행 중", detail: "swift test --filter WorkingCardTests", status: .skipped)
                    ],
                    note: .stoppedRepositoryIntact
                ),
                onRetry: {}
            )

            WorkingCardView(
                model: WorkingCardModel(
                    id: "ref-failed",
                    botName: "Content Studio",
                    botIdentity: studioIdentity,
                    stage: .usingTools,
                    state: .failed,
                    elapsedSeconds: 6,
                    steps: [
                        WorkingStep(id: "f1", kind: .file, label: "파일 3개 읽음", status: .done),
                        WorkingStep(id: "f2", kind: .command, label: "명령 1개 실패", detail: "종료 코드 127 · command not found", status: .failed)
                    ],
                    note: .commandFailed
                ),
                onRetry: {}
            )

            SectionHeading(text: "룸 동시 답변")
            WorkingRoomStackView(
                roomName: "11월 릴리스 룸",
                entries: [
                    WorkingCardModel(
                        id: "room-1",
                        botName: "Content Studio",
                        botIdentity: studioIdentity,
                        stage: .writing,
                        state: .running,
                        elapsedSeconds: 9,
                        steps: [
                            WorkingStep(id: "r1", kind: .file, label: "지난 릴리스 노트 4개 읽음", status: .done),
                            WorkingStep(id: "r2", kind: .writing, label: "초안 쓰는 중", status: .running)
                        ]
                    ),
                    WorkingCardModel(
                        id: "room-2",
                        botName: "Coder Bridge",
                        botIdentity: coderIdentity,
                        stage: .usingTools,
                        state: .running,
                        elapsedSeconds: 22,
                        steps: [WorkingStep(id: "r3", kind: .command, label: "명령 1개 실행 중", detail: "git diff --stat", status: .running)]
                    ),
                    WorkingCardModel(
                        id: "room-3",
                        botName: "QA Reviewer",
                        botIdentity: BotVisualIdentity(silhouette: .shield, hueIndex: 6),
                        stage: .thinking,
                        state: .waiting,
                        elapsedSeconds: 0,
                        steps: [WorkingStep(id: "r4", kind: .thinking, label: "차례를 기다리는 중", status: .skipped)]
                    )
                ],
                onStopAll: {},
                onStopEntry: { _ in }
            )
        }
    }
}
