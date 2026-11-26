package com.agentflow.mobile.ui

import java.util.concurrent.atomic.AtomicBoolean
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity

object BiometricAuthGate {
    /** True only when a strong biometric (fingerprint, face) is enrolled on this device. */
    fun isStrongAvailable(context: android.content.Context): Boolean =
        BiometricManager.from(context).canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) ==
            BiometricManager.BIOMETRIC_SUCCESS

    fun authenticate(
        activity: FragmentActivity,
        title: String,
        subtitle: String,
        onResult: (Boolean) -> Unit,
    ) {
        // Money, irreversible delete, halt release and Diff open require a biometric: a PIN or pattern never counts.
        val authenticators = BiometricManager.Authenticators.BIOMETRIC_STRONG
        if (!isStrongAvailable(activity)) {
            onResult(false)
            return
        }
        val settled = AtomicBoolean(false)
        val deliver: (Boolean) -> Unit = { verified ->
            if (settled.compareAndSet(false, true)) {
                onResult(verified)
            }
        }
        val executor = ContextCompat.getMainExecutor(activity)
        val prompt = BiometricPrompt(
            activity,
            executor,
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    deliver(true)
                }

                override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                    deliver(false)
                }

                override fun onAuthenticationFailed() = Unit
            },
        )
        val info = BiometricPrompt.PromptInfo.Builder()
            .setTitle(title)
            .setSubtitle(subtitle)
            .setAllowedAuthenticators(authenticators)
            .setNegativeButtonText("취소")
            .build()
        prompt.authenticate(info)
    }
}
