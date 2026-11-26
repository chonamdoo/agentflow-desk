import AgentFlowDomain
import Foundation
import LocalAuthentication

public final class LocalBiometricAuthenticator: BiometricAuthenticator, Sendable {
    public init() {}

    public func authenticate(reason: String) async -> Result<Void, DomainError> {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error) else {
            let description = error?.localizedDescription ?? "이 기기에서는 Face ID를 쓸 수 없습니다."
            return .failure(.biometricFailed(description))
        }

        return await withCheckedContinuation { continuation in
            context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: reason) { success, evalError in
                if success {
                    continuation.resume(returning: .success(()))
                } else {
                    let message = evalError?.localizedDescription ?? "Biometric verification was cancelled."
                    continuation.resume(returning: .failure(.biometricFailed(message)))
                }
            }
        }
    }
}
