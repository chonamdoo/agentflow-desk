import AgentFlowDomain
import Foundation

extension ProviderId {
    static let claude = ProviderId("claude")
    static let codex = ProviderId("codex")
    static let agy = ProviderId("agy")
}

private let knownEntries = [
    ProviderEntry(id: .claude, displayName: "Claude", aliases: ["claude-code"]),
    ProviderEntry(id: .codex, displayName: "Codex"),
    ProviderEntry(id: .agy, displayName: "Antigravity", aliases: ["antigravity"]),
]

let knownProviders = ProviderDirectory(knownEntries)

let testProviders = ProviderDirectory(knownEntries + [
    ProviderEntry(id: ProviderId("aurora"), displayName: "오로라", aliases: ["aurora-cli"]),
    ProviderEntry(id: ProviderId("nova-local"), displayName: "노바 로컬", usesLogin: false),
])

let testProviderSnapshotJSON = """
{
  "providers": [
    { "id": "claude", "displayName": "Claude", "aliases": ["claude-code"], "loginCommand": "claude auth login" },
    { "id": "codex", "displayName": "Codex", "aliases": [], "loginCommand": "codex login" },
    { "id": "agy", "displayName": "Antigravity", "aliases": ["antigravity"], "loginCommand": "agy acp --login" },
    { "id": "aurora", "displayName": "오로라", "aliases": ["aurora-cli"], "loginCommand": "aurora login" },
    { "id": "nova-local", "displayName": "노바 로컬", "aliases": [], "loginCommand": null }
  ],
  "settings": { "mobile": { "allowConversationAccountSwitch": true } }
}
"""
