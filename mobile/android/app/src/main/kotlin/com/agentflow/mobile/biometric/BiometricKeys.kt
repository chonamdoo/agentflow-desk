package com.agentflow.mobile.biometric

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import com.agentflow.mobile.core.model.BiometricSigning
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import javax.inject.Inject
import javax.inject.Singleton

/**
 * ECDSA P-256 key in AndroidKeyStore. The OS releases it for signing only after a strong biometric
 * (BiometricPrompt with a CryptoObject), and drops it when a fingerprint is enrolled afterwards.
 */
@Singleton
class AndroidBiometricKeys @Inject constructor() : BiometricKeyProvider {

    private fun keyStore(): KeyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }

    override fun publicKeyBase64(): String? = runCatching {
        val store = keyStore()
        val certificate = store.getCertificate(ALIAS) ?: run {
            generate()
            store.getCertificate(ALIAS)
        }
        BiometricSigning.encodePublicKey(certificate.publicKey.encoded)
    }.getOrNull()

    fun hasKey(): Boolean = runCatching { keyStore().containsAlias(ALIAS) }.getOrDefault(false)

    /** A signature object bound to the key; `initSign` throws [KeyPermanentlyInvalidatedException] after a biometric change. */
    fun newSignature(): Signature {
        val key = keyStore().getKey(ALIAS, null) as? PrivateKey ?: throw IllegalStateException("기기 키가 없습니다")
        return Signature.getInstance(ALGORITHM).apply { initSign(key) }
    }

    fun delete() {
        runCatching { keyStore().deleteEntry(ALIAS) }
    }

    private fun generate() {
        val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
            .apply {
                if (Build.VERSION.SDK_INT >= 30) {
                    setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
                } else {
                    @Suppress("DEPRECATION")
                    setUserAuthenticationValidityDurationSeconds(-1)
                }
            }
            .build()
        KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, PROVIDER).apply { initialize(spec) }.generateKeyPair()
    }

    companion object {
        const val ALIAS = "agentflow_biometric_signing_v1"
        private const val PROVIDER = "AndroidKeyStore"
        private const val ALGORITHM = "SHA256withECDSA"
    }
}
