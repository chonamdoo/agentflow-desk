import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ComposerModelPicker: View {
    let repository: any ComposerModelRepository
    let target: ComposerModelTarget
    let currentModel: String?
    @Binding var selection: ComposerModel?

    @Environment(\.colorScheme) private var colorScheme
    @State private var presented = false
    @State private var models: [ComposerModel]?
    @State private var error: String?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button {
            models = nil
            error = nil
            presented = true
        } label: {
            Label(selection?.label ?? currentModel ?? "모델 선택", systemImage: "chevron.up.chevron.down")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
                .lineLimit(1)
                .frame(minHeight: 44)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityLabel("대화 모델")
        .accessibilityValue(selection?.label ?? currentModel ?? "기본 모델")
        .sheet(isPresented: $presented) {
            NavigationStack {
                List {
                    if let error { Text(error) }
                    Button {
                        selection = nil
                        presented = false
                    } label: {
                        HStack {
                            Text("기본 모델")
                            if selection == nil { Image(systemName: "checkmark") }
                        }
                    }
                    if let models {
                        if models.isEmpty {
                            Text("호스트에 사용 가능한 구독 모델이 없습니다.")
                        }
                        ForEach(models, id: \.self) { model in
                            Button {
                                selection = model
                                presented = false
                            } label: {
                                HStack {
                                    VStack(alignment: .leading) {
                                        Text(model.label)
                                        Text(model.provider).font(.caption).foregroundStyle(.secondary)
                                    }
                                    if selection == model { Image(systemName: "checkmark") }
                                }
                            }
                        }
                    } else if error == nil {
                        ProgressView()
                    }
                }
                .navigationTitle("구독 모델")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("닫기") { presented = false }
                    }
                }
            }
            .task {
                do {
                    models = try await repository.fetchComposerModels(for: target)
                } catch DomainError.serverRefused(let code, _) where code == "http_404" {
                    models = []
                } catch {
                    if !Task.isCancelled {
                        self.error = (error as? DomainError)?.userFacingMessageKo ?? error.localizedDescription
                    }
                }
            }
        }
    }
}
