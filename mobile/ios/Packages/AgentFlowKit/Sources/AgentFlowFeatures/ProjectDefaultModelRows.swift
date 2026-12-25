import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ProjectDefaultModelSource: Equatable {
    let request: WorkspaceRequest
    let projectID: String
    let conversation: String?
}

struct ProjectModelRefreshNotice: Equatable, Identifiable {
    let id: String
    let failed: Bool
    let title: String
    let detail: String?
}

struct ProjectDefaultModelForm {
    private var source: ProjectDefaultModelSource?
    private(set) var catalog: ProjectModelCatalog?
    private(set) var loading = true
    private(set) var refreshing = false
    private(set) var refreshNotices: [ProjectModelRefreshNotice] = []
    var choice: ProjectModelCatalog.Choice?
    var effort: String?
    var reset = false

    var refreshTargets: [ProjectModelCatalog.ProviderTarget] {
        catalog?.providers ?? []
    }

    var refreshButtonTitle: String {
        if refreshing { return "불러오는 중…" }
        if refreshTargets.count == 1 { return "\(refreshTargets[0].name) 모델 다시 불러오기" }
        return "모든 모델 다시 불러오기"
    }

    mutating func begin(_ next: ProjectDefaultModelSource) {
        if let source, source.request != next.request || source.projectID != next.projectID {
            catalog = nil
            choice = nil
            effort = nil
            reset = false
            refreshNotices = []
        }
        source = next
        loading = true
        refreshing = false
    }

    mutating func finish(_ loaded: ProjectModelCatalog?, for request: ProjectDefaultModelSource) {
        guard source == request else { return }
        catalog = loaded
        choice = loaded?.keeping(choice)
        if choice == nil { effort = nil }
        loading = false
    }

    mutating func beginRefresh(for request: ProjectDefaultModelSource) -> [ProjectModelCatalog.ProviderTarget]? {
        guard source == request, !loading, !refreshing, !refreshTargets.isEmpty else { return nil }
        refreshing = true
        refreshNotices = []
        return refreshTargets
    }

    mutating func cancelRefresh(for request: ProjectDefaultModelSource) {
        guard source == request else { return }
        refreshing = false
    }

    mutating func finishRefresh(
        results: [(target: ProjectModelCatalog.ProviderTarget, result: Result<ProjectModelCatalog.RefreshResult, Error>)],
        reloaded: ProjectModelCatalog?,
        for request: ProjectDefaultModelSource
    ) {
        guard source == request else { return }
        var updated = catalog
        var notices: [ProjectModelRefreshNotice] = []
        for entry in results {
            switch entry.result {
            case .success(let payload) where payload.status != "failed":
                updated = updated?.applying(payload)
                notices.append(
                    ProjectModelRefreshNotice(
                        id: entry.target.id,
                        failed: false,
                        title: "\(entry.target.name) 모델 목록을 다시 불러왔어요.",
                        detail: nil
                    )
                )
            case .success(let payload):
                notices.append(
                    ProjectModelRefreshNotice(
                        id: entry.target.id,
                        failed: true,
                        title: "\(entry.target.name) 모델 목록을 다시 불러오지 못했어요",
                        detail: Self.cleaned(payload.error)
                    )
                )
            case .failure(let error):
                let raw = (error as? DomainError)?.userFacingMessageKo ?? error.localizedDescription
                notices.append(
                    ProjectModelRefreshNotice(
                        id: entry.target.id,
                        failed: true,
                        title: "\(entry.target.name) 모델 목록을 다시 불러오지 못했어요",
                        detail: Self.cleaned(raw)
                    )
                )
            }
        }
        if let reloaded {
            updated = reloaded
        }
        catalog = updated
        choice = updated?.keeping(choice)
        if choice == nil { effort = nil }
        refreshNotices = notices
        refreshing = false
    }

    func canSave(for current: ProjectDefaultModelSource) -> Bool {
        source == current && (reset || (!loading && !refreshing && choice != nil))
    }

    private static func cleaned(_ text: String?) -> String? {
        guard let trimmed = text?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }
}

enum ProjectDefaultModelRefresher {
    static func refresh(
        targets: [ProjectModelCatalog.ProviderTarget],
        client: WorkspaceClient,
        conversation: String?
    ) async -> (
        results: [(target: ProjectModelCatalog.ProviderTarget, result: Result<ProjectModelCatalog.RefreshResult, Error>)],
        reloaded: ProjectModelCatalog?,
        unauthorized: Bool
    ) {
        let raw = await withTaskGroup(
            of: (Int, ProjectModelCatalog.ProviderTarget, Result<ProjectModelCatalog.RefreshResult, Error>).self
        ) { group in
            for (index, target) in targets.enumerated() {
                group.addTask {
                    do {
                        let payload = try await client.refreshModels(target.id)
                        return (index, target, .success(payload))
                    } catch {
                        return (index, target, .failure(error))
                    }
                }
            }
            var collected: [(Int, ProjectModelCatalog.ProviderTarget, Result<ProjectModelCatalog.RefreshResult, Error>)] = []
            for await item in group { collected.append(item) }
            return collected.sorted { $0.0 < $1.0 }
        }
        let unauthorized = raw.contains { entry in
            if case .failure(DomainError.unauthorized) = entry.2 { return true }
            return false
        }
        let results = raw.map { (target: $0.1, result: $0.2) }
        let allSucceeded = !unauthorized && results.allSatisfy { entry in
            if case .success(let payload) = entry.result { return payload.status != "failed" }
            return false
        }
        let reloaded = allSucceeded ? try? await client.projectModelCatalog(conversation: conversation) : nil
        return (results, reloaded, unauthorized)
    }
}

struct ProjectDefaultModelRows: View {
    let catalog: ProjectModelCatalog?
    @Binding var choice: ProjectModelCatalog.Choice?
    @Binding var effort: String?
    var refreshTitle: String = ""
    var refreshing: Bool = false
    var refreshNotices: [ProjectModelRefreshNotice] = []
    var onRefresh: (() -> Void)? = nil

    var body: some View {
        if let catalog {
            if catalog.choices.isEmpty {
                Text("연결된 컴퓨터에서 받은 모델 목록이 없습니다.")
            } else {
                Picker("모델", selection: $choice) {
                    Text("모델 선택").tag(Optional<ProjectModelCatalog.Choice>.none)
                    ForEach(catalog.choices, id: \.self) { item in
                        Text("\(item.providerName) · \(item.label)").tag(Optional(item))
                    }
                }
                .onChange(of: choice) { _, _ in effort = nil }
                if let choice, !choice.efforts.isEmpty {
                    Picker("추론 강도", selection: $effort) {
                        Text("기본값").tag(Optional<String>.none)
                        ForEach(choice.efforts, id: \.self) { Text($0).tag(Optional($0)) }
                    }
                }
            }
            ForEach(catalog.gaps) { gap in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(gap.name)
                    Text(gap.reason).font(.footnote).foregroundStyle(.secondary)
                }
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityElement(children: .combine)
            }
            if let onRefresh {
                Button(action: onRefresh) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        if refreshing {
                            ProgressView().controlSize(.small)
                        } else {
                            Image(systemName: "arrow.clockwise")
                        }
                        Text(refreshTitle)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(refreshing)
                .accessibilityIdentifier("project-model-refresh")
            }
            ForEach(refreshNotices) { notice in
                InlineNotice(
                    tone: notice.failed ? .failed : .done,
                    icon: notice.failed ? "exclamationmark.triangle" : "checkmark.circle",
                    title: notice.title,
                    detail: notice.detail
                )
            }
        } else {
            Text("모델 목록을 읽지 못했습니다.")
        }
    }
}
