import AgentFlowDomain
import CryptoKit
import Foundation
import LocalAuthentication
@preconcurrency import Security

/// The device's biometric key: ECDSA P-256 in the Secure Enclave, usable only after a strong
/// biometric of the currently enrolled set. The private key cannot be read out; the server gets
/// only the public key (base64 SPKI) and signatures.
public final class SecureEnclaveBiometricSigner: BiometricSigner, Sendable {
    private let tag = Data("app.agentflow.biometric-key.v1".utf8)

    public init() {}

    public static var isHardwareSecureEnclaveAvailable: Bool {
        #if targetEnvironment(simulator)
        return false
        #else
        return SecureEnclave.isAvailable
        #endif
    }

    public var isHardwareSecureEnclaveAvailable: Bool {
        Self.isHardwareSecureEnclaveAvailable
    }

    public func existingPublicKey() -> String? {
        guard let key = loadPrivateKey(context: nil) else { return nil }
        return try? Self.spkiBase64(of: key)
    }

    public func createKeyIfNeeded() throws -> String {
        #if targetEnvironment(simulator)
        throw DomainError.biometricFailed("시뮬레이터에서는 보안 칩을 사용할 수 없습니다. 생체 인증 없이 연결을 완료할 수 있습니다.")
        #else
        if let existing = existingPublicKey() { return existing }
        var error: Unmanaged<CFError>?
        guard let access = SecAccessControlCreateWithFlags(
            nil,
            kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly,
            [.privateKeyUsage, .biometryCurrentSet],
            &error
        ) else {
            throw DomainError.biometricFailed("생체 인증 키 정책을 만들지 못했습니다.")
        }
        let attributes: [String: Any] = [
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrKeySizeInBits as String: 256,
            kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
            kSecPrivateKeyAttrs as String: [
                kSecAttrIsPermanent as String: true,
                kSecAttrApplicationTag as String: tag,
                kSecAttrAccessControl as String: access
            ] as [String: Any]
        ]
        guard let key = SecKeyCreateRandomKey(attributes as CFDictionary, &error) else {
            throw DomainError.biometricFailed("이 기기에서는 생체 인증 키를 만들 수 없습니다. 보안 칩과 Face ID가 필요합니다.")
        }
        return try Self.spkiBase64(of: key)
        #endif
    }

    public func sign(payload: String, reason: String) async -> Result<String, DomainError> {
        let context = LAContext()
        context.localizedReason = reason
        guard let key = loadPrivateKey(context: context) else {
            return .failure(.biometricFailed("생체 인증 키가 없거나 생체 정보가 바뀌어 무효가 됐습니다. 데스크톱에서 기기를 다시 연결하세요."))
        }
        let message = Data(payload.utf8)
        return await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                var error: Unmanaged<CFError>?
                // This call shows the biometric prompt and blocks until the user answers.
                guard let signature = SecKeyCreateSignature(key, .ecdsaSignatureMessageX962SHA256, message as CFData, &error) as Data? else {
                    let detail = (error?.takeRetainedValue() as Error?)?.localizedDescription ?? "서명이 취소됐습니다."
                    continuation.resume(returning: .failure(.biometricFailed(detail)))
                    return
                }
                continuation.resume(returning: .success(signature.base64EncodedString()))
            }
        }
    }

    private func loadPrivateKey(context: LAContext?) -> SecKey? {
        var query: [String: Any] = [
            kSecClass as String: kSecClassKey,
            kSecAttrApplicationTag as String: tag,
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecReturnRef as String: true
        ]
        if let context { query[kSecUseAuthenticationContext as String] = context }
        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess, let item else { return nil }
        return (item as! SecKey)
    }

    private static func spkiBase64(of privateKey: SecKey) throws -> String {
        guard let publicKey = SecKeyCopyPublicKey(privateKey),
              let raw = SecKeyCopyExternalRepresentation(publicKey, nil) as Data?,
              let spki = P256SPKI.encode(x963: raw) else {
            throw DomainError.biometricFailed("공개키를 읽지 못했습니다.")
        }
        return spki.base64EncodedString()
    }
}
