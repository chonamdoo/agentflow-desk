import AgentFlowDomain

extension NewProjectSessionViewModel {
    func accountOverride(
        defaultProvider: String?,
        selected: [ProviderId: String],
        providers: ProviderDirectory
    ) -> NewChatAccountOverride? {
        let resolved = NewChatAccountOverride.resolve(
            defaultProvider: defaultProvider, selected: selected, providers: providers
        )
        if resolved == nil { sendError = NewChatAccountOverride.unresolvedNotice }
        return resolved
    }
}
