package com.agentflow.mobile.core.model

import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.security.spec.X509EncodedKeySpec
import java.util.Base64
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class BiometricSigningTest {
    private val payload = "agentflow-bio-v1\ntbc_abc12345\nticket:tkt_1\n" + "a".repeat(64)

    @Test
    fun signingBytesAreTheExactUtf8OfThePayload() {
        val bytes = BiometricSigning.signingBytes(payload)
        assertEquals(payload, String(bytes, Charsets.UTF_8))
        assertEquals(3, payload.count { it == '\n' })
        assertEquals(payload.length, bytes.size)
        assertArrayEquals("가\n".toByteArray(Charsets.UTF_8), BiometricSigning.signingBytes("가\n"))
        assertEquals(4, BiometricSigning.signingBytes("가\n").size)
    }

    @Test
    fun publicKeyIsBase64X509SpkiThatReloadsAsAP256Key() {
        val pair = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()
        assertEquals("X.509", pair.public.format)
        val encoded = BiometricSigning.encodePublicKey(pair.public.encoded)
        val der = Base64.getDecoder().decode(encoded)
        // SPKI for P-256: SEQUENCE header, id-ecPublicKey and prime256v1 OIDs, then a 65-byte uncompressed point.
        assertEquals(91, der.size)
        assertEquals(0x30.toByte(), der[0])
        assertTrue(encoded.startsWith("MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE"))
        val reloaded = KeyFactory.getInstance("EC").generatePublic(X509EncodedKeySpec(der))
        assertArrayEquals(pair.public.encoded, reloaded.encoded)
    }

    @Test
    fun signatureOverThePayloadVerifiesWithTheRegisteredKeyAndNotWithAnotherPayload() {
        val pair = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()
        val der = Signature.getInstance("SHA256withECDSA").run {
            initSign(pair.private)
            update(BiometricSigning.signingBytes(payload))
            sign()
        }
        val wire = BiometricSigning.encodeSignature(der)
        val decoded = Base64.getDecoder().decode(wire)
        assertArrayEquals(der, decoded)

        val registered = KeyFactory.getInstance("EC")
            .generatePublic(X509EncodedKeySpec(Base64.getDecoder().decode(BiometricSigning.encodePublicKey(pair.public.encoded))))
        fun verifies(text: String) = Signature.getInstance("SHA256withECDSA").run {
            initVerify(registered)
            update(BiometricSigning.signingBytes(text))
            verify(decoded)
        }
        assertTrue(verifies(payload))
        assertTrue(!verifies(payload.replace("ticket:tkt_1", "ticket:tkt_2")))
    }
}
