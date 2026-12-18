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
                fields: [GenUiField(id: "topic", label: "Topic", value: "")],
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

    func testA2UiV1CatalogCompositionsJsonPointerAndStrictRejection() {
        XCTAssertEqual(A2UiSpec.version, "1.0")
        XCTAssertTrue(A2UiSpec.allowedCatalogComponents.contains("ProgressBar"))
        let expectedRejected: Set<String> = ["Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"]
        XCTAssertEqual(A2UiSpec.rejectedCatalogComponents, expectedRejected)

        let formSurface = A2UiSurface(
            surfaceId: "s_form",
            root: "root",
            components: [
                A2UiComponentNode(id: "root", component: "Card", child: "col"),
                A2UiComponentNode(id: "col", component: "Column", children: ["t", "name", "btn"]),
                A2UiComponentNode(id: "t", component: "Text", props: ["text": .object(["@path": .string("/title")])]),
                A2UiComponentNode(id: "name", component: "TextField", props: [
                    "label": .string("가게 이름"),
                    "value": .object(["@path": .string("/fields/name")]),
                    "required": .bool(true)
                ]),
                A2UiComponentNode(id: "btn", component: "Button", props: ["label": .string("보내기")])
            ],
            dataModel: [
                "title": .string("가게 정보"),
                "fields": .object(["name": .string("써니 베이커리")])
            ]
        )

        let res = A2UiSurfaceValidator.validate(formSurface, agentName: "Research & Watch")
        if case .valid(let block) = res {
            XCTAssertEqual(block.rawKind, "form")
            XCTAssertEqual(block.fields.first?.value, "써니 베이커리")
            XCTAssertEqual(GenUiGateEvaluator.evaluate(block), .allowed(.form))
        } else {
            XCTFail("Expected valid A2UI v1.0 form surface, got \(res)")
        }

        for rejectedComponent in expectedRejected.sorted() {
            let rejectedSurface = A2UiSurface(
                surfaceId: "bad_\(rejectedComponent.lowercased())",
                root: "root",
                components: [
                    A2UiComponentNode(id: "root", component: rejectedComponent, child: "t"),
                    A2UiComponentNode(id: "t", component: "Text", props: ["text": .string("거부 항목 \(rejectedComponent)")])
                ]
            )
            let rej = A2UiSurfaceValidator.validate(rejectedSurface, agentName: "Untrusted Bot")
            if case .rejected(let code, _, let fallback) = rej {
                XCTAssertEqual(code, "rejected_catalog_component")
                XCTAssertEqual(fallback, "거부 항목 \(rejectedComponent)")
            } else {
                XCTFail("Expected \(rejectedComponent) to be rejected")
            }
        }

        let action = A2UiActionPayload(eventName: "genui.submit")
        XCTAssertEqual(action.resolvedName, "genui.submit")
    }
}
