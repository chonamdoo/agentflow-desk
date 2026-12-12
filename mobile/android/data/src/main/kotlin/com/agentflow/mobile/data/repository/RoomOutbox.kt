package com.agentflow.mobile.data.repository

import android.content.Context
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.domain.repository.PendingRoomDelivery
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.domain.repository.RoomDeliveryDeferred
import dagger.hilt.android.qualifiers.ApplicationContext
import java.io.File
import java.nio.file.Files
import java.nio.file.NoSuchFileException
import java.nio.file.StandardCopyOption
import java.security.GeneralSecurityException
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

private fun digest(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes)
    .joinToString("") { "%02x".format(it) }

internal class RoomDeliveryKey(profile: HostProfile, endpoint: ActiveHostEndpoint, roomId: String, scope: String) {
    val context: RoomDeliveryContext
    val secret: SecretKeySpec

    init {
        require(scope.length == 64 && scope.all { it in '0'..'9' || it in 'a'..'f' }) { "그룹 전송 정보를 확인할 수 없습니다" }
        val token = requireNotNull(endpoint.bearerToken?.takeIf { it.isNotEmpty() }) { "기기를 다시 연결하세요" }
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(token.toByteArray(), mac.algorithm))
        val identity = listOf("room-v1", profile.id, profile.baseUrl, roomId, scope)
        val bytes = mac.doFinal(Json.encodeToString(identity).toByteArray())
        secret = SecretKeySpec(bytes, "AES")
        context = RoomDeliveryContext(roomId, scope, digest(bytes))
    }
}

internal class RoomPostRefused(message: String) : Exception(message)

@Singleton
class RoomOutbox internal constructor(private val directory: File, private val json: Json) {
    @Inject constructor(@ApplicationContext context: Context, json: Json) : this(File(context.noBackupFilesDir, "pending-rooms"), json)

    private val active = mutableSetOf<String>()

    private inline fun <T> withSlot(key: RoomDeliveryKey, action: () -> T): T {
        val id = key.context.slot
        check(synchronized(active) { active.add(id) }) { "이 대화의 전송이 아직 끝나지 않았습니다" }
        return try {
            action()
        } finally {
            synchronized(active) { active.remove(id) }
        }
    }

    @Serializable
    private class Stored(val request: SendRoomMessageRequestDto, val refusal: String? = null)

    private fun file(key: RoomDeliveryKey) = File(directory, key.context.slot).toPath()
    private class Saved(val record: PendingRoomDelivery, val request: SendRoomMessageRequestDto?)

    private fun read(key: RoomDeliveryKey): Saved? {
        val bytes = try {
            Files.readAllBytes(file(key))
        } catch (_: NoSuchFileException) {
            return null
        }
        fun damaged() = Saved(PendingRoomDelivery(digest(bytes), "보류한 기록이 손상됐습니다"), null)
        if (bytes.size < 28) return damaged()
        return try {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key.secret, GCMParameterSpec(128, bytes, 0, 12))
            val body = cipher.doFinal(bytes, 12, bytes.size - 12)
            val stored = json.decodeFromString<Stored>(body.decodeToString())
            val request = stored.request
            if (request.roomSendScope != key.context.scope) damaged()
            else Saved(PendingRoomDelivery(request.clientMessageId, stored.refusal), request)
        } catch (_: GeneralSecurityException) {
            damaged()
        } catch (_: SerializationException) {
            damaged()
        }
    }

    private fun save(key: RoomDeliveryKey, request: SendRoomMessageRequestDto, refusal: String? = null) {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key.secret)
        require(cipher.iv.size == 12)
        val bytes = cipher.doFinal(json.encodeToString(Stored(request, refusal)).toByteArray())
        Files.createDirectories(directory.toPath())
        val target = file(key)
        val temp = target.resolveSibling("${key.context.slot}.writing")
        try {
            temp.toFile().outputStream().use { it.write(cipher.iv); it.write(bytes); it.fd.sync() }
            Files.move(temp, target, StandardCopyOption.ATOMIC_MOVE)
        } finally {
            Files.deleteIfExists(temp)
        }
    }

    internal suspend fun pending(key: RoomDeliveryKey) = withContext(Dispatchers.IO) {
        read(key)?.record
    }

    internal suspend fun discard(key: RoomDeliveryKey, record: PendingRoomDelivery) = withContext(Dispatchers.IO) {
        withSlot(key) {
            check(read(key)?.record == record) { "전송 기록이 바뀌었습니다" }
            Files.delete(file(key))
        }
    }

    internal suspend fun deliver(
        key: RoomDeliveryKey,
        request: SendRoomMessageRequestDto?,
        retry: PendingRoomDelivery?,
        send: suspend (SendRoomMessageRequestDto) -> RoomSendResult,
    ) = withContext(Dispatchers.IO) {
        withSlot(key) {
            val existing = read(key)
            val body = when {
                retry != null && request == null && existing?.record == retry && retry.canRetry -> requireNotNull(existing.request)
                request != null && retry == null && existing == null -> request.also { save(key, it) }
                else -> error("전송 기록이 바뀌었습니다. 대화방을 다시 확인하세요.")
            }
            val record = PendingRoomDelivery(body.clientMessageId)
            try {
                val result = send(body)
                Files.delete(file(key))
                result
            } catch (error: CancellationException) {
                throw error
            } catch (error: RoomPostRefused) {
                if (retry == null && Files.deleteIfExists(file(key))) throw error
                val refusal = requireNotNull(error.message)
                save(key, body, refusal)
                throw RoomDeliveryDeferred(record.copy(refusal = refusal), error)
            } catch (error: Exception) {
                throw RoomDeliveryDeferred(record, error)
            }
        }
    }
}
