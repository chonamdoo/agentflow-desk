package com.agentflow.mobile.e2e

import java.io.InputStream
import java.io.OutputStream
import java.security.Key
import java.security.KeyStoreSpi
import java.security.Provider
import java.security.SecureRandom
import java.security.cert.Certificate
import java.security.spec.AlgorithmParameterSpec
import java.util.Collections
import java.util.Date
import java.util.Enumeration
import java.util.concurrent.atomic.AtomicReference
import javax.crypto.KeyGeneratorSpi
import javax.crypto.SecretKey
import javax.crypto.spec.SecretKeySpec

internal object SoftwareAndroidKeyStore : Provider("AndroidKeyStore", "1.0", "") {
    private fun readResolve(): Any = SoftwareAndroidKeyStore

    val key = AtomicReference<SecretKey?>()

    init {
        put("KeyStore.AndroidKeyStore", Store::class.java.name)
        put("KeyGenerator.AES", Generator::class.java.name)
    }

    class Generator : KeyGeneratorSpi() {
        override fun engineInit(random: SecureRandom?) = Unit
        override fun engineInit(params: AlgorithmParameterSpec?, random: SecureRandom?) = Unit
        override fun engineInit(keysize: Int, random: SecureRandom?) = Unit
        override fun engineGenerateKey(): SecretKey =
            SecretKeySpec(ByteArray(32).also(SecureRandom()::nextBytes), "AES").also(key::set)
    }

    class Store : KeyStoreSpi() {
        override fun engineLoad(stream: InputStream?, password: CharArray?) = Unit
        override fun engineStore(stream: OutputStream?, password: CharArray?) = Unit
        override fun engineGetKey(alias: String?, password: CharArray?): Key? = key.get()
        override fun engineContainsAlias(alias: String?): Boolean = key.get() != null
        override fun engineIsKeyEntry(alias: String?): Boolean = key.get() != null
        override fun engineIsCertificateEntry(alias: String?): Boolean = false
        override fun engineSize(): Int = if (key.get() == null) 0 else 1
        override fun engineAliases(): Enumeration<String> = Collections.emptyEnumeration()
        override fun engineGetCertificateChain(alias: String?): Array<Certificate>? = null
        override fun engineGetCertificate(alias: String?): Certificate? = null
        override fun engineGetCertificateAlias(cert: Certificate?): String? = null
        override fun engineGetCreationDate(alias: String?): Date? = null
        override fun engineSetKeyEntry(alias: String?, key: Key?, password: CharArray?, chain: Array<out Certificate>?) = unsupported()
        override fun engineSetKeyEntry(alias: String?, key: ByteArray?, chain: Array<out Certificate>?) = unsupported()
        override fun engineSetCertificateEntry(alias: String?, cert: Certificate?) = unsupported()
        override fun engineDeleteEntry(alias: String?) = key.set(null)

        private fun unsupported(): Nothing = throw UnsupportedOperationException()
    }
}
