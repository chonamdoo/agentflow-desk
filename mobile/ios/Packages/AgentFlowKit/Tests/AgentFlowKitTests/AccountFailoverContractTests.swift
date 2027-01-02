@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

final class AccountFailoverContractTests: XCTestCase {
    private func fixtureURL(_ name: String) throws -> URL {
        let repoRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let fileURL = repoRoot.appendingPathComponent("design/fixtures/provider-login/v1/\(name)")
        if FileManager.default.fileExists(atPath: fileURL.path) {
            return fileURL
        }
        throw NSError(
            domain: "AccountFailoverContractTests",
            code: 404,
            userInfo: [NSLocalizedDescriptionKey: "Fixture not found: \(name)"]
        )
    }

    func testD20CapabilitiesFixturesAndFailClosedDefaults() throws {
        let emptyDecoded = try JSONDecoder().decode(ProviderAccountCapabilities.self, from: Data("{}".utf8))
        XCTAssertEqual(emptyDecoded, .allDisabled)
        XCTAssertFalse(emptyDecoded.supportsMultiAccount)
        XCTAssertFalse(emptyDecoded.supportsConcurrentMultiAccount)
        XCTAssertFalse(emptyDecoded.supportsIndividualLogout)

        struct ProfileFixture: Decodable {
            struct SampleAccount: Decodable {
                let accountId: String
                let isolationStatus: String
                let verificationState: String
            }
            struct Profile: Decodable {
                let name: String
                let providerId: String
                let expectedMultiAccountUnlocked: Bool
                let capabilities: ProviderAccountCapabilities
                let sampleAccounts: [SampleAccount]
            }
            let schema: Int
            let profiles: [Profile]
        }

        let data = try Data(contentsOf: fixtureURL("05-capabilities-n-account.json"))
        let fixture = try JSONDecoder().decode(ProfileFixture.self, from: data)
        XCTAssertEqual(fixture.schema, 1)
        XCTAssertEqual(fixture.profiles.count, 4)

        for profile in fixture.profiles {
            XCTAssertEqual(
                profile.capabilities.supportsMultiAccount,
                profile.expectedMultiAccountUnlocked,
                profile.name
            )
            let provider = ProviderId(profile.providerId)
            let accounts = profile.sampleAccounts.enumerated().map { idx, acct in
                ProviderAccountItem(
                    id: acct.accountId,
                    provider: provider,
                    label: acct.accountId,
                    authMode: "subscription_cli",
                    enabled: true,
                    priority: idx,
                    defaultDisplayNumber: idx + 1,
                    verificationState: acct.verificationState,
                    isolationStatus: acct.isolationStatus,
                    providerName: profile.providerId
                )
            }
            let slices = AccountFailoverProjection.buildSlices(
                snapshot: AccountFailoverSnapshot(
                    accounts: accounts,
                    providerCapabilities: [provider: profile.capabilities],
                    providers: ProviderDirectory([ProviderEntry(id: provider, displayName: profile.providerId)], isReceived: true)
                )
            )
            XCTAssertEqual(slices.count, 1)
            XCTAssertEqual(slices[0].allAccounts.count, profile.sampleAccounts.count)
            XCTAssertTrue(slices[0].hasReportedCapabilities)
            XCTAssertEqual(slices[0].autoSwitchOnLimit, false)
        }

        XCTAssertTrue(AccountFailoverProjection.buildSlices(snapshot: AccountFailoverSnapshot()).isEmpty)
    }

    func testD20AccessControlAndErrorCodesFromFixture() throws {
        struct AccessFixture: Decodable {
            struct CallerEntry: Decodable {
                let caller: String
                let loginCopyCommand: String
                let loginStart: String
                let loginStatus: String
                let loginCancel: String
                let accountManage: String
                let mirrorAuthUrlOrCode: Bool
            }
            struct ForbiddenBody: Decodable {
                struct Err: Decodable {
                    let code: String
                    let message: String
                }
                let error: Err
            }
            struct ForbiddenResponse: Decodable {
                let status: Int
                let body: ForbiddenBody
            }
            struct ErrorEntry: Decodable {
                let status: Int
                let code: String
            }
            let callerMatrix: [CallerEntry]
            let mobileLoginForbiddenResponse: ForbiddenResponse
            let accountErrorCodes: [ErrorEntry]
        }

        let data = try Data(contentsOf: fixtureURL("04-access-control-errors.json"))
        let fixture = try JSONDecoder().decode(AccessFixture.self, from: data)

        let forbiddenMsg = ProviderAccountErrorClassifier.messageKo(
            statusCode: fixture.mobileLoginForbiddenResponse.status,
            code: fixture.mobileLoginForbiddenResponse.body.error.code
        )
        XCTAssertNotNil(forbiddenMsg)

        XCTAssertEqual(fixture.accountErrorCodes.count, 13)
        for entry in fixture.accountErrorCodes {
            XCTAssertNotNil(
                ProviderAccountErrorClassifier.messageKo(statusCode: nil, code: entry.code),
                "Unmapped error code: \(entry.code)"
            )
            let sentinel = "raw-fallback-\(entry.code)"
            let mapped = DomainError.serverRefused(code: entry.code, message: sentinel).userFacingMessageKo
            XCTAssertNotEqual(mapped, sentinel, "Unmapped error code: \(entry.code)")
            XCTAssertFalse(mapped.isEmpty, entry.code)
        }
    }

    func testD20MobileDtosDecodeCleanlyWithoutHostSecretsOrCodes() throws {
        let legacyData = try Data(contentsOf: fixtureURL("01-legacy-copy-command.json"))
        let legacyObj = try XCTUnwrap(try JSONSerialization.jsonObject(with: legacyData) as? [String: Any])
        let cases = try XCTUnwrap(legacyObj["cases"] as? [[String: Any]])
        let firstResp = try XCTUnwrap(cases.first?["response"] as? [String: Any])
        let respBytes = try JSONSerialization.data(withJSONObject: firstResp)
        let detail = try JSONDecoder().decode(ProviderAccountDetailDTO.self, from: respBytes)
        XCTAssertNil(detail.capabilities)

        let statesData = try Data(contentsOf: fixtureURL("03-login-session-states.json"))
        let statesObj = try XCTUnwrap(try JSONSerialization.jsonObject(with: statesData) as? [String: Any])
        let states = try XCTUnwrap(statesObj["states"] as? [[String: Any]])
        let deviceCase = try XCTUnwrap(states.first { ($0["name"] as? String) == "awaiting_user_device_code" })
        let deviceResp = try XCTUnwrap(deviceCase["response"] as? [String: Any])
        let deviceBytes = try JSONSerialization.data(withJSONObject: deviceResp)
        let statusDto = try JSONDecoder().decode(ProviderAccountStatusDTO.self, from: deviceBytes)
        XCTAssertEqual(statusDto.accountId, "acc-03")
        XCTAssertEqual(statusDto.verificationState, "needs_login")
    }
}
