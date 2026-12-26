@testable import AgentFlowData
import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

@MainActor
final class OutboundSendTests: XCTestCase {
    private let desk = SendDesk.shared
    private let issue = "/api/bots/tickets/issue"
    private let dispatch = "/api/bots/tickets/dispatch"
    private let send = "/api/connectors/team-chat/send-execute"

    override func setUp() async throws {
        desk.reset()
    }

    private func openPhone(scope: MobileScope = .standard) async throws -> SendPhone {
        let phone = try await SendPhone(scope: scope)
        try await phone.open()
        return phone
    }

    private func answer(_ code: Int, _ body: String) async throws -> OutboundSendResult {
        desk.reset(status: "approved")
        desk.answer(send: .json(code, body))
        let phone = try await openPhone()
        phone.approve()
        let result = try await phone.settle()
        XCTAssertEqual(desk.sendBodies.count, 1, body)
        return result
    }

    private func assertNoButtons(_ phone: SendPhone, _ message: String = "") throws {
        let status = try phone.status()
        XCTAssertTrue(status.replacesDecision, message)
        XCTAssertFalse(status.offersSend, message)
        XCTAssertFalse(status.offersCheck, message)
        XCTAssertNil(status.retryApprovalId, message)
    }

    func testApprovingIssuesDispatchesAndSendsOnceWithTheOriginalPreview() async throws {
        desk.answer(send: SendDesk.sent)
        let phone = try await openPhone()
        let approval = try XCTUnwrap(phone.store.state.approvals.first)
        XCTAssertFalse(approval.awaitingSend)
        XCTAssertFalse(try phone.status().replacesDecision)
        XCTAssertEqual(approval.sendPreview?.formattedRecipientsTarget, "[acme_chat] C_TEAM")

        phone.approve()
        phone.approve()
        let result = try await phone.settle()
        XCTAssertEqual(result, .sent(deliveredAt: "2026-12-23T03:40:12.120Z"))
        XCTAssertEqual(desk.paths, [issue, dispatch, send])
        XCTAssertEqual(desk.sendBodies, [SendDesk.sendBody])
        XCTAssertNil(phone.store.state.acceptedMessages["send-1"])
        XCTAssertEqual(try phone.status().notice.title, "보냈어요")
        XCTAssertEqual(try phone.status().notice.detail, "[acme_chat] C_TEAM")
        try assertNoButtons(phone)
        phone.approve()
        XCTAssertEqual(desk.paths.count, 3)
    }

    func testAnAlreadyApprovedRequestGoesOnToTheSend() async throws {
        desk.answer(issue: .json(409, #"{"error":{"code":"approval_not_pending","message":"already approved"}}"#))
        desk.answer(send: SendDesk.sent)
        let phone = try await openPhone()
        desk.approveElsewhere()
        phone.approve()
        guard case .sent = try await phone.settle() else { return XCTFail("\(String(describing: phone.card))") }
        XCTAssertEqual(desk.paths, [issue, send])
    }

    func testARequestRefusedElsewhereIsNotSentAsApproved() async throws {
        for isGone in [true, false] {
            desk.reset()
            desk.answer(issue: .json(409, #"{"error":{"code":"approval_not_pending","message":"Bot approval is already denied"}}"#))
            desk.answer(send: SendDesk.sent)
            let phone = try await openPhone()
            if isGone { desk.forget() }
            phone.approve()
            try await phone.wait { phone.store.state.decisionErrors["send-1"] != nil }
            XCTAssertNil(phone.card)
            let message = try XCTUnwrap(phone.store.state.decisionErrors["send-1"])
            XCTAssertTrue(message.contains("다른 기기에서 이미 처리됐을 수 있어요."))
            XCTAssertFalse(message.contains("보내지 않았어요"))
            XCTAssertTrue(try XCTUnwrap(phone.store.state.refusalBanner).contains("approval_not_pending"))
            XCTAssertTrue(desk.sendBodies.isEmpty)
        }
    }

    func testAListThatCannotBeReadAgainNeverSends() async throws {
        desk.answer(issue: .json(409, #"{"error":{"code":"approval_not_pending","message":"already approved"}}"#))
        desk.answer(send: SendDesk.sent)
        let phone = try await openPhone()
        desk.breakList()
        phone.approve()
        try await phone.wait { phone.store.state.decisionErrors["send-1"] != nil }
        XCTAssertNil(phone.card)
        XCTAssertTrue(try XCTUnwrap(phone.store.state.decisionErrors["send-1"]).contains("메시지는 보내지 않았어요."))
        XCTAssertTrue(desk.sendBodies.isEmpty)
    }

    func testARefusalAfterALostAnswerDoesNotSayItWasNotSent() async throws {
        desk.answer(send: .fail(.networkConnectionLost), .json(403, #"{"error":{"code":"forbidden","message":"Forbidden"}}"#))
        let phone = try await openPhone()
        phone.approve()
        let result = try await phone.settle()
        XCTAssertEqual(result, .unanswered)
        XCTAssertEqual(desk.sendBodies.count, 2)
    }

    func testARefusalWhileCheckingNeverSaysItWasNotSent() async throws {
        desk.answer(send: .fail(.networkConnectionLost), .fail(.notConnectedToInternet))
        let phone = try await openPhone()
        phone.approve()
        _ = try await phone.settle()
        desk.answer(send: .json(409, #"{"error":{"code":"estop_active","message":"Emergency stop is active"}}"#))
        phone.store.send(.checkSend(approvalId: "send-1"))
        let stopped = try await phone.settle()
        XCTAssertEqual(stopped, .unanswered)
        desk.answer(send: SendDesk.sent)
        phone.store.send(.checkSend(approvalId: "send-1"))
        guard case .sent = try await phone.settle() else { return XCTFail("\(String(describing: phone.card))") }
    }

    func testSendingTheNewCardForgetsTheFailedOne() {
        let first = OutboundSendFixture.approval
        var state = InboxState()
        state.outboundSends["send-1"] = OutboundSendCard(
            approval: first, phase: .settled(.notSent(reason: "channel_not_found", retryApprovalId: "send-2"))
        )
        state.outboundSends["send-2"] = OutboundSendCard(approval: first, phase: .sending, attempt: 1)
        let next = InboxReducer().reduce(
            state: state, intent: .sendSettled(approvalId: "send-2", result: .sent(), connection: 0, attempt: 1)
        ).state
        XCTAssertNil(next.outboundSends["send-1"])
        XCTAssertEqual(next.outboundSends["send-2"]?.result, .sent())
    }

    func testRejectingTheNewCardForgetsTheFailedOne() {
        var failed = InboxState(approvals: [OutboundSendFixture.approval])
        failed.outboundSends["send-0"] = OutboundSendCard(
            approval: OutboundSendFixture.approval, phase: .settled(.notSent(reason: "no", retryApprovalId: "send-1"))
        )
        let asked = InboxReducer().reduce(state: failed, intent: .decide(approvalId: "send-1", decision: .deny)).state
        let answered = InboxReducer().reduce(
            state: asked,
            intent: .decisionSubmitted(
                ApprovalOutcome(approvalId: "send-1", decision: .deny, acceptedByServer: true, message: "거절했습니다"),
                key: ApprovalDraftKey(approval: OutboundSendFixture.approval), connection: 0, attempt: 1
            )
        ).state
        XCTAssertNil(answered.outboundSends["send-0"])
    }

    func testAGlobalStopStillAllowsCheckingTheResult() {
        let waiting = OutboundSendStatus(
            approval: OutboundSendFixture.approval,
            card: OutboundSendCard(approval: OutboundSendFixture.approval, phase: .settled(.unanswered))
        )
        XCTAssertTrue(OutboundSendStatus.canCheck(scope: .standard))
        XCTAssertFalse(OutboundSendStatus.canCheck(scope: .readonly))
        XCTAssertFalse(OutboundSendStatus.canCheck(scope: nil))
        XCTAssertFalse(waiting.showsSendGate(scope: .standard, estopActive: true, hostMode: nil))
        XCTAssertTrue(waiting.showsSendGate(scope: .readonly, estopActive: false, hostMode: nil))
        let fresh = OutboundSendStatus(approval: OutboundSendFixture.approval, card: nil)
        XCTAssertTrue(fresh.showsSendGate(scope: .standard, estopActive: true, hostMode: nil))
        XCTAssertFalse(fresh.showsSendGate(scope: .standard, estopActive: false, hostMode: nil))
    }

    func testACardThatIsApprovedButUnsentOnlyCallsTheSendAndAsksNoFaceId() async throws {
        desk.reset(status: "approved")
        desk.answer(send: SendDesk.sent)
        let phone = try await openPhone()
        XCTAssertEqual(phone.store.state.approvals.map(\.awaitingSend), [true])
        XCTAssertEqual(try phone.status().notice.title, "아직 보내지 않았어요")
        XCTAssertTrue(try phone.status().offersSend)
        XCTAssertTrue(desk.calls.isEmpty)

        phone.store.send(.decide(approvalId: "send-1", decision: .deny))
        XCTAssertNil(phone.card)
        phone.approve()
        phone.approve()
        guard case .sent = try await phone.settle() else { return XCTFail("\(String(describing: phone.card))") }
        XCTAssertEqual(desk.calls, [SendDesk.Call(path: send, body: SendDesk.sendBody)])
        let prompts = await phone.biometrics.count
        XCTAssertEqual(prompts, 0)
    }

    func testARefusedApprovalNeverReachesTheSend() async throws {
        desk.answer(dispatch: .json(409, #"{"error":{"code":"approval_expired","message":"expired"}}"#))
        let phone = try await openPhone()
        phone.approve()
        try await phone.wait { phone.store.state.refusals["send-1"] != nil }
        XCTAssertEqual(phone.store.state.refusals["send-1"]?.code, "approval_expired")
        XCTAssertNil(phone.card)
        XCTAssertTrue(desk.sendBodies.isEmpty)
    }

    func testADroppedApprovalIsNotSentAndDoesNotClaimToBe() async throws {
        desk.answer(dispatch: .fail(.networkConnectionLost))
        let phone = try await openPhone()
        phone.approve()
        try await phone.wait { phone.store.state.decisionErrors["send-1"] != nil }
        XCTAssertTrue(try XCTUnwrap(phone.store.state.decisionErrors["send-1"]).contains("메시지는 보내지 않았어요."))
        XCTAssertNil(phone.card)
        XCTAssertNil(phone.store.state.settledMessage(for: "send-1"))
        XCTAssertTrue(desk.sendBodies.isEmpty)

        desk.answer(issue: .json(409, #"{"error":{"code":"approval_not_pending","message":"already approved"}}"#))
        desk.answer(send: SendDesk.sent)
        desk.approveElsewhere()
        phone.approve()
        guard case .sent = try await phone.settle() else { return XCTFail("\(String(describing: phone.card))") }
        XCTAssertNil(phone.store.state.decisionErrors["send-1"])
    }

    func testADroppedSendIsAskedAgainWithTheSameBodyAndReportsTheFirstResult() async throws {
        desk.answer(send: .fail(.networkConnectionLost), .json(
            409,
            #"{"error":{"code":"approval_already_consumed","message":"closed"},"delivery":{"state":"sent","deliveredAt":"2026-12-23T03:40:12.120Z"}}"#
        ))
        let phone = try await openPhone()
        phone.approve()
        let result = try await phone.settle()
        XCTAssertEqual(result, .sent(deliveredAt: "2026-12-23T03:40:12.120Z"))
        XCTAssertEqual(desk.sendBodies, [SendDesk.sendBody, SendDesk.sendBody])
    }

    func testAConnectionThatStaysDownIsUnansweredUntilThePersonChecks() async throws {
        desk.answer(send: .fail(.networkConnectionLost), .fail(.notConnectedToInternet))
        let phone = try await openPhone()
        phone.approve()
        let result = try await phone.settle()
        XCTAssertEqual(result, .unanswered)
        XCTAssertEqual(desk.sendBodies.count, 2)
        let status = try phone.status()
        XCTAssertEqual(status.notice.title, "보냈는지 확인하지 못했어요")
        XCTAssertTrue(status.offersCheck)
        XCTAssertFalse(status.offersSend)

        desk.answer(send: SendDesk.sent)
        phone.store.send(.checkSend(approvalId: "send-1"))
        phone.store.send(.checkSend(approvalId: "send-1"))
        guard case .sent = try await phone.settle() else { return XCTFail("\(String(describing: phone.card))") }
        XCTAssertEqual(desk.sendBodies, Array(repeating: SendDesk.sendBody, count: 3))
        XCTAssertEqual(desk.paths.filter { $0 == issue }.count, 1)
    }

    func testRunningOutOfTimeIsNotAFailureAndIsNotSentAgain() async throws {
        desk.answer(send: .fail(.timedOut))
        let phone = try await openPhone()
        phone.approve()
        let result = try await phone.settle()
        XCTAssertEqual(result, .unanswered)
        XCTAssertEqual(try phone.status().notice.title, "보냈는지 확인하지 못했어요")
        XCTAssertEqual(desk.sendBodies.count, 1)
    }

    func testTheCardStaysOnSendingUntilTheAnswerComesAndOnlyTheSendWaitsLonger() async throws {
        desk.answer(send: .held)
        let phone = try await openPhone()
        phone.approve()
        try await phone.wait { self.desk.isHolding }
        XCTAssertEqual(desk.timeout(of: send), 300)
        XCTAssertEqual(desk.timeout(of: issue), 90)
        XCTAssertEqual(desk.timeout(of: "/api/bots/approvals"), 60)

        phone.approve()
        phone.store.send(.checkSend(approvalId: "send-1"))
        try await phone.open()
        XCTAssertEqual(phone.card?.phase, .sending)
        XCTAssertTrue(try phone.status().isSending)
        XCTAssertEqual(try phone.status().notice.title, "메시지를 보내고 있어요")
        try assertNoButtons(phone)

        desk.release(200, #"{"ok":true}"#)
        let result = try await phone.settle()
        XCTAssertEqual(result, .sent())
        XCTAssertEqual(desk.sendBodies.count, 1)
    }

    func testAnUnknownDeliveryIsAskedOnceAndHasNoButton() async throws {
        for (code, body) in [
            (502, #"{"error":{"code":"upstream_timeout","message":"timed out"},"delivery":{"state":"unknown","reasonCode":"upstream_timeout"}}"#),
            (502, #"{"error":{"code":"delivery_failed","message":"no post id"},"delivery":{"state":"unknown","retryApprovalId":"send-9"}}"#),
            (409, #"{"error":{"code":"approval_already_consumed","message":"closed"},"delivery":{"state":"unknown","reasonCode":"result_not_recorded"}}"#),
            (502, #"{"error":{"code":"delivery_failed","message":"no confirmation"},"delivery":{"state":"unknown","reasonCode":"upstream_unconfirmed"}}"#),
            (200, #"{"ok":true,"delivery":{"state":"never_seen_state"}}"#)
        ] {
            desk.reset()
            desk.answer(send: .json(code, body))
            let phone = try await openPhone()
            phone.approve()
            guard case .unknown = try await phone.settle() else { return XCTFail(body) }
            XCTAssertEqual(try phone.status().notice.title, "보냈는지 확인하지 못했어요")
            try assertNoButtons(phone, body)
            phone.approve()
            phone.store.send(.checkSend(approvalId: "send-1"))
            try await phone.open()
            XCTAssertEqual(desk.sendBodies.count, 1, body)
        }
    }

    func testAFailureShowsTheReasonAndOpensANewCardOnlyWhenTheServerMadeOne() async throws {
        let withCard = try await answer(
            502,
            #"{"error":{"code":"delivery_failed","message":"slack API error: channel_not_found"},"delivery":{"state":"not_sent","reasonCode":"channel_not_found","retryApprovalId":"send-2"}}"#
        )
        XCTAssertEqual(withCard, .notSent(reason: "slack API error: channel_not_found", retryApprovalId: "send-2"))
        let withoutCard = try await answer(
            502, #"{"error":{"code":"upstream_disconnected","message":"container was not published"},"delivery":{"state":"not_sent"}}"#
        )
        XCTAssertEqual(withoutCard, .notSent(reason: "container was not published"))

        let approval = OutboundSendFixture.approval
        let retry = OutboundSendStatus(approval: approval, card: OutboundSendCard(approval: approval, phase: .settled(withCard)))
        XCTAssertEqual(retry.retryApprovalId, "send-2")
        XCTAssertTrue(retry.notice.detail.hasPrefix("slack API error: channel_not_found\n"))
        XCTAssertFalse(retry.offersSend)
        let noRetry = OutboundSendStatus(approval: approval, card: OutboundSendCard(approval: approval, phase: .settled(withoutCard)))
        XCTAssertNil(noRetry.retryApprovalId)
        XCTAssertEqual(noRetry.notice.detail, "container was not published")
    }

    func testAskingAgainShowsTheFirstResultInsteadOfAClosedApproval() async throws {
        let closed = #""error":{"code":"approval_already_consumed","message":"Outbound send approval has already been executed or closed"}"#
        let sent = try await answer(409, #"{\#(closed),"delivery":{"state":"sent","deliveredAt":"2026-12-23T03:40:12.120Z"}}"#)
        XCTAssertEqual(sent, .sent(deliveredAt: "2026-12-23T03:40:12.120Z"))
        let failed = try await answer(
            409,
            #"{\#(closed),"delivery":{"state":"not_sent","reasonCode":"channel_not_found","reason":"slack API error: channel_not_found","retryApprovalId":"send-2"}}"#
        )
        XCTAssertEqual(failed, .notSent(reason: "slack API error: channel_not_found", retryApprovalId: "send-2"))
        let lost = try await answer(
            409,
            #"{\#(closed),"delivery":{"state":"unknown","reasonCode":"result_not_recorded","reason":"Sending started, but its result was never recorded"}}"#
        )
        XCTAssertEqual(lost, .unknown(reason: "보내기를 시작했지만 결과가 기록되지 않았습니다."))
        let codeOnly = try await answer(409, #"{\#(closed),"delivery":{"state":"not_sent","reasonCode":"gate_closed_before_dispatch"}}"#)
        XCTAssertEqual(codeOnly, .notSent(reason: "보내기 직전에 보낼 수 없게 되어 보내지 않았습니다."))

        desk.reset()
        desk.answer(send: .json(409, #"{\#(closed)}"#))
        let phone = try await openPhone()
        phone.approve()
        let neverStarted = try await phone.settle()
        XCTAssertEqual(neverStarted, .notSent(reason: "이미 끝났거나 거절된 요청이라 보내기를 시작하지 않았습니다."))
        XCTAssertEqual(try phone.status().notice.title, "메시지를 보내지 못했어요")
        try assertNoButtons(phone)
    }

    func testAnEmergencyStopRightAfterTheStartIsNotSentAndHasNoButton() async throws {
        let reason = "전체 봇 멈춤이 켜져 있어 보내지 않았습니다."
        desk.answer(send: .json(
            409,
            #"{"error":{"code":"estop_active","message":"Emergency stop is active"},"delivery":{"state":"not_sent","reasonCode":"gate_closed_before_dispatch"}}"#
        ))
        let phone = try await openPhone()
        phone.approve()
        let stopped = try await phone.settle()
        XCTAssertEqual(stopped, .notSent(reason: reason))
        XCTAssertEqual(try phone.status().notice.detail, reason)
        try assertNoButtons(phone)

        let neverStarted = try await answer(409, #"{"error":{"code":"estop_active","message":"Emergency stop is active"}}"#)
        XCTAssertEqual(neverStarted, .refused(reason: reason))
    }

    func testAMessengerThatDoesNotConfirmIsUnknown() async throws {
        let result = try await answer(
            502,
            #"{"error":{"code":"delivery_failed","message":"telegram did not confirm the message"},"delivery":{"state":"unknown","reasonCode":"upstream_unconfirmed","reason":"telegram did not confirm the message"}}"#
        )
        XCTAssertEqual(result, .unknown(reason: "telegram did not confirm the message"))
    }

    func testAnswersWithoutADeliveryAreReadFromTheCode() async throws {
        for (code, status) in [("delivery_failed", 502), ("upstream_timeout", 502), ("internal_error", 500)] {
            let result = try await answer(status, #"{"error":{"code":"\#(code)","message":"m"}}"#)
            XCTAssertEqual(result, .unanswered, code)
        }
        let gateway = try await answer(502, "")
        XCTAssertEqual(gateway, .unanswered)
        for code in ["upstream_resolve_failed", "ssrf_blocked", "egress_denied"] {
            guard case .notSent(_, nil) = try await answer(502, #"{"error":{"code":"\#(code)","message":"m"}}"#) else { return XCTFail(code) }
        }
        for body in ["{}", "not json"] {
            guard case .unknown = try await answer(200, body) else { return XCTFail(body) }
        }
        let neverSeen = try await answer(409, #"{"error":{"code":"never_seen_code","message":"The room is closed"}}"#)
        XCTAssertEqual(neverSeen, .refused(reason: "처리하지 못했습니다 (never_seen_code)."))
        let stopped = try await answer(409, #"{"error":{"code":"bot_not_active","message":"Bot is not active"}}"#)
        XCTAssertEqual(stopped, .refused(reason: "봇이 멈춰 있어 보내지 않았습니다."))
        let html = try await answer(404, "<html>")
        XCTAssertEqual(html, .refused(reason: "서버가 까닭을 알려 주지 않았어요 (HTTP 404)"))
    }

    func testAnotherProjectsBotIsNotFound() async throws {
        let missing = try await answer(404, #"{"error":{"code":"approval_not_found","message":"Outbound send approval not found"}}"#)
        XCTAssertEqual(missing, .refused(reason: "승인 요청을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요."))
    }

    func testTodaysServerKeepsTheApprovalAndSaysWhyNothingWasSent() async throws {
        desk.answer(send: .json(403, #"{"error":{"code":"forbidden","message":"This endpoint is not permitted for this mobile session."}}"#))
        let phone = try await openPhone()
        phone.approve()
        let result = try await phone.settle()
        XCTAssertEqual(result, .refused(reason: "이 기기의 권한으로는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요."))
        try await phone.wait { phone.store.state.approvals.map(\.awaitingSend) == [true] }
        let status = try phone.status()
        XCTAssertEqual(status.notice.title, "승인했지만 보내지 않았어요")
        XCTAssertTrue(status.offersSend)

        desk.answer(send: SendDesk.sent)
        phone.approve()
        guard case .sent = try await phone.settle() else { return XCTFail("\(String(describing: phone.card))") }
        XCTAssertEqual(desk.paths, [issue, dispatch, send, send])
    }

    func testARefusedCardThatLeftTheListStillSendsOnceMore() async throws {
        desk.reset(status: "approved")
        desk.answer(send: .json(403, #"{"error":{"code":"forbidden","message":"no"}}"#), SendDesk.sent)
        let phone = try await openPhone()
        phone.approve()
        guard case .refused = try await phone.settle() else { return XCTFail("\(String(describing: phone.card))") }
        desk.forget()
        try await phone.open()
        XCTAssertTrue(phone.store.state.approvals.isEmpty)
        XCTAssertTrue(try phone.status().offersSend)

        phone.approve()
        phone.approve()
        guard case .sent = try await phone.settle() else { return XCTFail("\(String(describing: phone.card))") }
        XCTAssertEqual(desk.sendBodies, [SendDesk.sendBody, SendDesk.sendBody])
        try assertNoButtons(phone)
    }

    func testAnExpiredApprovalAsksForANewRequestInsteadOfAButton() async throws {
        let expired = try await answer(409, #"{"error":{"code":"approval_expired","message":"Outbound send approval has expired"}}"#)
        XCTAssertEqual(expired, .notSent(reason: "유효 시간이 지나 보내지 않았습니다. 새 요청이 필요해요."))

        desk.reset(status: "approved")
        desk.answer(send: .json(409, #"{"error":{"code":"approval_expired","message":"expired"}}"#))
        let phone = try await openPhone()
        phone.approve()
        _ = try await phone.settle()
        try assertNoButtons(phone)
        phone.approve()
        phone.store.send(.checkSend(approvalId: "send-1"))
        XCTAssertEqual(desk.sendBodies.count, 1)
    }

    func testKnownReasonCodesAreShownInKoreanAndUnknownOnesKeepTheServerSentence() async throws {
        let closed = #""error":{"code":"approval_already_consumed","message":"closed"}"#
        let wasClosed = try await answer(
            409,
            #"{\#(closed),"delivery":{"state":"not_sent","reasonCode":"approval_closed","reason":"The approval was closed before the message was sent"}}"#
        )
        XCTAssertEqual(wasClosed, .notSent(reason: "이미 끝났거나 거절된 요청이라 보내기를 시작하지 않았습니다."))
        let unknownCode = try await answer(
            502, #"{"error":{"code":"delivery_failed","message":"slack said no"},"delivery":{"state":"not_sent","reasonCode":"never_seen"}}"#
        )
        XCTAssertEqual(unknownCode, .notSent(reason: "slack said no"))
    }

    func testAConnectionSwitchCancelsTheSendThroughTheAppsOwnWiring() async throws {
        desk.reset(status: "approved")
        let held = HeldSendRepository()
        let phone = try await SendPhone(sending: held)
        try await phone.open()
        phone.approve()
        try await phone.wait { held.isStarted }
        phone.access.invalidate()
        try await phone.wait { held.isCancelled }
        XCTAssertEqual(phone.card?.phase, .sending)
    }

    func testAViewOnlyPhoneIsRefusedBeforeAnyRequest() async throws {
        desk.reset(status: "approved")
        let phone = try await openPhone(scope: .readonly)
        phone.approve()
        let result = try await phone.settle()
        XCTAssertEqual(result, .refused(reason: "보기 전용으로 연결된 기기에서는 메시지를 보낼 수 없습니다."))
        XCTAssertTrue(desk.calls.isEmpty)
        XCTAssertFalse(MobileBotActionGate.canApproveOutboundSend(scope: .readonly, estopActive: false, hostMode: nil))
    }

    func testSwitchingComputersStopsTheSendAndClearsTheCard() async throws {
        desk.reset(status: "approved")
        let phone = try await openPhone()
        let approval = try XCTUnwrap(phone.store.state.approvals.first)
        let other = RemoteHostProfile(id: "https://other.tail.ts.net", label: "Other", baseURL: try XCTUnwrap(URL(string: "https://other.tail.ts.net")))
        try await phone.profiles.saveProfile(other, bearerToken: "synthetic-other")
        _ = try await phone.profiles.selectProfile(id: other.id)
        let result = try await phone.sender.send(approval, host: phone.host)
        try await phone.profiles.deleteProfile(id: other.id)
        XCTAssertEqual(result, .refused(reason: "연결한 컴퓨터가 바뀌어 보내지 않았어요."))
        XCTAssertTrue(desk.calls.isEmpty)

        var state = phone.store.state
        state.outboundSends["send-1"] = OutboundSendCard(approval: approval, phase: .sending, attempt: 1)
        let next = InboxReducer().reduce(state: state, intent: .resetForConnectionChange).state
        XCTAssertTrue(next.outboundSends.isEmpty)
        let late = InboxReducer().reduce(
            state: next, intent: .sendSettled(approvalId: "send-1", result: .sent(), connection: state.connectionGeneration, attempt: 1)
        )
        XCTAssertTrue(late.state.outboundSends.isEmpty)
        XCTAssertTrue(late.effects.isEmpty)
    }

    func testDenyingAMessageStillOnlyDenies() async throws {
        let phone = try await openPhone()
        desk.answer(issue: .json(201, #"{"ticket":{"ticketId":"tkt-1","action":"deny"}}"#))
        phone.store.send(.decide(approvalId: "send-1", decision: .deny))
        try await phone.wait { phone.store.state.settledMessage(for: "send-1") != nil }
        XCTAssertNil(phone.card)
        XCTAssertEqual(desk.paths, [issue, dispatch])
    }

    func testAnApprovalWithoutAMessageStillEndsAtTheApproval() async throws {
        desk.reset(preview: "null")
        let phone = try await openPhone()
        phone.approve()
        try await phone.wait { phone.store.state.settledMessage(for: "send-1") != nil }
        XCTAssertNil(phone.card)
        XCTAssertEqual(desk.paths, [issue, dispatch])
    }

    func testAMessengerIdIsKeptInsideOnePathSegment() async throws {
        desk.reset(status: "approved", preview: SendDesk.preview.replacingOccurrences(of: "team-chat", with: "new room/1"))
        desk.answer(send: SendDesk.sent)
        let phone = try await openPhone()
        phone.approve()
        guard case .sent = try await phone.settle() else { return XCTFail("\(String(describing: phone.card))") }
        XCTAssertEqual(desk.paths, ["/api/connectors/new%20room%2F1/send-execute"])
    }

    func testBrokenListsNeverLoseTheReader() {
        for body in ["", "[]", "{", #"{"cards""#, #"{"cards":[{"approvalId":"a","sendPreview":{"#, #"{"cards":[1,"x",null],"approvals":{}}"#, #"{"cards":[}]"#, #"{"cards":[{"approvalId":"a\"#, #"{"a\"#] {
            XCTAssertTrue(OutboundSendPreviewWire.previews(in: Data(body.utf8)).isEmpty, body)
        }
        let found = OutboundSendPreviewWire.previews(in: Data(#"{"x":[{"sendPreview":{"a":1}}],"cards":[{"sendPreview":{"n": 1.0},"approvalId":"a\u0031"}]}"#.utf8))
        XCTAssertEqual(found, ["a1": #"{"n": 1.0}"#])
    }

    func testEveryStateFitsANarrowPhone() {
        let approval = OutboundSendFixture.approval
        let phases: [OutboundSendPhase] = [
            .sending, .settled(.sent()), .settled(.notSent(reason: String(repeating: "긴 까닭 ", count: 40), retryApprovalId: "send-2")),
            .settled(.unknown()), .settled(.unanswered), .settled(.refused(reason: "까닭"))
        ]
        for phase in phases {
            let status = OutboundSendStatus(approval: approval, card: OutboundSendCard(approval: approval, phase: phase))
            XCTAssertFalse(status.notice.title.isEmpty)
            #if canImport(AppKit)
            let view = OutboundSendStatusView(status: status, canAct: true, canCheck: true, onSend: {}, onCheck: {}, onOpenApproval: { _ in })
            let host = NSHostingView(rootView: view.frame(width: 320))
            host.layoutSubtreeIfNeeded()
            XCTAssertGreaterThan(host.fittingSize.height, 0)
            XCTAssertLessThanOrEqual(host.fittingSize.width, 320)
            #endif
        }
        #if canImport(AppKit)
        if let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_OUTBOUND_SEND_DIR"], !outputDir.isEmpty {
            try? FileManager.default.createDirectory(atPath: outputDir, withIntermediateDirectories: true)
            let awaitingApproval = ApprovalRequest(
                id: approval.id, botId: approval.botId, botName: approval.botName, runId: approval.runId,
                actionId: approval.actionId, actionClass: approval.actionClass, title: approval.title,
                authorityTool: approval.authorityTool, authorityTarget: approval.authorityTarget,
                payloadSha256: approval.payloadSha256, botExplanation: approval.botExplanation,
                reversible: approval.reversible, tainted: approval.tainted, policyEpoch: approval.policyEpoch,
                createdAt: Date().addingTimeInterval(-120), expiresAt: Date().addingTimeInterval(600),
                sendPreview: approval.sendPreview, awaitingSend: true
            )
            let sampleStates: [(String, ApprovalRequest, OutboundSendPhase?)] = [
                ("confirming", awaitingApproval, .confirming(ApprovalRefusal(code: "approval_not_pending", message: "pending"))),
                ("awaiting", awaitingApproval, nil),
                ("refused", awaitingApproval, .settled(.refused(reason: "전체 봇 멈춤이 켜져 있어 보내지 않았습니다.")))
            ]
            for (name, scheme, width) in [
                ("outbound-send-detail-light-320.png", ColorScheme.light, CGFloat(320)),
                ("outbound-send-detail-dark-320.png", ColorScheme.dark, CGFloat(320)),
                ("outbound-send-detail-light-375.png", ColorScheme.light, CGFloat(375)),
                ("outbound-send-detail-dark-375.png", ColorScheme.dark, CGFloat(375))
            ] {
                let palette = AgentFlowPalette.resolved(for: scheme)
                let views: [(ApprovalRequest, InboxState, InboxStore)] = sampleStates.map { _, req, phase in
                    var inboxState = InboxState(approvals: [req])
                    if let phase {
                        inboxState.outboundSends = [req.id: OutboundSendCard(approval: req, phase: phase)]
                    }
                    let store = InboxStore(initialState: inboxState, reducer: InboxReducer()) { _, _ in }
                    return (req, inboxState, store)
                }
                let stack = VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                    ForEach(Array(views.enumerated()), id: \.offset) { _, item in
                        let (req, inboxState, store) = item
                        ApprovalDetailView(approvalId: req.id, inbox: store, sessionScope: .standard)
                            .content(req, state: inboxState, palette: palette)
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(width: width)
                .fixedSize(horizontal: false, vertical: true)
                .background(palette.bg)
                .environment(\.colorScheme, scheme)

                let renderer = ImageRenderer(content: stack)
                renderer.proposedSize = ProposedViewSize(width: width, height: nil)
                renderer.scale = 2
                if let cgImage = renderer.cgImage,
                   let png = NSBitmapImageRep(cgImage: cgImage).representation(using: .png, properties: [:]) {
                    try? png.write(to: URL(fileURLWithPath: "\(outputDir)/\(name)"))
                }
            }
        }
        #endif
    }

    func testConnectionResetCarriesAttemptAndIgnoresStaleSettledResult() {
        let reducer = InboxReducer()
        let approval = OutboundSendFixture.approval
        var initial = InboxState(approvals: [approval])
        initial.outboundSendAttempt = 3
        let approving = reducer.reduce(state: initial, intent: .decide(approvalId: approval.id, decision: .approve))
        let sending = reducer.reduce(
            state: approving.state,
            intent: .decisionSubmitted(
                ApprovalOutcome(approvalId: approval.id, decision: .approve, acceptedByServer: true, message: "승인됨"),
                key: ApprovalDraftKey(approval: approval),
                connection: 0,
                attempt: 1
            )
        )
        XCTAssertEqual(sending.state.outboundSendAttempt, 4)
        let reset = reducer.reduce(state: sending.state, intent: .resetForConnectionChange)
        XCTAssertEqual(reset.state.connectionGeneration, 1)
        XCTAssertEqual(reset.state.outboundSendAttempt, 4)
        let reloaded = reducer.reduce(state: reset.state, intent: .loaded([approval], generation: reset.state.loadGeneration))
        let stale = reducer.reduce(
            state: reloaded.state,
            intent: .sendSettled(approvalId: approval.id, result: .sent(), connection: 0, attempt: 4)
        )
        XCTAssertEqual(stale.state, reloaded.state)
        XCTAssertNil(stale.state.outboundSends[approval.id]?.result)
    }
}

enum OutboundSendFixture {
    static let approval = ApprovalRequest(
        id: "send-1", botId: "bot-1", botName: "알림 봇", runId: "run-1", actionId: "connector.send", actionClass: .send,
        title: "메시지 보내기", authorityTool: "connector.send", authorityTarget: "C_TEAM", payloadSha256: SendDesk.sha,
        botExplanation: "", reversible: true, tainted: false, policyEpoch: 3, createdAt: Date(timeIntervalSince1970: 0),
        expiresAt: Date(timeIntervalSince1970: 4_000_000_000),
        sendPreview: OutboundSendPreview(
            connectorId: "team-chat", kind: "acme_chat", accountLabel: "회사 계정", recipientsOrTarget: ["C_TEAM"],
            bodyPreview: "배포가 끝났어요", payloadSha256: SendDesk.sha, wireJson: SendDesk.preview
        )
    )
}
