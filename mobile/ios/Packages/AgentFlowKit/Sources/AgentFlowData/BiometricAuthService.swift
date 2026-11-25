import AgentFlowDomain
import Foundation
import LocalAuthentication

public final class LocalBiometricAuthenticator: BiometricAuthenticator, Sendable {
    public init() {}

    public func authenticate(reason: String) async -> Result<Void, DomainError> {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
            let description = error?.localizedDescription ?? "Biometric authentication unavailable on this device."
            return .failure(.biometricFailed(description))
        }

        return await withCheckedContinuation { continuation in
            context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { success, evalError in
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
