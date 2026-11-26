package com.agentflow.mobile.core.model

import java.util.Base64

/**
 * Wire encodings of the biometric-bound device key protocol. The key is ECDSA P-256 and never leaves the device;
 * the host accepts a biometric step only with a signature over the exact bytes of the `signingPayload` it issued.
 */
object BiometricSigning {
    /** The host's `signingPayload` is signed as its UTF-8 bytes, with no trimming or normalisation. */
    fun signingBytes(signingPayload: String): ByteArray = signingPayload.toByteArray(Charsets.UTF_8)

    /** `biometricPublicKey`: base64 of the X.509 SubjectPublicKeyInfo DER (what `PublicKey.getEncoded()` returns for EC keys). */
    fun encodePublicKey(spkiDer: ByteArray): String = Base64.getEncoder().encodeToString(spkiDer)

    /** `biometricSignature`: base64 of the DER-encoded ECDSA signature (`SHA256withECDSA` output as is). */
    fun encodeSignature(derSignature: ByteArray): String = Base64.getEncoder().encodeToString(derSignature)

    /** Signed once at registration so the key is proven to work; the host does not verify this text. */
    const val REGISTRATION_PROOF_PAYLOAD = "agentflow-bio-v1\nkey-registration"
}
