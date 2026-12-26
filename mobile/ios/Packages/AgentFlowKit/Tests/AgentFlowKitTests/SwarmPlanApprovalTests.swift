@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

private actor FakeSwarmBatchRepository: SwarmBatchRepository {
    struct ApproveCall: Equatable, Sendable {
        let projectId: String
        let batchId: String
        let planSha: String
        let compositionsShown: Bool
    }

    struct ReviseCall: Equatable, Sendable {
        let projectId: String
        let batchId: String
        let planSha: String
        let baseOid: String?
        let slices: [SwarmPlanSliceEdit]
    }

    private var listQueue: [Result<[SwarmPlanBatch], Error>]
    private var defaultList: [SwarmPlanBatch]
    private var approveQueue: [Result<SwarmPlanDecisionResult, Error>]
    private var rejectResult: Result<SwarmPlanDecisionResult, Error>
    private var reviseResult: Result<SwarmPlanBatch, Error>
    private var retryResult: Result<SwarmPlanRetryResult, Error>

    private(set) var listCallCount = 0
    private(set) var approveCalls: [ApproveCall] = []
    private(set) var rejectCallCount = 0
    private(set) var reviseCalls: [ReviseCall] = []
    private(set) var retryCallCount = 0

    init(
        batches: [SwarmPlanBatch] = [],
        listQueue: [Result<[SwarmPlanBatch], Error>] = [],
        approveQueue: [Result<SwarmPlanDecisionResult, Error>] = [],
        rejectResult: Result<SwarmPlanDecisionResult, Error> = .success(SwarmPlanDecisionResult(slices: [])),
        reviseResult: Result<SwarmPlanBatch, Error>? = nil,
        retryResult: Result<SwarmPlanRetryResult, Error> = .success(
            SwarmPlanRetryResult(slices: [], retried: [], preserved: [], unknown: [], excludedCancelled: [])
        )
    ) {
        self.defaultList = batches
        self.listQueue = listQueue
        self.approveQueue = approveQueue
        self.rejectResult = rejectResult
        self.reviseResult = reviseResult ?? .success(
            batches.first ?? SwarmPlanBatch(batchId: "b", planSha: "s2", state: "proposed", baseOid: "oid", slices: [])
        )
        self.retryResult = retryResult
    }

    func setDefaultList(_ batches: [SwarmPlanBatch]) {
        defaultList = batches
    }

    func listBatches(projectId: String, state: String, limit: Int) async throws -> [SwarmPlanBatch] {
        listCallCount += 1
        if !listQueue.isEmpty {
            return try listQueue.removeFirst().get()
        }
        return defaultList
    }

    func inspectBatch(projectId: String, batchId: String) async throws -> SwarmPlanBatch {
        if let match = defaultList.first(where: { $0.batchId == batchId }) {
            return match
        }
        throw DomainError.serverRefused(code: "plan_not_found", message: "not found")
    }

    func approveBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        compositionsShown: Bool
    ) async throws -> SwarmPlanDecisionResult {
        approveCalls.append(
            ApproveCall(
                projectId: projectId,
                batchId: batchId,
                planSha: planSha,
                compositionsShown: compositionsShown
            )
        )
        if !approveQueue.isEmpty {
            return try approveQueue.removeFirst().get()
        }
        return SwarmPlanDecisionResult(slices: [])
    }

    func rejectBatch(projectId: String, batchId: String, planSha: String) async throws -> SwarmPlanDecisionResult {
        rejectCallCount += 1
        return try rejectResult.get()
    }

    func reviseBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        baseOid: String?,
        slices: [SwarmPlanSliceEdit]
    ) async throws -> SwarmPlanBatch {
        reviseCalls.append(
            ReviseCall(projectId: projectId, batchId: batchId, planSha: planSha, baseOid: baseOid, slices: slices)
        )
        return try reviseResult.get()
    }

    func retryBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        sliceRefs: [String]?
    ) async throws -> SwarmPlanRetryResult {
        retryCallCount += 1
        return try retryResult.get()
    }
}

final class SwarmPlanApprovalTests: XCTestCase {
    private static func sampleBatch(
        batchId: String = "batch-1",
        planSha: String = "sha-v1-1234567890",
        state: String = "proposed",
        effort: String? = "high",
        composition: SwarmPlanComposition? = SwarmPlanComposition(
            selector: ".agent-flow/compositions/demo-flow.yaml",
            label: "데모 흐름",
            disposition: "managed",
            sha256: "abcdef0123456789extra"
        ),
        provider: String = "brand-new-cli",
        retryable: Bool = false
    ) -> SwarmPlanBatch {
        SwarmPlanBatch(
            batchId: batchId,
            planSha: planSha,
            state: state,
            baseOid: "0123456789abcdef",
            slices: [
                SwarmPlanSlice(
                    ref: "slice-a",
                    sliceId: "sid-1",
                    task: "휴대폰 승인 카드 wiring 구현",
                    ownedPaths: ["mobile/ios/A.swift"],
                    acceptanceCommand: "swift test",
                    provider: provider,
                    model: "model-x",
                    effort: effort,
                    composition: composition,
                    state: state == "proposed" ? "proposed" : "failed",
                    status: state == "proposed" ? "proposed" : "failed",
                    retryable: retryable
                ),
            ]
        )
    }

    func testReviseSliceEncodingDistinguishesKeepClearAndSet() throws {
        let dto = SwarmPlanReviseRequestDTO(
            planSha: "sha-1",
            baseOid: "oid-1",
            slices: [
                SwarmPlanReviseSliceRequestDTO(
                    SwarmPlanSliceEdit(
                        ref: "keep-all",
                        task: "t1",
                        ownedPaths: ["a.swift"],
                        acceptanceCommand: "swift test",
                        provider: "brand-new-cli",
                        model: "m1",
                        effort: .keep,
                        composition: .keep
                    )
                ),
                SwarmPlanReviseSliceRequestDTO(
                    SwarmPlanSliceEdit(
                        ref: "clear-both",
                        task: "t2",
                        ownedPaths: ["b.swift"],
                        acceptanceCommand: "swift test",
                        provider: "brand-new-cli",
                        model: "m1",
                        effort: .clear,
                        composition: .clear
                    )
                ),
                SwarmPlanReviseSliceRequestDTO(
                    SwarmPlanSliceEdit(
                        ref: "set-both",
                        task: "t3",
                        ownedPaths: ["c.swift"],
                        acceptanceCommand: "swift test",
                        provider: "brand-new-cli",
                        model: "m1",
                        effort: .set("low"),
                        composition: .set(".agent-flow/compositions/next.yaml")
                    )
                ),
            ]
        )

        let data = try JSONEncoder().encode(dto)
        let root = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let slices = try XCTUnwrap(root["slices"] as? [[String: Any]])
        XCTAssertEqual(slices.count, 3)

        XCTAssertFalse(slices[0].keys.contains("effort"))
        XCTAssertFalse(slices[0].keys.contains("composition"))

        XCTAssertTrue(slices[1].keys.contains("effort"))
        XCTAssertTrue(slices[1]["effort"] is NSNull)
        XCTAssertTrue(slices[1].keys.contains("composition"))
        XCTAssertTrue(slices[1]["composition"] is NSNull)

        XCTAssertEqual(slices[2]["effort"] as? String, "low")
        XCTAssertEqual(slices[2]["composition"] as? String, ".agent-flow/compositions/next.yaml")
    }

    func testBatchDtoDecodesCompactReviseResponseWithoutRuntimeFields() throws {
        let json = """
        {
          "batchId": "b-1",
          "planSha": "sha-2",
          "previousPlanSha": "sha-1",
          "state": "proposed",
          "baseOid": "abc",
          "slices": [
            {
              "ref": "s1",
              "task": "check",
              "ownedPaths": ["x.swift"],
              "acceptanceCommand": "true",
              "provider": "brand-new-cli",
              "model": "m2",
              "effort": null,
              "composition": null
            }
          ]
        }
        """
        let batch = try JSONDecoder().decode(SwarmPlanBatchDTO.self, from: Data(json.utf8)).toDomain()
        XCTAssertEqual(batch.batchId, "b-1")
        XCTAssertEqual(batch.previousPlanSha, "sha-1")
        XCTAssertEqual(batch.slices.first?.effortDisplayLabel, "기본")
        XCTAssertNil(batch.slices.first?.composition)
        XCTAssertFalse(batch.hasCompositions)
        XCTAssertEqual(batch.slices.first?.provider, "brand-new-cli")
    }

    @MainActor
    func testApproveSendsCompositionsShownOnlyAfterDisplayForCurrentSha() async {
        let v1 = Self.sampleBatch(planSha: "sha-v1")
        let v2 = Self.sampleBatch(planSha: "sha-v2")
        let repo = FakeSwarmBatchRepository(batches: [v1])
        let vm = SwarmPlanViewModel()

        await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)
        let firstOk = await vm.approve(batch: v1, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
        XCTAssertTrue(firstOk)

        vm.markCompositionsShown(for: v1)
        let secondOk = await vm.approve(batch: v1, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
        XCTAssertTrue(secondOk)

        let thirdOk = await vm.approve(batch: v2, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
        XCTAssertTrue(thirdOk)

        let calls = await repo.approveCalls
        XCTAssertEqual(calls.map(\.compositionsShown), [false, true, false])
    }

    @MainActor
    func testConflictErrorsReloadOnceWithoutAutoRetry() async {
        for code in ["composition_changed", "composition_not_shown", "plan_sha_mismatch", "plan_already_consumed"] {
            let batch = Self.sampleBatch()
            let repo = FakeSwarmBatchRepository(
                batches: [batch],
                approveQueue: [.failure(DomainError.serverRefused(code: code, message: "conflict"))]
            )
            let vm = SwarmPlanViewModel()
            await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)
            vm.markCompositionsShown(for: batch)

            let ok = await vm.approve(batch: batch, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
            XCTAssertFalse(ok)
            XCTAssertEqual(vm.reloadCountForConflict, 1)
            let approveCount = await repo.approveCalls.count
            let listCount = await repo.listCallCount
            XCTAssertEqual(approveCount, 1)
            XCTAssertEqual(listCount, 2)
            XCTAssertEqual(vm.actionError, SwarmPlanErrorCopy.messageKo(code: code))
        }
    }

    @MainActor
    func testReadonlyAndProjectNotFoundBlockAndExplain() async {
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .readonly, estopActive: false, hostMode: nil, isOffline: false))
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: true, hostMode: nil, isOffline: false))
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .quarantine, isOffline: false))
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .adopting, isOffline: false))
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: false, hostMode: nil, isOffline: true))
        XCTAssertTrue(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: false))

        let repo = FakeSwarmBatchRepository(
            listQueue: [.failure(DomainError.serverRefused(code: "project_not_found", message: "missing"))]
        )
        let vm = SwarmPlanViewModel()
        await vm.load(projectId: "proj-hidden", authContextKey: "host-a", repository: repo)
        XCTAssertEqual(vm.loadErrorCode, "project_not_found")
        XCTAssertEqual(vm.loadError, "이 연결에서 볼 수 없는 프로젝트예요.")
    }

    @MainActor
    func testCompositionMetadataFormatting() {
        let comp = SwarmPlanComposition(
            selector: ".agent-flow/compositions/demo-flow.yaml",
            label: "데모 흐름",
            disposition: "managed",
            sha256: "0123456789abcdef9999"
        )
        XCTAssertEqual(comp.filename, "demo-flow.yaml")
        XCTAssertEqual(comp.sha256Prefix, "0123456789ab")
    }

    @MainActor
    func testCaptureSwarmPlanCardImagesIfRequested() async throws {
        guard let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_SWARM_PLAN_DIR"],
              !outputDir.isEmpty else {
            return
        }
        let dirURL = URL(fileURLWithPath: outputDir, isDirectory: true)
        try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)

        let batch = Self.sampleBatch()
        let repo = FakeSwarmBatchRepository(batches: [batch])
        let vm = SwarmPlanViewModel()
        await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)

        let widths: [CGFloat] = [320, 375]
        let schemes: [(String, ColorScheme)] = [("light", .light), ("dark", .dark)]
        for width in widths {
            for (name, scheme) in schemes {
                let palette = AgentFlowPalette.resolved(for: scheme)
                let view = SwarmPlanSection(
                    projectId: "proj-1",
                    authContextKey: "host-a",
                    canMutate: true,
                    repository: nil,
                    viewModel: vm
                )
                .padding(AgentFlowSpace.u4)
                .frame(width: width)
                .background(palette.bg)
                .environment(\.colorScheme, scheme)

                let renderer = ImageRenderer(content: view)
                renderer.scale = 2.0
                renderer.proposedSize = ProposedViewSize(width: width, height: nil)
                let cgImage = try XCTUnwrap(renderer.cgImage)
                let nsImage = NSImage(cgImage: cgImage, size: NSSize(width: cgImage.width, height: cgImage.height))
                let tiff = try XCTUnwrap(nsImage.tiffRepresentation)
                let bitmap = try XCTUnwrap(NSBitmapImageRep(data: tiff))
                let png = try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
                try png.write(to: dirURL.appendingPathComponent("swarm-plan-\(Int(width))-\(name).png"))
            }
        }
    }
}
