import XCTest
@testable import AgentFlowComputerUseCore

final class BackgroundButtonTests: XCTestCase {
    private let fields: [String: JSONValue] = [
        "bundleId": .string("com.example.Board"),
        "windowId": .int(84),
        "backgroundButton": .string("새로고침")
    ]

    func testButtonRequiresUnambiguousExactMatchInWholeWindow() throws {
        let request = try BackgroundButton(.object(fields))
        let labels = ["", "새로고침", "새로고침 취소", "새로고침"]
        func select(_ children: [Int], limit: Int = 4) throws -> Int {
            try request.uniqueMatch(in: 0, limit: limit) { index in
                (labels[index], index == 0 ? children : [])
            }
        }
        XCTAssertEqual(try select([1, 2]), 1)
        XCTAssertThrowsError(try select([1, 2, 3]))
        XCTAssertThrowsError(try select([2]))
        XCTAssertThrowsError(try select([1, 2], limit: 2))
        XCTAssertThrowsError(try select([0]))
    }

    func testPartialObservationCannotProveUniqueness() throws {
        let request = try BackgroundButton(.object(fields))
        XCTAssertThrowsError(try request.uniqueMatch(in: 0, limit: 4) { node in
            if node == 1 { throw HelperError(code: .outOfScope, message: "Window changed") }
            return node == 0 ? (nil, [1, 2]) : (request.title, [])
        })
    }

    func testRequiresKnownForegroundAndInactiveTarget() throws {
        for pid: pid_t? in [nil, 0, 12] {
            XCTAssertThrowsError(try BackgroundButton.requireBackground(target: 12, active: false, foreground: pid))
        }
        XCTAssertThrowsError(try BackgroundButton.requireBackground(target: 12, active: true, foreground: 34))
        XCTAssertEqual(try BackgroundButton.requireBackground(target: 12, active: false, foreground: 34), 34)
    }

    func testInvalidWindowAndTitleAreRejected() {
        for value in [JSONValue.null, .int(0), .double(2.5), .double(1e30), .string("84")] {
            var input = fields
            input["windowId"] = value
            XCTAssertThrowsError(try BackgroundButton(.object(input)))
        }
        for title in ["", " ", " Save", "A\nB", "A\u{200B}B", String(repeating: "a", count: 257)] {
            var input = fields
            input["backgroundButton"] = .string(title)
            XCTAssertThrowsError(try BackgroundButton(.object(input)))
        }
    }
}
