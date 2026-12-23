import AgentFlowData
import AgentFlowDesignSystem
import SwiftUI

struct ProjectDefaultModelRows: View {
    let catalog: ProjectModelCatalog?
    @Binding var choice: ProjectModelCatalog.Choice?
    @Binding var effort: String?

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
        } else {
            Text("모델 목록을 읽지 못했습니다.")
        }
    }
}
