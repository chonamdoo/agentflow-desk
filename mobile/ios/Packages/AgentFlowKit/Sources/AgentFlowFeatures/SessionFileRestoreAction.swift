import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

enum FileRestoreWords {
    struct Block: Equatable {
        let title: String
        let body: String
        let badge: String
        let tone: StatusTone
    }

    static let entry = "앞 시점으로 파일 되돌리기"
    static let running = "파일을 되돌리는 중이에요"
    static let ask = "이 답변 앞으로 되돌리기"
    static let confirmTitle = "파일을 되돌릴까요?"
    static let viewOnly = "보기만 할 수 있는 연결이라 되돌릴 수 없어요. 컴퓨터에서 이 휴대폰의 권한을 확인해 주세요."
    private static let shortTitleLength = 40

    static func title(_ point: FileRestorePoint) -> String {
        point.title.isEmpty ? "글 없이 보낸 말" : point.title
    }

    private static func shortTitle(_ point: FileRestorePoint) -> String {
        let title = Self.title(point)
        guard title.count > shortTitleLength else { return title }
        return title.prefix(shortTitleLength).trimmingCharacters(in: .whitespaces) + "…"
    }

    static func confirm(_ point: FileRestorePoint) -> String {
        "‘\(shortTitle(point))’ 앞의 상태로 돌아가요. 그 뒤에 직접 고친 파일도 함께 되돌아가요. 새로 만든 파일은 지워져요."
    }

    static func time(_ date: Date?, now: Date, calendar: Calendar = .current) -> String {
        guard let date else { return "시각 모름" }
        let parts = calendar.dateComponents([.month, .day, .hour, .minute], from: date)
        let days = calendar.dateComponents(
            [.day], from: calendar.startOfDay(for: date), to: calendar.startOfDay(for: now)
        ).day
        let day = switch days {
        case 0?: "오늘"
        case 1?: "어제"
        default: "\(parts.month ?? 0)월 \(parts.day ?? 0)일"
        }
        return day + String(format: " %02d:%02d", parts.hour ?? 0, parts.minute ?? 0)
    }

    static func done(_ outcome: SessionFileRestore.Outcome?) -> String? {
        guard let outcome, case .done(let restored, let deleted) = outcome.result else { return nil }
        let counts = switch (restored, deleted) {
        case (0, 0): "그때와 같아서 바뀐 파일은 없어요."
        case (_, 0): "파일 \(restored)개를 되돌렸어요."
        case (0, _): "새로 만든 파일 \(deleted)개를 지웠어요."
        default: "파일 \(restored)개를 되돌리고, 새로 만든 파일 \(deleted)개를 지웠어요."
        }
        return "‘\(shortTitle(outcome.point))’ 앞으로 되돌렸어요. \(counts) 대화 내용은 그대로 남아 있어요."
    }

    static func problem(_ outcome: SessionFileRestore.Outcome?) -> (title: String, detail: String)? {
        switch outcome?.result {
        case .refused(let reason):
            return (title: "되돌리지 못했어요", detail: reason)
        case .unknown:
            return (
                title: "되돌아갔는지 알 수 없어요",
                detail: "컴퓨터의 응답을 받지 못했어요. 다시 보내지는 않았으니 컴퓨터에서 파일을 먼저 확인해 주세요."
            )
        case .done, nil:
            return nil
        }
    }

    static func block(_ block: FileRestoreBlock) -> Block {
        switch block {
        case .notAvailable:
            Block(
                title: "이 대화에서는 되돌릴 수 없어요",
                body: "Git으로 관리하는 폴더에서 한 대화만 파일을 되돌릴 수 있어요.", badge: "없음", tone: .idle
            )
        case .busy:
            Block(
                title: "지금은 되돌릴 수 없어요",
                body: "답변이 진행 중이에요. 끝나거나 멈춘 뒤에 되돌릴 수 있어요.", badge: "진행 중", tone: .running
            )
        case .noAnswerYet:
            Block(
                title: "아직 되돌릴 답변이 없어요",
                body: "답변이 끝나면 그 앞 시점으로 되돌릴 수 있어요.", badge: "없음", tone: .idle
            )
        case .archived:
            Block(
                title: "지금은 되돌릴 수 없어요",
                body: "보관한 대화예요. 보관을 푼 뒤에 되돌릴 수 있어요.", badge: "보관함", tone: .idle
            )
        case .folderRemoved:
            Block(
                title: "이 대화에서는 되돌릴 수 없어요",
                body: "이 대화의 작업 폴더가 지워졌어요.", badge: "없음", tone: .idle
            )
        }
    }
}

private struct FileRestoreButtonLabel: View {
    @ScaledMetric(relativeTo: .body) private var size = AgentFlowTypeSize.ui
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: size, weight: .semibold))
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
    }
}

struct SessionFileRestoreAction: View {
    let connection: ConnectionStore?
    let sessionID: String

    var body: some View {
        if let connection, let work = FileRestoreWorks.shared.work(for: connection, sessionID: sessionID) {
            FileRestoreEntry(work: work).id(ObjectIdentifier(work))
        }
    }
}

struct FileRestoreEntry: View {
    let work: SessionFileRestore

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Button { work.open() } label: {
                FileRestoreButtonLabel(text: work.isRunning ? FileRestoreWords.running : FileRestoreWords.entry)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(work.isRunning)
            .accessibilityIdentifier("file-restore-open")
            if let problem = FileRestoreWords.problem(work.outcome) {
                RefusalNoticeBanner(title: problem.title, detail: problem.detail)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("file-restore-notice")
            }
        }
        .onChange(of: work.outcome?.id, initial: true) { _, _ in announce() }
        .onDisappear { work.leave() }
        .sheet(
            isPresented: Binding(get: { work.isOpen }, set: { if !$0 { work.close() } }),
            onDismiss: { work.sheetClosed() },
            content: {
                FileRestoreSheet(work: work, now: Date())
                    .presentationDetents([.medium, .large])
                    .presentationDragIndicator(.visible)
            }
        )
        .alert(
            FileRestoreWords.confirmTitle,
            isPresented: Binding(get: { work.confirming != nil }, set: { if !$0 { work.alertClosed() } }),
            presenting: work.confirming
        ) { _ in
            Button("되돌리기", role: .destructive) { work.confirm() }
            Button("취소", role: .cancel) { work.cancel() }
        } message: { point in
            Text(FileRestoreWords.confirm(point))
        }
    }

    private func announce() {
        let problem = FileRestoreWords.problem(work.outcome).map { "\($0.title). \($0.detail)" }
        guard let text = FileRestoreWords.done(work.outcome) ?? problem else { return }
        AccessibilityNotification.Announcement(text).post()
    }
}

struct FileRestoreSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let work: SessionFileRestore
    let now: Date

    private var points: [FileRestorePoint] {
        guard case .loaded(let timeline) = work.reading, timeline.block == nil else { return [] }
        return timeline.points
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            FileRestoreChoices(work: work, points: points, now: now)
                .padding(AgentFlowSpace.u4)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if !points.isEmpty { FileRestoreAsk(work: work).background(palette.bg) }
        }
        .screenBackground(palette)
    }
}

struct FileRestoreAsk: View {
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .footnote) private var noteSize = AgentFlowTypeSize.xxs
    let work: SessionFileRestore

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if work.viewOnly {
                Text(FileRestoreWords.viewOnly)
                    .font(.system(size: noteSize))
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Button { work.ask() } label: { FileRestoreButtonLabel(text: FileRestoreWords.ask) }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(work.viewOnly || work.chosen == nil)
                .accessibilityIdentifier("file-restore-ask")
        }
        .padding(AgentFlowSpace.u4)
    }
}

struct FileRestoreChoices: View {
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .title3) private var titleSize = AgentFlowTypeSize.title
    @ScaledMetric(relativeTo: .body) private var bodySize = AgentFlowTypeSize.body
    @ScaledMetric(relativeTo: .footnote) private var noteSize = AgentFlowTypeSize.xxs
    let work: SessionFileRestore
    let points: [FileRestorePoint]
    let now: Date

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            text(FileRestoreWords.entry, size: titleSize, weight: .semibold, color: palette.fg)
                .accessibilityAddTraits(.isHeader)
            switch work.reading {
            case .loading:
                text("시점을 불러오는 중이에요.", size: bodySize, color: palette.fg3)
            case .failed(let reason):
                RefusalNoticeBanner(title: "시점을 불러오지 못했어요", detail: reason)
                Button { work.open() } label: { FileRestoreButtonLabel(text: "다시 불러오기") }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
            case .loaded(let timeline):
                if let block = timeline.block {
                    blocked(FileRestoreWords.block(block), palette: palette)
                } else {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        text("어느 답변 앞으로 되돌릴까요?", size: bodySize, weight: .semibold, color: palette.fg)
                        text("파일만 되돌려요. 대화 내용은 그대로 남아요.", size: noteSize, color: palette.fg3)
                    }
                    LazyVStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        ForEach(points) { row($0, palette: palette) }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func text(_ value: String, size: CGFloat, weight: Font.Weight = .regular, color: Color) -> some View {
        Text(value)
            .font(.system(size: size, weight: weight))
            .foregroundStyle(color)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func blocked(_ words: FileRestoreWords.Block, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            StatusPill(text: words.badge, tone: words.tone)
            text(words.title, size: bodySize, weight: .semibold, color: palette.fg)
            text(words.body, size: noteSize, color: palette.fg3)
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func row(_ point: FileRestorePoint, palette: AgentFlowPalette) -> some View {
        let selected = work.chosen == point
        return Button { work.choose(point) } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: selected ? "largecircle.fill.circle" : "circle")
                    .font(.system(size: bodySize))
                    .foregroundStyle(selected ? palette.fg : palette.fg3)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    text(FileRestoreWords.title(point), size: bodySize, color: palette.fg)
                        .lineLimit(3)
                        .multilineTextAlignment(.leading)
                    text(FileRestoreWords.time(point.date, now: now), size: noteSize, color: palette.fg3)
                }
                Spacer(minLength: 0)
            }
            .padding(.vertical, AgentFlowSpace.u1_5)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("file-restore-point-\(point.turnID)")
    }
}

struct FileRestoreToast: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .footnote) private var textSize = AgentFlowTypeSize.xxs
    static let shownFor = Duration.seconds(6)
    let work: SessionFileRestore?

    func body(content: Content) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let words = FileRestoreWords.done(work?.outcome)
        content
            .overlay(alignment: .top) {
                if let words {
                    HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                        Image(systemName: "checkmark.circle").foregroundStyle(palette.done).accessibilityHidden(true)
                        Text(words).foregroundStyle(palette.fg).fixedSize(horizontal: false, vertical: true)
                    }
                    .font(.system(size: textSize, weight: .medium))
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                    .padding(AgentFlowSpace.u3)
                    .allowsHitTesting(false)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("file-restore-toast")
                }
            }
            .task(id: work?.outcome?.id) {
                guard let work, words != nil else { return }
                try? await Task.sleep(for: Self.shownFor)
                if !Task.isCancelled { work.acknowledge() }
            }
    }
}

extension View {
    @MainActor
    func fileRestoreToast(connection: ConnectionStore?, sessionID: String) -> some View {
        modifier(FileRestoreToast(work: connection.flatMap {
            FileRestoreWorks.shared.work(for: $0, sessionID: sessionID)
        }))
    }
}
