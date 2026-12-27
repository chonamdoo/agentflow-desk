package com.agentflow.mobile.core.network.storage

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.runSuspendCatching
import dagger.hilt.android.qualifiers.ApplicationContext
import java.nio.charset.StandardCharsets
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.builtins.MapSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.json.Json

private val Context.agentFlowHostStore: DataStore<Preferences> by preferencesDataStore(
    name = "agentflow_host_profiles",
)

@Singleton
class KeystoreTokenCipher @Inject constructor() {
    fun encrypt(plainText: String): String {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateSecretKey())
        val iv = cipher.iv
        val encrypted = cipher.doFinal(plainText.toByteArray(StandardCharsets.UTF_8))
        val combined = ByteArray(iv.size + encrypted.size)
        System.arraycopy(iv, 0, combined, 0, iv.size)
        System.arraycopy(encrypted, 0, combined, iv.size, encrypted.size)
        return Base64.encodeToString(combined, Base64.NO_WRAP)
    }

    fun decrypt(encoded: String): String? = runCatching {
        val combined = Base64.decode(encoded, Base64.NO_WRAP)
        if (combined.size <= GCM_IV_LENGTH) return null
        val iv = combined.copyOfRange(0, GCM_IV_LENGTH)
        val payload = combined.copyOfRange(GCM_IV_LENGTH, combined.size)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, getOrCreateSecretKey(), GCMParameterSpec(GCM_TAG_BITS, iv))
        String(cipher.doFinal(payload), StandardCharsets.UTF_8)
    }.getOrNull()

    private fun getOrCreateSecretKey(): SecretKey {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existing = keyStore.getKey(KEY_ALIAS, null) as? SecretKey
        if (existing != null) return existing
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        generator.init(spec)
        return generator.generateKey()
    }

    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        private const val KEY_ALIAS = "agentflow_mobile_bearer_key_v1"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val GCM_IV_LENGTH = 12
        private const val GCM_TAG_BITS = 128
    }
}

interface HostProfileStore {
    val profilesFlow: Flow<List<HostProfile>>
    suspend fun readProfiles(): List<HostProfile>
    suspend fun saveProfiles(profiles: List<HostProfile>)
    suspend fun saveToken(profileId: String, token: String?)
    suspend fun readToken(profileId: String): String?
    suspend fun forgetUnlistedTokens()
}

@Singleton
class EncryptedHostProfileStore @Inject constructor(
    @ApplicationContext private val context: Context,
    private val cipher: KeystoreTokenCipher,
    private val json: Json,
) : HostProfileStore {
    private val profilesKey = stringPreferencesKey("profiles_json")
    private val tokensKey = stringPreferencesKey("encrypted_tokens_json")

    override val profilesFlow: Flow<List<HostProfile>> = context.agentFlowHostStore.data.map { prefs ->
        val raw = prefs[profilesKey] ?: return@map emptyList()
        runSuspendCatching { json.decodeFromString(ListSerializer(HostProfile.serializer()), raw) }
            .getOrDefault(emptyList())
    }

    override suspend fun readProfiles(): List<HostProfile> = profilesFlow.first()

    override suspend fun saveProfiles(profiles: List<HostProfile>) {
        val encoded = json.encodeToString(ListSerializer(HostProfile.serializer()), profiles)
        context.agentFlowHostStore.edit { prefs ->
            prefs[profilesKey] = encoded
        }
    }

    override suspend fun saveToken(profileId: String, token: String?) {
        val encrypted = token?.takeIf { it.isNotBlank() }?.let(cipher::encrypt)
        context.agentFlowHostStore.edit { prefs ->
            val others = decodeTokenMap(prefs[tokensKey]) - profileId
            val updated = if (encrypted == null) others else others + (profileId to encrypted)
            prefs[tokensKey] = json.encodeToString(MapSerializer(String.serializer(), String.serializer()), updated)
        }
    }

    override suspend fun readToken(profileId: String): String? {
        val encrypted = decodeTokenMap(context.agentFlowHostStore.data.first()[tokensKey])[profileId] ?: return null
        return cipher.decrypt(encrypted)
    }

    override suspend fun forgetUnlistedTokens() {
        context.agentFlowHostStore.edit { prefs ->
            json.withoutUnlistedTokens(prefs[profilesKey], prefs[tokensKey])?.let { prefs[tokensKey] = it }
        }
    }

    private fun decodeTokenMap(raw: String?): Map<String, String> {
        if (raw == null) return emptyMap()
        return runCatching {
            json.decodeFromString(MapSerializer(String.serializer(), String.serializer()), raw)
        }.getOrDefault(emptyMap())
    }
}

internal fun Json.withoutUnlistedTokens(rawProfiles: String?, rawTokens: String?): String? {
    if (rawTokens == null) return null
    val tokenMap = MapSerializer(String.serializer(), String.serializer())
    val tokens = runCatching { decodeFromString(tokenMap, rawTokens) }.getOrNull() ?: return null
    val profiles = if (rawProfiles == null) {
        emptyList()
    } else {
        runCatching { decodeFromString(ListSerializer(HostProfile.serializer()), rawProfiles) }.getOrNull() ?: return null
    }
    val listed = profiles.map { it.id }.toSet()
    val kept = tokens.filterKeys { it in listed }
    return if (kept.size == tokens.size) null else encodeToString(tokenMap, kept)
}
