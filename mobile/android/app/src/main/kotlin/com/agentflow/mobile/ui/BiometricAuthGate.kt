package com.agentflow.mobile.ui

import android.content.Context
import android.os.Looper
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import com.agentflow.mobile.biometric.BiometricPromptChannel
import com.agentflow.mobile.biometric.BiometricPromptChannelFactory

object BiometricAuthGate {

    fun isStrongAvailable(context: Context): Boolean =
        BiometricManager.from(context).canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) ==
            BiometricManager.BIOMETRIC_SUCCESS

    internal fun createChannelFactory(activity: FragmentActivity): BiometricPromptChannelFactory =
        object : BiometricPromptChannelFactory {
            private val mainExecutor = ContextCompat.getMainExecutor(activity)

            override fun isStrongAvailable(): Boolean = BiometricAuthGate.isStrongAvailable(activity)

            override fun postToMain(action: () -> Unit) {
                mainExecutor.execute(action)
            }

            override fun createChannel(
                onSucceeded: (BiometricPrompt.AuthenticationResult?) -> Unit,
                onError: (Int, CharSequence) -> Unit,
            ): BiometricPromptChannel {
                val prompt = BiometricPrompt(
                    activity,
                    mainExecutor,
                    object : BiometricPrompt.AuthenticationCallback() {
                        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                            onSucceeded(result)
                        }

                        override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                            onError(errorCode, errString)
                        }

                        override fun onAuthenticationFailed() = Unit
                    },
                )
                return object : BiometricPromptChannel {
                    override fun authenticate(
                        title: String,
                        subtitle: String,
                        cryptoObject: BiometricPrompt.CryptoObject?,
                    ) {
                        val info = BiometricPrompt.PromptInfo.Builder()
                            .setTitle(title)
                            .setSubtitle(subtitle)
                            .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
                            .setNegativeButtonText("취소")
                            .build()
                        if (cryptoObject != null) {
                            prompt.authenticate(info, cryptoObject)
                        } else {
                            prompt.authenticate(info)
                        }
                    }

                    override fun cancelAuthentication() {
                        if (Looper.myLooper() == Looper.getMainLooper()) {
                            prompt.cancelAuthentication()
                        } else {
                            postToMain { prompt.cancelAuthentication() }
                        }
                    }
                }
            }
        }
}
