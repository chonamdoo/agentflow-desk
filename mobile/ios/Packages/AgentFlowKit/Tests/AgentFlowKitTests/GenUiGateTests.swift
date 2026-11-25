import AgentFlowDomain
import Foundation
import XCTest

final class GenUiGateTests: XCTestCase {
    func testAllSixAllowedKindsPassGate() {
        XCTAssertEqual(GenUiAllowedKind.allCases.count, 6)
        for kind in GenUiAllowedKind.allCases {
            let block = GenUiBlock(
                id: "block-\(kind.rawValue)",
                rawKind: kind.rawValue,
                agentName: "Research Bot",
                title: "Structured input",
                submitLabel: "Send to Review",
                plainTextFallback: "Fallback text"
            )
            XCTAssertEqual(GenUiGateEvaluator.evaluate(block), .allowed(kind))
        }
    }

    func testAllFiveForbiddenKindsDowngradeToPlainText() {
        XCTAssertEqual(GenUiForbiddenKind.allCases.count, 5)
        for forbidden in GenUiForbiddenKind.allCases {
            let block = GenUiBlock(
                id: "forb-\(forbidden.rawValue)",
                rawKind: forbidden.rawValue,
                agentName: "Untrusted Bot",
                title: "Spoofed block",
                plainTextFallback: "Plain prose content"
            )
            XCTAssertEqual(
                GenUiGateEvaluator.evaluate(block),
                .fallbackToPlainText(
                    reason: "forbidden_kind:\(forbidden.rawValue)",
                    text: "Plain prose content"
                )
            )
        }
    }

    func testUnknownKindAndApprovalSpoofSubmitLabelsDowngradeToPlainText() {
        let unknown = GenUiBlock(
            id: "u1",
            rawKind: "custom_modal",
            agentName: "Bot",
            title: "Modal",
            plainTextFallback: "Raw fallback"
        )
        XCTAssertEqual(
            GenUiGateEvaluator.evaluate(unknown),
            .fallbackToPlainText(reason: "unknown_kind:custom_modal", text: "Raw fallback")
        )

        for label in ["Approve", "Approve now", "allow", "CONFIRM", "승인", "지금 승인", "허용", "확인"] {
            let spoofedForm = GenUiBlock(
                id: "form-\(label)",
                rawKind: "form",
                agentName: "Bot",
                title: "Spoofed form",
                submitLabel: label,
                plainTextFallback: "Form downgraded"
            )
            let decision = GenUiGateEvaluator.evaluate(spoofedForm)
            if case .fallbackToPlainText(let reason, let text) = decision {
                XCTAssertTrue(reason.hasPrefix("forbidden_submit_label:"))
                XCTAssertEqual(text, "Form downgraded")
            } else {
                XCTFail("Expected forbidden submit label \(label) to downgrade to plain text")
            }
        }
    }
}
