import AgentFlowAGUI
import AgentFlowDomain
import Foundation

// MARK: - GET /api/af/state

public struct AfStateDTO: Decodable, Sendable {
    public struct Waiting: Decodable, Sendable {
        public let kind: String?
        public let since: Double?
        public let retryAt: Double?
        public let retries: Int?

        enum CodingKeys: String, CodingKey {
            case kind, since, retries
            case retryAt = "retry_at"
        }
    }

    public struct Run: Decodable, Sendable {
        public let run: String
        public let project: String?
        public let cardState: String
        public let waiting: Waiting?
        public let actions: [[String: JsonValue]]?

        enum CodingKeys: String, CodingKey {
            case run, project, waiting, actions
            case cardState = "card_state"
        }
    }

    public struct Card: Decodable, Sendable {
        public let key: String
        public let title: String?
        public let run: String?
        public let cardState: String

        enum CodingKeys: String, CodingKey {
            case key, title, run
            case cardState = "card_state"
        }
    }

    public struct PullRequest: Decodable, Sendable {
        public let run: String
        public let sha: String
        public let url: String
        public let merged: Bool
    }

    public struct Project: Decodable, Sendable {
        public let id: String
        public let path: String?
        public let cards: [Card]?
        public let runs: [Run]?
        public let prs: [PullRequest]?
        public let hold: HoldDTO?
    }

    public struct HoldDTO: Decodable, Sendable {
        public let mode: String?
    }

    public let projects: [Project]?
    public let cards: [Card]?
    public let runs: [Run]?
    public let hold: HoldDTO?
}

public struct AfActRequestDTO: Encodable, Sendable {
    public let project: String
    public let run: String
    public let op: String
    public let index: Int
}

public struct AfOperationResultDTO: Decodable, Sendable {
    public let code: Int
    public let stdout: String?
    public let stderr: String?
    public let timedOut: Bool?
}

// MARK: - Usage

public struct UsageReportDTO: Decodable, Sendable {
    public struct Totals: Decodable, Sendable {
        public let costUsd: Double
    }

    public struct Series: Decodable, Sendable {
        public let dailyCostUsd: [Double]
    }

    public let timezone: String?
    public let days: [String]
    public let totals: Totals
    public let series: [String: [Series]]?
    public let billing: [String: String]?
}

public struct UsageLimitsDTO: Decodable, Sendable {
    public struct Window: Decodable, Sendable {
        public let provider: String
        public let windowId: String
        public let label: String
        public let status: String
        public let usedPercent: Double?
        public let resetsAt: FlexibleTimestamp?
    }

    public let windows: [Window]
}

public struct UsageBudgetsDTO: Decodable, Sendable {
    public struct Budget: Decodable, Sendable {
        public let id: String
        public let projectId: String?
        public let period: String
        public let limitUsd: Double
        public let warnAtPercent: Int?
    }

    public struct Status: Decodable, Sendable {
        public let budget: Budget
        public let spentUsd: Double
        public let state: String
    }

    public let budgets: [Status]
}

// MARK: - Incidents

public struct IncidentsOverviewDTO: Decodable, Sendable {
    public struct Draft: Decodable, Sendable {
        public let draftId: String
        public let contractId: String
        public let reasonCode: String
        public let status: String
        public let ownerRepo: String
        public let uniqueOccurrenceCount: Int

        enum CodingKeys: String, CodingKey {
            case draftId = "draft_id"
            case contractId = "contract_id"
            case reasonCode = "reason_code"
            case status
            case ownerRepo = "owner_repo"
            case uniqueOccurrenceCount = "unique_occurrence_count"
        }
    }

    public struct NonDefect: Decodable, Sendable {
        public let occurrenceId: String?

        enum CodingKeys: String, CodingKey {
            case occurrenceId = "occurrence_id"
        }
    }

    public let drafts: [Draft]
    public let privateDrafts: [Draft]
    public let unobserved: [NonDefect]
    public let envOnly: [NonDefect]
}

// MARK: - Rooms, network devices, evidence

public struct RoomsResponseDTO: Decodable, Sendable {
    public struct Room: Decodable, Sendable {
        public let roomId: String
        public let name: String
        public let mode: String
        public let state: String
        public let memberCount: Int
        public let maxHops: Int
    }

    public let rooms: [Room]
}

public struct NetworkStatusDTO: Decodable, Sendable {
    public struct Device: Decodable, Sendable {
        public let id: String
        public let label: String
        public let lastSeenAt: FlexibleTimestamp
        public let current: Bool
    }

    public let devices: [Device]
}

public struct QaEvidenceListDTO: Decodable, Sendable {
    public struct Artifact: Decodable, Sendable {
        public let artifactId: String
        public let kind: String
        public let mimeType: String
        public let sha256: String
        public let capturedAt: String
    }

    public struct Record: Decodable, Sendable {
        public let artifacts: [Artifact]
    }

    public let records: [Record]
}

public struct SnapshotSessionsDTO: Decodable, Sendable {
    public struct Session: Decodable, Sendable {
        public let id: String
        public let afRun: String?

        enum CodingKeys: String, CodingKey {
            case id
            case afRun = "af_run"
        }
    }

    public let sessions: [Session]?
}

public struct OrchestratorInput: Encodable, Sendable {
    public let text: String
}

public struct OrchestratorMessageRequestDTO: Encodable, Sendable {
    public let input: OrchestratorInput
    public let whenBusy: String
}

public struct OrchestratorMessageResponseDTO: Decodable, Sendable {
    public let sessionId: String?
    public let status: String?
}

// MARK: - Mapping

enum SurfaceMapper {
    private static func date(millis: Double?) -> Date? {
        millis.map { Date(timeIntervalSince1970: $0 / 1000) }
    }

    static func projectName(path: String?, id: String) -> String {
        guard let path, let last = path.split(separator: "/").last else { return id }
        return String(last)
    }

    static func board(
        state: AfStateDTO,
        approvals: [ApprovalRequest]
    ) -> BoardSnapshot {
        var cards: [BoardCard] = []
        var titles: [String: String] = [:]
        var seenRuns = Set<String>()
        var pullRequests: [RunPullRequest] = []

        func remember(_ items: [AfStateDTO.Card]?) {
            for card in items ?? [] {
                if let run = card.run, let title = card.title, !title.isEmpty { titles[run] = title }
            }
        }
        remember(state.cards)
        for project in state.projects ?? [] { remember(project.cards) }

        func appendRuns(_ runs: [AfStateDTO.Run]?, project: String?, name: String?) {
            for run in runs ?? [] where !seenRuns.contains(run.run) {
                let known = CardState(rawValue: run.cardState.uppercased())
                let cardState = known ?? .idle
                // A state this app does not know is kept, with the server's raw word, not dropped.
                if known != nil, [.merged, .cancelled, .idle].contains(cardState) { continue }
                seenRuns.insert(run.run)
                let projectId = run.project ?? project ?? ""
                let kind = WaitingKind(serverValue: run.waiting?.kind)
                let short = run.run.count > 12 ? String(run.run.prefix(12)) : run.run
                cards.append(
                    BoardCard(
                        id: "run:\(run.run)",
                        title: titles[run.run] ?? "run \(short)",
                        cardState: cardState,
                        rawState: known == nil ? run.cardState : nil,
                        waitingKind: kind,
                        kindTag: cardState == .readyToMerge ? "pr_review" : (cardState == .blocked ? "run_failed" : nil),
                        origin: .afRun(project: projectId, run: run.run),
                        characterSeed: run.run,
                        projectName: name,
                        waitingSince: date(millis: run.waiting?.since),
                        retryAt: date(millis: run.waiting?.retryAt),
                        retries: run.waiting?.retries
                    )
                )
            }
        }
        for project in state.projects ?? [] {
            appendRuns(project.runs, project: project.id, name: projectName(path: project.path, id: project.id))
            for pr in project.prs ?? [] {
                pullRequests.append(RunPullRequest(run: pr.run, sha: pr.sha, url: pr.url, merged: pr.merged))
            }
        }
        appendRuns(state.runs, project: nil, name: nil)

        for approval in approvals {
            cards.append(
                BoardCard(
                    id: "approval:\(approval.id)",
                    title: approval.source == .decisionInbox ? approval.title : "\(approval.authorityTool) → \(approval.authorityTarget)",
                    cardState: .needsYou,
                    waitingKind: .human,
                    kindTag: "approval",
                    origin: .approval(approvalId: approval.id),
                    characterSeed: approval.botId,
                    waitingSince: approval.createdAt,
                    expiresAt: approval.source == .botApproval ? approval.expiresAt : nil,
                    requiresBiometric: approval.requiresBiometric
                )
            )
        }
        let holdActive = state.hold != nil || (state.projects ?? []).contains { $0.hold != nil }
        return BoardSnapshot(cards: cards, pullRequests: pullRequests, holdActive: holdActive)
    }

    static func notification(_ dto: InboxItemDTO) -> NotificationItem {
        let kind: NotificationKind
        var isError = false
        var rawKind: String?
        switch dto.kind {
        case "pr_review": kind = .ready
        case "run_failed", "attach_failed":
            kind = .blocked
            isError = true
        case "cleanup_failed":
            kind = .cleanup
            isError = true
        case "approval", "question", "spec_approval", "setup_change", "conflict", "triage":
            kind = .needsYou
        case "info": kind = .info
        default:
            kind = .info
            rawKind = dto.kind
        }
        return NotificationItem(
            id: dto.id,
            title: dto.title,
            kind: kind,
            isError: isError,
            createdAt: dto.createdAt?.date,
            rawKind: rawKind
        )
    }

    static func actions(from run: AfStateDTO.Run?) -> [RunAction] {
        guard let run, let actions = run.actions else { return [] }
        var result: [RunAction] = []
        for (index, entry) in actions.enumerated() {
            guard case .string(let op)? = entry["op"],
                  ["approve", "spec_approve", "spec_confirm"].contains(op) else { continue }
            var label = op
            if case .string(let text)? = entry["label"], !text.isEmpty { label = text }
            result.append(RunAction(index: index, op: op, label: label, actionKey: ""))
        }
        return result
    }

    static func usage(
        report: UsageReportDTO,
        limits: UsageLimitsDTO,
        budgets: UsageBudgetsDTO,
        projectNames: [String: String]
    ) -> UsageOverview {
        let dayCount = report.days.count
        var daily = [Double](repeating: 0, count: dayCount)
        for series in report.series?["provider"] ?? [] {
            for (index, value) in series.dailyCostUsd.enumerated() where index < dayCount {
                daily[index] += value
            }
        }
        let last = Array(daily.suffix(14))
        let labels = Array(report.days.suffix(14))
        let billing = (report.billing ?? [:]).values
        let subscription = !billing.isEmpty && billing.allSatisfy { $0 == "subscription" }
        let windows = limits.windows.map { window -> UsageLimitWindow in
            UsageLimitWindow(
                id: "\(window.provider):\(window.windowId)",
                label: "\(window.provider.capitalized) · \(window.label)",
                status: UsageLimitWindow.Status(rawValue: window.status) ?? .ok,
                usedPercent: window.usedPercent.map { Int($0.rounded()) },
                resetsAt: window.resetsAt?.date
            )
        }
        let rows = budgets.budgets.map { status -> UsageBudgetRow in
            UsageBudgetRow(
                id: status.budget.id,
                scopeName: status.budget.projectId.map { projectNames[$0] ?? $0 } ?? "전체 프로젝트",
                isDaily: status.budget.period == "daily",
                warnAtPercent: status.budget.warnAtPercent ?? 80,
                state: UsageBudgetRow.State(rawValue: status.state) ?? .ok,
                spentUsd: status.spentUsd,
                limitUsd: status.budget.limitUsd
            )
        }
        return UsageOverview(
            rangeFrom: report.days.first ?? "",
            rangeTo: report.days.last ?? "",
            timezone: report.timezone ?? "UTC",
            totalCostUsd: report.totals.costUsd,
            averagePerDayUsd: dayCount > 0 ? report.totals.costUsd / Double(dayCount) : 0,
            dailyUsd: last,
            dailyLabels: labels,
            billedBySubscription: subscription,
            limits: windows,
            budgets: rows
        )
    }

    static func incidents(_ dto: IncidentsOverviewDTO) -> IncidentOverview {
        func row(_ draft: IncidentsOverviewDTO.Draft, isPrivate: Bool) -> IncidentDraftRow {
            IncidentDraftRow(
                id: draft.draftId,
                contractId: draft.contractId,
                reasonCode: draft.reasonCode,
                status: draft.status,
                ownerRepo: draft.ownerRepo,
                occurrenceCount: draft.uniqueOccurrenceCount,
                isPrivate: isPrivate
            )
        }
        return IncidentOverview(
            sharedDrafts: dto.drafts.map { row($0, isPrivate: false) },
            privateDrafts: dto.privateDrafts.map { row($0, isPrivate: true) },
            unobservedCount: dto.unobserved.count,
            envOnlyCount: dto.envOnly.count
        )
    }
}
