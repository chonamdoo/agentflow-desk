import AgentFlowDomain
import CryptoKit
import Foundation
import XCTest

final class BiometricKeyEncodingTests: XCTestCase {
    func testSpkiWrapMatchesCryptoKitDerForP256() throws {
        for _ in 0..<5 {
            let key = P256.Signing.PrivateKey().publicKey
            let wrapped = try XCTUnwrap(P256SPKI.encode(x963: key.x963Representation))
            XCTAssertEqual(wrapped, key.derRepresentation)
            XCTAssertEqual(wrapped.count, 91)
        }
    }

    func testSpkiRejectsAnythingButUncompressedP256Points() {
        XCTAssertNil(P256SPKI.encode(x963: Data(repeating: 4, count: 64)))
        XCTAssertNil(P256SPKI.encode(x963: Data([0x02]) + Data(repeating: 1, count: 64)))
    }

    /// The server verifies DER ECDSA over SHA-256 of the exact UTF-8 payload bytes; a signature over
    /// those bytes verifies, and any change to the payload (even a trailing newline) does not.
    func testSignatureCoversExactPayloadBytes() throws {
        let payload = "agentflow-bio-v1\ntbc_abc12345\nticket:tkt-1\n" + String(repeating: "b", count: 64)
        let key = P256.Signing.PrivateKey()
        let signature = try key.signature(for: Data(payload.utf8))
        let publicKey = try P256.Signing.PublicKey(derRepresentation: try XCTUnwrap(P256SPKI.encode(x963: key.publicKey.x963Representation)))
        let der = try P256.Signing.ECDSASignature(derRepresentation: signature.derRepresentation)
        XCTAssertTrue(publicKey.isValidSignature(der, for: Data(payload.utf8)))
        XCTAssertFalse(publicKey.isValidSignature(der, for: Data((payload + "\n").utf8)))
        XCTAssertEqual(payload.utf8.filter { $0 == 0x0a }.count, 3)
    }
}
