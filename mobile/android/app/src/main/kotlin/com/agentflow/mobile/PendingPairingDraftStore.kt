package com.agentflow.mobile

import android.content.Context
import android.content.SharedPreferences
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.android.qualifiers.ApplicationContext
import dagger.hilt.components.SingletonComponent
import javax.inject.Inject
import javax.inject.Singleton

interface PendingPairingDraftCipher {
    fun encrypt(plainText: String): String
    fun decrypt(encoded: String): String?
}

@Singleton
class KeystorePendingPairingDraftCipher @Inject constructor(
    private val keystoreCipher: KeystoreTokenCipher,
) : PendingPairingDraftCipher {
    override fun encrypt(plainText: String): String = keystoreCipher.encrypt(plainText)
    override fun decrypt(encoded: String): String? = keystoreCipher.decrypt(encoded)
}

interface PendingPairingDraftStore {
    fun save(
        rawPayload: String,
        payloadExpiresAtEpochMs: Long? = null,
        nowMs: Long = System.currentTimeMillis(),
    )

    fun readValid(nowMs: Long = System.currentTimeMillis()): String?

    fun clear()
}

object NoOpPendingPairingDraftStore : PendingPairingDraftStore {
    override fun save(rawPayload: String, payloadExpiresAtEpochMs: Long?, nowMs: Long) = Unit
    override fun readValid(nowMs: Long): String? = null
    override fun clear() = Unit
}

@Singleton
class EncryptedPendingPairingDraftStore internal constructor(
    private val prefs: SharedPreferences,
    private val cipher: PendingPairingDraftCipher,
    private val maxTtlMs: Long = MAX_DRAFT_TTL_MS,
) : PendingPairingDraftStore {

    @Inject
    constructor(
        @ApplicationContext context: Context,
        cipher: PendingPairingDraftCipher,
    ) : this(
        prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE),
        cipher = cipher,
        maxTtlMs = MAX_DRAFT_TTL_MS,
    )

    override fun save(
        rawPayload: String,
        payloadExpiresAtEpochMs: Long?,
        nowMs: Long,
    ) {
        val trimmed = rawPayload.trim()
        if (trimmed.isEmpty()) {
            clear()
            return
        }
        val parsed = PairingUriParser.parse(trimmed) as? PairingParseResult.Success
        if (parsed == null) {
            clear()
            return
        }
        val payload = parsed.payload
        if (payload.isExpiredAt(nowMs)) {
            clear()
            return
        }
        val boundedExpiry = nowMs + maxTtlMs
        val candidateExpiry = payloadExpiresAtEpochMs ?: payload.expiresAtEpochMs
        val effectiveExpiresAt = if (candidateExpiry != null) {
            minOf(candidateExpiry, boundedExpiry)
        } else {
            boundedExpiry
        }
        if (nowMs >= effectiveExpiresAt) {
            clear()
            return
        }
        val encrypted = runCatching { cipher.encrypt(trimmed) }.getOrNull()
        if (encrypted.isNullOrBlank()) {
            clear()
            return
        }
        prefs.edit()
            .putString(KEY_CIPHERTEXT, encrypted)
            .putLong(KEY_EXPIRES_AT_MS, effectiveExpiresAt)
            .commit()
    }

    override fun readValid(nowMs: Long): String? {
        val encrypted = prefs.getString(KEY_CIPHERTEXT, null)
        val expiresAtMs = prefs.getLong(KEY_EXPIRES_AT_MS, 0L)
        if (encrypted.isNullOrBlank() || expiresAtMs <= 0L || nowMs >= expiresAtMs) {
            clear()
            return null
        }
        val decrypted = runCatching { cipher.decrypt(encrypted) }.getOrNull()?.trim()
        if (decrypted.isNullOrEmpty()) {
            clear()
            return null
        }
        val parsed = PairingUriParser.parse(decrypted) as? PairingParseResult.Success
        if (parsed == null || parsed.payload.isExpiredAt(nowMs)) {
            clear()
            return null
        }
        return decrypted
    }

    override fun clear() {
        prefs.edit()
            .remove(KEY_CIPHERTEXT)
            .remove(KEY_EXPIRES_AT_MS)
            .commit()
    }

    companion object {
        internal const val PREFS_NAME = "agentflow_pending_pairing_draft"
        internal const val KEY_CIPHERTEXT = "ciphertext"
        internal const val KEY_EXPIRES_AT_MS = "expires_at_ms"
        internal const val MAX_DRAFT_TTL_MS = 10 * 60_000L
    }
}

@Module
@InstallIn(SingletonComponent::class)
abstract class PendingPairingDraftModule {
    @Binds
    @Singleton
    abstract fun bindPendingPairingDraftCipher(
        impl: KeystorePendingPairingDraftCipher,
    ): PendingPairingDraftCipher

    @Binds
    @Singleton
    abstract fun bindPendingPairingDraftStore(
        impl: EncryptedPendingPairingDraftStore,
    ): PendingPairingDraftStore
}
