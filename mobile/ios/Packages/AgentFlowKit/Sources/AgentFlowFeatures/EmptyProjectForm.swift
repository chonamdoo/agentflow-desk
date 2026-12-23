import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

enum AddProjectMethod: String, CaseIterable {
    case folder = "컴퓨터의 폴더"
    case blank = "빈 프로젝트"
}

extension ConnectionState {
    var addProjectBlockedReason: String? {
        guard !canEditWorkspace else { return nil }
        guard let activeProfile, !requiresRepair else {
            return "컴퓨터와 연결이 끊겼어요. 다시 연결한 뒤 추가해 주세요."
        }
        guard activeProfile.scope == .standard else {
            return "이 휴대폰은 보기 전용으로 연결돼 있어요. 컴퓨터에서 권한을 바꿔 다시 연결해 주세요."
        }
        return "컴퓨터에 연결하지 못했어요. 연결을 확인한 뒤 다시 시도해 주세요."
    }
}

@MainActor
@Observable
final class EmptyProjectCreation {
    enum Notice: Equatable {
        case refused(String)
        case unconfirmed(String?)
    }

    private(set) var name = ""
    private(set) var busy = false
    private(set) var notice: Notice?

    var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    var canCreate: Bool {
        if case .unconfirmed = notice { return false }
        return !busy && !trimmedName.isEmpty
    }

    func edit(_ value: String) {
        guard !busy, value != name else { return }
        name = value
        notice = nil
    }

    @discardableResult
    func create(_ connection: ConnectionStore, created: @escaping @MainActor (String) -> Void) -> Task<Void, Never>? {
        guard let workspace = connection.state.workspace else { return nil }
        return create(connection, send: { try await workspace.createEmptyProject(name: $0) }, created: created)
    }

    @discardableResult
    func create(
        _ connection: ConnectionStore,
        send: @escaping @Sendable (String) async throws -> EmptyProjectOutcome,
        created: @escaping @MainActor (String) -> Void
    ) -> Task<Void, Never>? {
        guard canCreate, connection.state.canEditWorkspace else { return nil }
        let request = WorkspaceRequest(connection.state)
        let value = trimmedName
        busy = true
        notice = nil
        return Task {
            defer { busy = false }
            do {
                let outcome = try await send(value)
                guard request.accepts(connection) else { return }
                switch outcome {
                case .created(let id): created(id)
                case .refused(let reason): notice = .refused(reason)
                case .unconfirmed(let detail): notice = .unconfirmed(detail)
                }
            } catch {
                guard request.accepts(connection, error: error) else { return }
                notice = .refused((error as? DomainError)?.userFacingMessageKo ?? "연결 상태와 프로젝트 목록을 확인해 주세요.")
            }
        }
    }
}

struct AddProjectMethodSection: View {
    @Binding var method: AddProjectMethod
    let busy: Bool
    let blockedReason: String?

    var body: some View {
        Section {
            AgentFlowSegmentedTabs(
                AddProjectMethod.allCases, selected: method, label: \.rawValue, identifier: { "add-project-\($0)" }
            ) { method = $0 }
                .disabled(busy)
                .accessibilityElement(children: .contain)
                .accessibilityLabel("추가하는 방법")
            if let blockedReason {
                InlineNotice(title: "지금은 추가할 수 없어요", detail: blockedReason)
                    .accessibilityIdentifier("add-project-blocked")
            }
        }
        .listRowBackground(Color.clear)
        .listRowInsets(EdgeInsets())
    }
}

struct EmptyProjectSection: View {
    let creation: EmptyProjectCreation
    let submit: () -> Void
    let checkList: (String) -> Void

    var body: some View {
        Section("프로젝트 이름") {
            TextField("예: 봄 모집 캠페인", text: Binding(get: { creation.name }, set: { creation.edit($0) }))
                .autocorrectionDisabled()
                .disabled(creation.busy)
                .submitLabel(.done)
                .onSubmit(submit)
                .frame(minHeight: AgentFlowComponentSize.composerButton)
                .accessibilityLabel("프로젝트 이름")
                .accessibilityIdentifier("empty-project-name")
            Text("글, 디자인, 광고처럼 코드가 없는 일도 이 프로젝트에서 해요.").font(.footnote)
            Text("추가해도 작업은 시작되지 않아요. 첫 메시지를 보내면 시작해요.").font(.footnote)
        }
        switch creation.notice {
        case .refused(let reason):
            RefusalNoticeBanner(title: "프로젝트를 만들지 못했어요", detail: reason)
                .accessibilityIdentifier("empty-project-refused")
        case .unconfirmed(let detail):
            Section {
                InlineNotice(
                    icon: "exclamationmark.triangle",
                    title: "만들어졌는지 확인하지 못했어요",
                    detail: [detail, "이미 만들어졌을 수 있어요. 다시 만들기 전에 프로젝트 목록을 확인해 주세요."]
                        .compactMap { $0 }.joined(separator: "\n")
                )
                .accessibilityIdentifier("empty-project-unconfirmed")
                Button("목록 새로 읽기") { checkList(creation.trimmedName) }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .accessibilityIdentifier("empty-project-check-list")
            }
        case nil:
            EmptyView()
        }
    }
}

struct EmptyProjectSubmit: View {
    let creation: EmptyProjectCreation
    let allowed: Bool
    let submit: () -> Void

    var body: some View {
        Button(creation.busy ? "만드는 중…" : "만들기", action: submit)
            .disabled(!allowed || !creation.canCreate)
            .accessibilityIdentifier("empty-project-create")
    }
}
