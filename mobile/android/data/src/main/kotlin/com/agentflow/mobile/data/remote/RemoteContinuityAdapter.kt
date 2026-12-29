package com.agentflow.mobile.data.remote

import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import java.io.Closeable
import java.math.BigInteger
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECFieldFp
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.util.concurrent.atomic.AtomicBoolean

const val REMOTE_PROTOCOL_VERSION: Byte = 1
const val REMOTE_P256_PUBLIC_KEY_LENGTH: Int = 65
const val REMOTE_P256_COORD_LENGTH: Int = 32
const val REMOTE_P256_SIGNATURE_LENGTH: Int = 64
const val REMOTE_X25519_PUBLIC_KEY_LENGTH: Int = 32
const val REMOTE_MAX_ID_LENGTH: Int = 128
const val REMOTE_DEFAULT_LAN_DWELL_MS: Long = 2_000L
const val REMOTE_DEFAULT_REKEY_AFTER_MS: Long = 1_800_000L
const val REMOTE_DEFAULT_REKEY_AFTER_BYTES: Long = 1_024L * 1_024L * 1_024L
const val REMOTE_DEFAULT_RESUME_TICKET_TTL_MS: Long = 60_000L
const val REMOTE_DEFAULT_MAX_CONSUMED_TICKETS: Int = 4_096
const val REMOTE_DEFAULT_MAX_ACTIVE_TICKETS: Int = 1_024

private val HOST_ROTATE_DOMAIN: ByteArray = "nara-remote-host-rotate-v1\u0000".encodeToByteArray()
private val HOST_ROTATE_TAG_OLD: ByteArray = "old\u0000".encodeToByteArray()
private val HOST_ROTATE_TAG_NEW: ByteArray = "new\u0000".encodeToByteArray()
private val P256_ORDER: BigInteger =
    BigInteger("FFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551", 16)
private val ZERO_X25519_KEY: ByteArray = ByteArray(REMOTE_X25519_PUBLIC_KEY_LENGTH)

sealed class RemoteContinuityException(message: String) : Exception(message) {
    class Disabled : RemoteContinuityException("encrypted_remote_disabled")
    class InvalidIdentifier(val field: String) : RemoteContinuityException("invalid_identifier:$field")
    class InvalidKey(val reason: String) : RemoteContinuityException("invalid_key:$reason")
    class HostKeyMismatch(val reason: String) : RemoteContinuityException("host_key_mismatch:$reason")
    class HostEpochDowngrade(val expected: ULong, val actual: ULong) :
        RemoteContinuityException("host_epoch_downgrade:$actual<$expected")
    class HostKeyRotationInvalid(val reason: String) :
        RemoteContinuityException("host_key_rotation_invalid:$reason")
    class KeyAliasingDetected(val existingHostId: String) :
        RemoteContinuityException("key_aliasing_detected:$existingHostId")
    class DeviceRevoked : RemoteContinuityException("device_revoked")
    class RouteUnavailable : RemoteContinuityException("route_unavailable")
    class LanDwellIncomplete(val observedMs: Long, val requiredMs: Long) :
        RemoteContinuityException("lan_dwell_incomplete:$observedMs<$requiredMs")
    class StaleGeneration(val expected: ULong, val actual: ULong) :
        RemoteContinuityException("stale_generation:$actual!=$expected")
    class RekeyRequired(val reason: RemoteRekeyReason) :
        RemoteContinuityException("rekey_required:${reason.name}")
    class ClockRollback(val nowMs: Long, val highWaterMs: Long) :
        RemoteContinuityException("clock_rollback:$nowMs<$highWaterMs")
    class TicketExpired : RemoteContinuityException("ticket_expired")
    class TicketAlreadyConsumed : RemoteContinuityException("ticket_already_consumed")
    class TicketNotFound : RemoteContinuityException("ticket_not_found")
    class TicketBindingMismatch(val field: String) :
        RemoteContinuityException("ticket_binding_mismatch:$field")
    class TicketCapacityExceeded : RemoteContinuityException("ticket_capacity_exceeded")
    class ZeroRttBusinessWriteDenied : RemoteContinuityException("zero_rtt_business_write_denied")
    class HandshakeRequired : RemoteContinuityException("handshake_required")
    class PermissionRecheckRequired : RemoteContinuityException("permission_recheck_required")
    class PermissionEpochMismatch(val expected: ULong, val actual: ULong) :
        RemoteContinuityException("permission_epoch_mismatch:$actual!=$expected")
    class InvalidCursorFormat(val raw: String) : RemoteContinuityException("invalid_cursor_format")
    class CursorSequenceRegression(val field: String, val current: ULong, val incoming: ULong) :
        RemoteContinuityException("cursor_sequence_regression:$field:$incoming<$current")
}

enum class RemoteNetworkPathKind {
    WIFI,
    CELLULAR,
    ETHERNET,
    UNAVAILABLE,
    OTHER,
}

data class RemoteNetworkPath(
    val kind: RemoteNetworkPathKind,
    val isAvailable: Boolean,
    val isValidated: Boolean,
    val networkId: Long? = null,
) {
    val isLanCandidate: Boolean
        get() = isAvailable && isValidated &&
            (kind == RemoteNetworkPathKind.WIFI || kind == RemoteNetworkPathKind.ETHERNET)

    val isCellular: Boolean
        get() = kind == RemoteNetworkPathKind.CELLULAR
}

interface RemoteNetworkPathCallback {
    fun onPathChanged(path: RemoteNetworkPath)
    fun onPathLost(networkId: Long?)
}

interface RemoteNetworkObserverHandle : Closeable {
    override fun close()
}

interface RemoteNetworkPathProvider {
    fun register(callback: RemoteNetworkPathCallback): RemoteNetworkObserverHandle
}

class AndroidConnectivityManagerPathProvider(
    private val connectivityManager: ConnectivityManager,
) : RemoteNetworkPathProvider {

    override fun register(callback: RemoteNetworkPathCallback): RemoteNetworkObserverHandle {
        val request = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .addTransportType(NetworkCapabilities.TRANSPORT_CELLULAR)
            .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
            .build()

        val networkCallback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                val capabilities = connectivityManager.getNetworkCapabilities(network)
                if (capabilities != null) {
                    classify(network.networkHandle, capabilities)?.let(callback::onPathChanged)
                }
            }

            override fun onCapabilitiesChanged(network: Network, networkCapabilities: NetworkCapabilities) {
                classify(network.networkHandle, networkCapabilities)?.let(callback::onPathChanged)
            }

            override fun onLost(network: Network) {
                callback.onPathLost(network.networkHandle)
            }
        }

        connectivityManager.registerNetworkCallback(request, networkCallback)
        val unregisterLock = Any()
        var released = false
        return object : RemoteNetworkObserverHandle {
            override fun close() {
                synchronized(unregisterLock) {
                    if (released) {
                        return
                    }
                    connectivityManager.unregisterNetworkCallback(networkCallback)
                    released = true
                }
            }
        }
    }

    internal fun classify(networkId: Long, capabilities: NetworkCapabilities): RemoteNetworkPath? =
        classifyCapabilities(
            networkId = networkId,
            hasVpnTransport = capabilities.hasTransport(NetworkCapabilities.TRANSPORT_VPN),
            hasNotVpnCapability = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN),
            hasEthernet = capabilities.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET),
            hasWifi = capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI),
            hasCellular = capabilities.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR),
            isValidated = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED),
        )

    internal companion object {
        fun classifyCapabilities(
            networkId: Long,
            hasVpnTransport: Boolean,
            hasNotVpnCapability: Boolean,
            hasEthernet: Boolean,
            hasWifi: Boolean,
            hasCellular: Boolean,
            isValidated: Boolean,
        ): RemoteNetworkPath? {
            if (hasVpnTransport || !hasNotVpnCapability) {
                return null
            }
            val kind = when {
                hasEthernet -> RemoteNetworkPathKind.ETHERNET
                hasWifi -> RemoteNetworkPathKind.WIFI
                hasCellular -> RemoteNetworkPathKind.CELLULAR
                else -> return null
            }
            return RemoteNetworkPath(
                kind = kind,
                isAvailable = true,
                isValidated = isValidated,
                networkId = networkId,
            )
        }
    }
}

class EncryptedRemoteNetworkObserver(
    private val provider: RemoteNetworkPathProvider,
    private val isStartAllowed: () -> Boolean = { true },
    private val onStopped: () -> Unit = {},
    private val onPathEvent: (RemoteNetworkPath) -> Unit,
) : Closeable {

    private val handleCloseLock = Any()
    private val deliveryLock = Any()
    private val lock = Any()
    private var observerGeneration: ULong = 0uL
    private var activeHandle: RemoteNetworkObserverHandle? = null
    private val pendingCloseHandles = ArrayList<RemoteNetworkObserverHandle>()
    private var started: Boolean = false
    private var closed: Boolean = false
    private val activePaths = LinkedHashMap<Long, RemoteNetworkPath>()

    val currentGeneration: ULong
        get() = synchronized(lock) { observerGeneration }

    val isRunning: Boolean
        get() = synchronized(lock) { started && !closed }

    val isClosed: Boolean
        get() = synchronized(lock) { closed }

    fun start(): Boolean {
        if (!isStartAllowed()) {
            return false
        }
        if (drainPendingHandles() != null) {
            return false
        }
        val gen = synchronized(deliveryLock) {
            synchronized(lock) {
                if (closed || started || activeHandle != null || pendingCloseHandles.isNotEmpty()) {
                    return false
                }
                if (observerGeneration == ULong.MAX_VALUE) {
                    return false
                }
                observerGeneration += 1uL
                started = true
                activePaths.clear()
                observerGeneration
            }
        }

        val callback = object : RemoteNetworkPathCallback {
            override fun onPathChanged(path: RemoteNetworkPath) {
                synchronized(deliveryLock) {
                    val emitted = synchronized(lock) {
                        if (closed || !started || gen != observerGeneration) {
                            null
                        } else {
                            if (path.networkId != null) {
                                if (path.isAvailable) {
                                    activePaths[path.networkId] = path
                                } else {
                                    activePaths.remove(path.networkId)
                                }
                                selectBestPathLocked() ?: RemoteNetworkPath(
                                    kind = RemoteNetworkPathKind.UNAVAILABLE,
                                    isAvailable = false,
                                    isValidated = false,
                                    networkId = path.networkId,
                                )
                            } else {
                                selectBestPathLocked() ?: path
                            }
                        }
                    }
                    if (emitted != null) {
                        onPathEvent(emitted)
                    }
                }
            }

            override fun onPathLost(networkId: Long?) {
                synchronized(deliveryLock) {
                    val emitted = synchronized(lock) {
                        if (closed || !started || gen != observerGeneration) {
                            null
                        } else {
                            if (networkId != null) {
                                activePaths.remove(networkId)
                            } else {
                                activePaths.clear()
                            }
                            selectBestPathLocked() ?: RemoteNetworkPath(
                                kind = RemoteNetworkPathKind.UNAVAILABLE,
                                isAvailable = false,
                                isValidated = false,
                                networkId = networkId,
                            )
                        }
                    }
                    if (emitted != null) {
                        onPathEvent(emitted)
                    }
                }
            }
        }

        val handle = try {
            provider.register(callback)
        } catch (t: Throwable) {
            synchronized(deliveryLock) {
                synchronized(lock) {
                    if (gen == observerGeneration) {
                        started = false
                    }
                }
            }
            throw t
        }

        val allowed = isStartAllowed()
        val discardHandle = synchronized(deliveryLock) {
            synchronized(lock) {
                if (!allowed || closed || !started || gen != observerGeneration || activeHandle != null || pendingCloseHandles.isNotEmpty()) {
                    if (gen == observerGeneration) {
                        started = false
                        activePaths.clear()
                    }
                    pendingCloseHandles += handle
                    true
                } else {
                    activeHandle = handle
                    false
                }
            }
        }
        if (discardHandle) {
            drainPendingHandles()?.let { throw it }
            return false
        }
        return true
    }

    fun stop() {
        val hasWork = synchronized(deliveryLock) {
            synchronized(lock) {
                if (!started && activeHandle == null && pendingCloseHandles.isEmpty()) {
                    false
                } else {
                    if (observerGeneration < ULong.MAX_VALUE) {
                        observerGeneration += 1uL
                    }
                    started = false
                    activePaths.clear()
                    val handle = activeHandle
                    if (handle != null) {
                        pendingCloseHandles += handle
                        activeHandle = null
                    }
                    true
                }
            }
        }
        if (hasWork) {
            try {
                drainPendingHandles()?.let { throw it }
            } finally {
                onStopped()
            }
        }
    }

    override fun close() {
        val hasWork = synchronized(deliveryLock) {
            synchronized(lock) {
                if (closed && activeHandle == null && pendingCloseHandles.isEmpty()) {
                    false
                } else {
                    closed = true
                    started = false
                    if (observerGeneration < ULong.MAX_VALUE) {
                        observerGeneration += 1uL
                    }
                    activePaths.clear()
                    val handle = activeHandle
                    if (handle != null) {
                        pendingCloseHandles += handle
                        activeHandle = null
                    }
                    true
                }
            }
        }
        if (hasWork) {
            try {
                drainPendingHandles()?.let { throw it }
            } finally {
                onStopped()
            }
        }
    }

    private fun drainPendingHandles(): Throwable? {
        synchronized(handleCloseLock) {
            val snapshot = synchronized(lock) {
                if (pendingCloseHandles.isEmpty()) {
                    return null
                }
                pendingCloseHandles.toList()
            }
            var firstError: Throwable? = null
            val closedHandles = ArrayList<RemoteNetworkObserverHandle>(snapshot.size)
            for (handle in snapshot) {
                try {
                    handle.close()
                    closedHandles += handle
                } catch (t: Throwable) {
                    if (firstError == null) {
                        firstError = t
                    }
                }
            }
            if (closedHandles.isNotEmpty()) {
                synchronized(lock) {
                    pendingCloseHandles.removeAll { candidate ->
                        closedHandles.any { it === candidate }
                    }
                }
            }
            return firstError
        }
    }

    private fun selectBestPathLocked(): RemoteNetworkPath? {
        val values = activePaths.values
        return values.firstOrNull { it.isLanCandidate }
            ?: values.firstOrNull { it.isAvailable && it.isValidated }
            ?: values.firstOrNull { it.isAvailable }
    }
}

enum class DeviceTrustState {
    PINNED,
    REVOKED,
}

enum class UserJobState {
    IDLE,
    RUNNING,
    ABORTED,
}

enum class LogicalSessionState {
    DISCONNECTED,
    ACTIVE,
    REVOKED,
}

enum class PhysicalSocketState {
    DOWN,
    CONNECTED,
}

enum class RemoteDisconnectReason {
    TRANSPORT_LOST,
    DEVICE_REVOKED,
    USER_ABORT,
}

data class RemoteDisconnectOutcome(
    val reason: RemoteDisconnectReason,
    val trustPreserved: Boolean,
    val jobsPreserved: Boolean,
    val cursorsPreserved: Boolean,
    val ticketsPreserved: Boolean,
    val invokedAbort: Boolean,
    val revoked: Boolean,
)

enum class HostKeyRotationRole(val tag: ByteArray) {
    OLD_KEY(HOST_ROTATE_TAG_OLD),
    NEW_KEY(HOST_ROTATE_TAG_NEW),
}

object HostKeyCrypto {
    private val p256Spec: ECParameterSpec by lazy {
        val params = AlgorithmParameters.getInstance("EC")
        params.init(ECGenParameterSpec("secp256r1"))
        params.getParameterSpec(ECParameterSpec::class.java)
    }

    fun validateIdentifier(value: String, field: String) {
        if (value.isEmpty() || value.length > REMOTE_MAX_ID_LENGTH) {
            throw RemoteContinuityException.InvalidIdentifier(field)
        }
        for (ch in value) {
            val valid = ch in 'a'..'z' ||
                ch in 'A'..'Z' ||
                ch in '0'..'9' ||
                ch == '-' || ch == '_' || ch == '.' || ch == ':'
            if (!valid) {
                throw RemoteContinuityException.InvalidIdentifier(field)
            }
        }
    }

    fun validateX25519PublicKey(bytes: ByteArray) {
        if (bytes.size != REMOTE_X25519_PUBLIC_KEY_LENGTH) {
            throw RemoteContinuityException.InvalidKey("x25519_public_len")
        }
        if (MessageDigest.isEqual(bytes, ZERO_X25519_KEY)) {
            throw RemoteContinuityException.InvalidKey("x25519_public_zero")
        }
    }

    fun decodeP256PublicKey(sec1: ByteArray): ECPublicKey {
        if (sec1.size != REMOTE_P256_PUBLIC_KEY_LENGTH) {
            throw RemoteContinuityException.InvalidKey("p256_public_len")
        }
        if (sec1[0] != 0x04.toByte()) {
            throw RemoteContinuityException.InvalidKey("p256_public_prefix")
        }
        val x = BigInteger(1, sec1.copyOfRange(1, 33))
        val y = BigInteger(1, sec1.copyOfRange(33, 65))
        validatePointOnP256(x, y)
        val keySpec = ECPublicKeySpec(ECPoint(x, y), p256Spec)
        val keyFactory = KeyFactory.getInstance("EC")
        return keyFactory.generatePublic(keySpec) as ECPublicKey
    }

    fun encodeP256PublicKeySec1(publicKey: ECPublicKey): ByteArray {
        val params = publicKey.params
            ?: throw RemoteContinuityException.InvalidKey("p256_params_mismatch")
        validateP256Params(params)
        val point = publicKey.w
        if (point == null || point == ECPoint.POINT_INFINITY) {
            throw RemoteContinuityException.InvalidKey("p256_point_infinity")
        }
        validatePointOnP256(point.affineX, point.affineY)
        val out = ByteArray(REMOTE_P256_PUBLIC_KEY_LENGTH)
        out[0] = 0x04.toByte()
        writeFixedUnsigned(point.affineX, out, 1, REMOTE_P256_COORD_LENGTH)
        writeFixedUnsigned(point.affineY, out, 33, REMOTE_P256_COORD_LENGTH)
        return out
    }

    private fun validateP256Params(params: ECParameterSpec) {
        if (params.curve != p256Spec.curve ||
            params.generator != p256Spec.generator ||
            params.order != p256Spec.order ||
            params.cofactor != p256Spec.cofactor
        ) {
            throw RemoteContinuityException.InvalidKey("p256_params_mismatch")
        }
    }

    private fun validatePointOnP256(x: BigInteger, y: BigInteger) {
        val curve = p256Spec.curve
        val field = curve.field as ECFieldFp
        val p = field.p
        if (x.signum() < 0 || x >= p || y.signum() < 0 || y >= p) {
            throw RemoteContinuityException.InvalidKey("p256_out_of_field")
        }
        val lhs = y.multiply(y).mod(p)
        val rhs = x.multiply(x).mod(p).multiply(x).mod(p)
            .add(curve.a.multiply(x))
            .add(curve.b)
            .mod(p)
        if (lhs != rhs) {
            throw RemoteContinuityException.InvalidKey("p256_not_on_curve")
        }
    }

    fun verifyP256RawSignature(
        publicKey: ECPublicKey,
        message: ByteArray,
        rawSignature: ByteArray,
    ): Boolean {
        if (rawSignature.size != REMOTE_P256_SIGNATURE_LENGTH) {
            return false
        }
        val r = BigInteger(1, rawSignature.copyOfRange(0, 32))
        val s = BigInteger(1, rawSignature.copyOfRange(32, 64))
        if (r.signum() <= 0 || r >= P256_ORDER || s.signum() <= 0 || s >= P256_ORDER) {
            return false
        }
        val derSignature = rawToDerEcdsaP256Signature(rawSignature)
        val verifier = Signature.getInstance("SHA256withECDSA")
        verifier.initVerify(publicKey)
        verifier.update(message)
        return runCatching { verifier.verify(derSignature) }.getOrDefault(false)
    }

    fun rawToDerEcdsaP256Signature(raw: ByteArray): ByteArray {
        if (raw.size != REMOTE_P256_SIGNATURE_LENGTH) {
            throw RemoteContinuityException.InvalidKey("p256_signature_len")
        }
        val rEnc = encodeDerInteger(raw.copyOfRange(0, 32))
        val sEnc = encodeDerInteger(raw.copyOfRange(32, 64))
        val bodyLen = rEnc.size + sEnc.size
        val out = ByteArray(2 + bodyLen)
        out[0] = 0x30.toByte()
        out[1] = bodyLen.toByte()
        System.arraycopy(rEnc, 0, out, 2, rEnc.size)
        System.arraycopy(sEnc, 0, out, 2 + rEnc.size, sEnc.size)
        return out
    }

    fun derToRawEcdsaP256Signature(der: ByteArray): ByteArray {
        if (der.size < 8 || der[0] != 0x30.toByte()) {
            throw RemoteContinuityException.InvalidKey("p256_der_signature")
        }
        val seqLen = der[1].toInt() and 0xFF
        if (seqLen + 2 != der.size) {
            throw RemoteContinuityException.InvalidKey("p256_der_signature_len")
        }
        var offset = 2
        val (rBytes, nextAfterR) = readDerInteger(der, offset)
        offset = nextAfterR
        val (sBytes, endOffset) = readDerInteger(der, offset)
        if (endOffset != der.size) {
            throw RemoteContinuityException.InvalidKey("p256_der_trailing_bytes")
        }
        val out = ByteArray(REMOTE_P256_SIGNATURE_LENGTH)
        val rBig = BigInteger(1, rBytes)
        val sBig = BigInteger(1, sBytes)
        if (rBig.signum() <= 0 || rBig >= P256_ORDER || sBig.signum() <= 0 || sBig >= P256_ORDER) {
            throw RemoteContinuityException.InvalidKey("p256_signature_range")
        }
        writeFixedUnsigned(rBig, out, 0, 32)
        writeFixedUnsigned(sBig, out, 32, 32)
        return out
    }

    fun rotationTranscript(
        protocolVersion: Byte,
        hostId: String,
        prevHostKeyEpoch: ULong,
        newHostKeyEpoch: ULong,
        prevHostIdentityPubkey: ByteArray,
        newHostIdentityPubkey: ByteArray,
        newHostNoisePubkey: ByteArray,
        issuedAtMs: ULong,
        role: HostKeyRotationRole,
    ): ByteArray {
        validateIdentifier(hostId, "hostId")
        if (prevHostIdentityPubkey.size != REMOTE_P256_PUBLIC_KEY_LENGTH) {
            throw RemoteContinuityException.InvalidKey("p256_public_len")
        }
        if (newHostIdentityPubkey.size != REMOTE_P256_PUBLIC_KEY_LENGTH) {
            throw RemoteContinuityException.InvalidKey("p256_public_len")
        }
        if (newHostNoisePubkey.size != REMOTE_X25519_PUBLIC_KEY_LENGTH) {
            throw RemoteContinuityException.InvalidKey("x25519_public_len")
        }
        val hostIdBytes = hostId.encodeToByteArray()
        if (hostIdBytes.size > 0xFFFF) {
            throw RemoteContinuityException.InvalidIdentifier("hostId")
        }
        val totalLen = HOST_ROTATE_DOMAIN.size +
            role.tag.size +
            1 +
            2 + hostIdBytes.size +
            8 + 8 +
            REMOTE_P256_PUBLIC_KEY_LENGTH +
            REMOTE_P256_PUBLIC_KEY_LENGTH +
            REMOTE_X25519_PUBLIC_KEY_LENGTH +
            8
        val buffer = ByteBuffer.allocate(totalLen).order(ByteOrder.BIG_ENDIAN)
        buffer.put(HOST_ROTATE_DOMAIN)
        buffer.put(role.tag)
        buffer.put(protocolVersion)
        buffer.putShort(hostIdBytes.size.toShort())
        buffer.put(hostIdBytes)
        buffer.putLong(prevHostKeyEpoch.toLong())
        buffer.putLong(newHostKeyEpoch.toLong())
        buffer.put(prevHostIdentityPubkey)
        buffer.put(newHostIdentityPubkey)
        buffer.put(newHostNoisePubkey)
        buffer.putLong(issuedAtMs.toLong())
        return buffer.array()
    }

    private fun encodeDerInteger(unsigned32: ByteArray): ByteArray {
        var start = 0
        while (start < unsigned32.size - 1 && unsigned32[start] == 0.toByte()) {
            start += 1
        }
        val needsSignZero = (unsigned32[start].toInt() and 0x80) != 0
        val valueLen = (unsigned32.size - start) + if (needsSignZero) 1 else 0
        val out = ByteArray(2 + valueLen)
        out[0] = 0x02.toByte()
        out[1] = valueLen.toByte()
        var dst = 2
        if (needsSignZero) {
            out[dst] = 0.toByte()
            dst += 1
        }
        System.arraycopy(unsigned32, start, out, dst, unsigned32.size - start)
        return out
    }

    private fun readDerInteger(der: ByteArray, offset: Int): Pair<ByteArray, Int> {
        if (offset + 2 > der.size || der[offset] != 0x02.toByte()) {
            throw RemoteContinuityException.InvalidKey("p256_der_integer")
        }
        val len = der[offset + 1].toInt() and 0xFF
        val start = offset + 2
        val end = start + len
        if (len == 0 || end > der.size) {
            throw RemoteContinuityException.InvalidKey("p256_der_integer_len")
        }
        if ((der[start].toInt() and 0x80) != 0) {
            throw RemoteContinuityException.InvalidKey("p256_der_negative")
        }
        if (len > 1 && der[start] == 0.toByte() && (der[start + 1].toInt() and 0x80) == 0) {
            throw RemoteContinuityException.InvalidKey("p256_der_non_minimal")
        }
        return der.copyOfRange(start, end) to end
    }

    internal fun writeFixedUnsigned(value: BigInteger, dest: ByteArray, offset: Int, length: Int) {
        if (value.signum() < 0) {
            throw RemoteContinuityException.InvalidKey("negative_coordinate")
        }
        val raw = value.toByteArray()
        val start = if (raw.size == length + 1 && raw[0] == 0.toByte()) {
            1
        } else if (raw.size <= length) {
            0
        } else {
            throw RemoteContinuityException.InvalidKey("coordinate_overflow")
        }
        val copyLen = raw.size - start
        System.arraycopy(raw, start, dest, offset + (length - copyLen), copyLen)
    }
}

class HostPin(
    val hostId: String,
    val hostKeyEpoch: ULong,
    identityPublicKey: ByteArray,
    noiseStaticPublicKey: ByteArray,
) {
    private val storedIdentityKey: ByteArray
    private val storedNoiseKey: ByteArray

    val identityPublicKey: ByteArray
        get() = storedIdentityKey.copyOf()

    val noiseStaticPublicKey: ByteArray
        get() = storedNoiseKey.copyOf()

    init {
        HostKeyCrypto.validateIdentifier(hostId, "hostId")
        val idCopy = identityPublicKey.copyOf()
        val noiseCopy = noiseStaticPublicKey.copyOf()
        HostKeyCrypto.decodeP256PublicKey(idCopy)
        HostKeyCrypto.validateX25519PublicKey(noiseCopy)
        storedIdentityKey = idCopy
        storedNoiseKey = noiseCopy
    }

    fun matchesIdentityKey(candidate: ByteArray): Boolean =
        MessageDigest.isEqual(storedIdentityKey, candidate)

    fun matchesNoiseKey(candidate: ByteArray): Boolean =
        MessageDigest.isEqual(storedNoiseKey, candidate)
}

class HostKeyRotationCertificate(
    val protocolVersion: Byte,
    val hostId: String,
    val prevHostKeyEpoch: ULong,
    val newHostKeyEpoch: ULong,
    newHostIdentityPubkey: ByteArray,
    newHostNoisePubkey: ByteArray,
    val issuedAtMs: ULong,
    oldKeySignature: ByteArray,
    newKeySignature: ByteArray,
) {
    private val storedNewIdentityKey: ByteArray = newHostIdentityPubkey.copyOf()
    private val storedNewNoiseKey: ByteArray = newHostNoisePubkey.copyOf()
    private val storedOldSignature: ByteArray = oldKeySignature.copyOf()
    private val storedNewSignature: ByteArray = newKeySignature.copyOf()

    val newHostIdentityPubkey: ByteArray
        get() = storedNewIdentityKey.copyOf()

    val newHostNoisePubkey: ByteArray
        get() = storedNewNoiseKey.copyOf()

    val oldKeySignature: ByteArray
        get() = storedOldSignature.copyOf()

    val newKeySignature: ByteArray
        get() = storedNewSignature.copyOf()
}

internal class RemoteMonotonicClock(initialHighWaterMs: Long = 0L) {
    init {
        require(initialHighWaterMs >= 0L)
    }

    var highWaterNowMs: Long = initialHighWaterMs
}

private fun saturatingElapsedMs(nowMs: Long, startMs: Long): Long {
    if (nowMs < 0L || startMs < 0L || nowMs < startMs) {
        return 0L
    }
    return nowMs - startMs
}

class HostKeyPinStore {
    private val attachedToAdapter = AtomicBoolean(false)
    @Volatile
    internal var stateLock: Any = Any()
    internal var onRotationApplied: ((HostPin) -> Unit)? = null
    private var revoked: Boolean = false
    private val pins = LinkedHashMap<String, HostPin>()

    internal fun claimForAdapter(): Boolean = attachedToAdapter.compareAndSet(false, true)

    internal fun releaseAdapterClaim() {
        attachedToAdapter.set(false)
    }

    val isRevoked: Boolean
        get() = synchronized(stateLock) { revoked }

    fun revoke() {
        synchronized(stateLock) {
            revoked = true
            pins.clear()
        }
    }

    fun pinInitial(pin: HostPin) {
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            val existing = pins[pin.hostId]
            if (existing != null) {
                val sameIdentity = existing.matchesIdentityKey(pin.identityPublicKey)
                val sameNoise = existing.matchesNoiseKey(pin.noiseStaticPublicKey)
                if (existing.hostKeyEpoch == pin.hostKeyEpoch && sameIdentity && sameNoise) {
                    return
                }
                throw RemoteContinuityException.HostKeyMismatch("pin_already_exists")
            }
            rejectKeyAliasingLocked(pin.hostId, pin.identityPublicKey, pin.noiseStaticPublicKey)
            pins[pin.hostId] = pin
        }
    }

    fun get(hostId: String): HostPin? = synchronized(stateLock) {
        if (revoked) null else pins[hostId]
    }

    fun verifyDiscoveredHost(
        hostId: String,
        hostKeyEpoch: ULong,
        identityPublicKey: ByteArray,
        noiseStaticPublicKey: ByteArray,
    ) {
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            HostKeyCrypto.validateIdentifier(hostId, "hostId")
            HostKeyCrypto.decodeP256PublicKey(identityPublicKey)
            HostKeyCrypto.validateX25519PublicKey(noiseStaticPublicKey)
            val pin = pins[hostId] ?: throw RemoteContinuityException.HostKeyMismatch("unknown_host")
            if (hostKeyEpoch < pin.hostKeyEpoch) {
                throw RemoteContinuityException.HostEpochDowngrade(pin.hostKeyEpoch, hostKeyEpoch)
            }
            if (hostKeyEpoch != pin.hostKeyEpoch) {
                throw RemoteContinuityException.HostKeyMismatch("epoch_mismatch")
            }
            if (!pin.matchesIdentityKey(identityPublicKey)) {
                throw RemoteContinuityException.HostKeyMismatch("identity_key_mismatch")
            }
            if (!pin.matchesNoiseKey(noiseStaticPublicKey)) {
                throw RemoteContinuityException.HostKeyMismatch("noise_key_mismatch")
            }
        }
    }

    fun applyRotation(cert: HostKeyRotationCertificate): HostPin = synchronized(stateLock) {
        if (revoked) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        HostKeyCrypto.validateIdentifier(cert.hostId, "hostId")
        if (cert.protocolVersion != REMOTE_PROTOCOL_VERSION) {
            throw RemoteContinuityException.HostKeyRotationInvalid("unsupported_version")
        }
        val newIdentityBytes = cert.newHostIdentityPubkey
        val newNoiseBytes = cert.newHostNoisePubkey
        val newIdentityEc = HostKeyCrypto.decodeP256PublicKey(newIdentityBytes)
        HostKeyCrypto.validateX25519PublicKey(newNoiseBytes)
        val oldSig = cert.oldKeySignature
        val newSig = cert.newKeySignature
        if (oldSig.size != REMOTE_P256_SIGNATURE_LENGTH) {
            throw RemoteContinuityException.HostKeyRotationInvalid("old_signature_len")
        }
        if (newSig.size != REMOTE_P256_SIGNATURE_LENGTH) {
            throw RemoteContinuityException.HostKeyRotationInvalid("new_signature_len")
        }

        val pin = pins[cert.hostId] ?: throw RemoteContinuityException.HostKeyMismatch("unknown_host")
        if (cert.prevHostKeyEpoch < pin.hostKeyEpoch) {
            throw RemoteContinuityException.HostEpochDowngrade(pin.hostKeyEpoch, cert.prevHostKeyEpoch)
        }
        if (cert.newHostKeyEpoch <= pin.hostKeyEpoch) {
            throw RemoteContinuityException.HostEpochDowngrade(pin.hostKeyEpoch, cert.newHostKeyEpoch)
        }
        if (cert.prevHostKeyEpoch != pin.hostKeyEpoch) {
            throw RemoteContinuityException.HostKeyRotationInvalid("prev_epoch_mismatch")
        }
        if (pin.hostKeyEpoch == ULong.MAX_VALUE || pin.hostKeyEpoch + 1uL != cert.newHostKeyEpoch) {
            throw RemoteContinuityException.HostKeyRotationInvalid("non_monotonic_epoch")
        }
        if (pin.matchesIdentityKey(newIdentityBytes)) {
            throw RemoteContinuityException.HostKeyRotationInvalid("unchanged_identity_key")
        }
        if (pin.matchesNoiseKey(newNoiseBytes)) {
            throw RemoteContinuityException.HostKeyRotationInvalid("unchanged_noise_key")
        }
        rejectKeyAliasingLocked(cert.hostId, newIdentityBytes, newNoiseBytes)

        val prevIdentityBytes = pin.identityPublicKey
        val prevIdentityEc = HostKeyCrypto.decodeP256PublicKey(prevIdentityBytes)
        val oldTranscript = HostKeyCrypto.rotationTranscript(
            protocolVersion = cert.protocolVersion,
            hostId = cert.hostId,
            prevHostKeyEpoch = cert.prevHostKeyEpoch,
            newHostKeyEpoch = cert.newHostKeyEpoch,
            prevHostIdentityPubkey = prevIdentityBytes,
            newHostIdentityPubkey = newIdentityBytes,
            newHostNoisePubkey = newNoiseBytes,
            issuedAtMs = cert.issuedAtMs,
            role = HostKeyRotationRole.OLD_KEY,
        )
        val newTranscript = HostKeyCrypto.rotationTranscript(
            protocolVersion = cert.protocolVersion,
            hostId = cert.hostId,
            prevHostKeyEpoch = cert.prevHostKeyEpoch,
            newHostKeyEpoch = cert.newHostKeyEpoch,
            prevHostIdentityPubkey = prevIdentityBytes,
            newHostIdentityPubkey = newIdentityBytes,
            newHostNoisePubkey = newNoiseBytes,
            issuedAtMs = cert.issuedAtMs,
            role = HostKeyRotationRole.NEW_KEY,
        )
        if (!HostKeyCrypto.verifyP256RawSignature(prevIdentityEc, oldTranscript, oldSig)) {
            throw RemoteContinuityException.HostKeyRotationInvalid("old_signature_invalid")
        }
        if (!HostKeyCrypto.verifyP256RawSignature(newIdentityEc, newTranscript, newSig)) {
            throw RemoteContinuityException.HostKeyRotationInvalid("new_signature_invalid")
        }
        val nextPin = HostPin(
            hostId = cert.hostId,
            hostKeyEpoch = cert.newHostKeyEpoch,
            identityPublicKey = newIdentityBytes,
            noiseStaticPublicKey = newNoiseBytes,
        )
        pins[cert.hostId] = nextPin
        onRotationApplied?.invoke(nextPin)
        nextPin
    }

    private fun rejectKeyAliasingLocked(
        hostId: String,
        identityPublicKey: ByteArray,
        noiseStaticPublicKey: ByteArray,
    ) {
        for ((otherHostId, otherPin) in pins) {
            if (otherHostId == hostId) continue
            if (otherPin.matchesIdentityKey(identityPublicKey) ||
                otherPin.matchesNoiseKey(noiseStaticPublicKey)
            ) {
                throw RemoteContinuityException.KeyAliasingDetected(otherHostId)
            }
        }
    }
}

enum class RemoteRouteKind {
    RELAY,
    P2P,
    LAN,
}

enum class RemoteRekeyReason {
    TIME_LIMIT_REACHED,
    BYTE_LIMIT_REACHED,
    CLOCK_ROLLBACK,
}

data class RemoteSessionEpochs(
    val hostKeyEpoch: ULong,
    val deviceEpoch: ULong,
    val permissionEpoch: ULong,
)

data class RemoteRouteCandidate(
    val kind: RemoteRouteKind,
    val verifiedHostKeyMatchesPin: Boolean,
    val candidateAuthenticated: Boolean,
    val hostKeyEpoch: ULong,
    val deviceEpoch: ULong,
    val permissionEpoch: ULong,
    val resetsRekeyWindow: Boolean = false,
)

class RemoteRouteController(
    private val lanDwellThresholdMs: Long = REMOTE_DEFAULT_LAN_DWELL_MS,
    private val rekeyAfterMs: Long = REMOTE_DEFAULT_REKEY_AFTER_MS,
    private val rekeyAfterBytes: Long = REMOTE_DEFAULT_REKEY_AFTER_BYTES,
    initialHighWaterMs: Long = 0L,
) {
    init {
        require(lanDwellThresholdMs >= 0L)
        require(rekeyAfterMs > 0L)
        require(rekeyAfterBytes > 0L)
        require(initialHighWaterMs >= 0L)
    }

    private val attachedToAdapter = AtomicBoolean(false)
    @Volatile
    internal var stateLock: Any = Any()
    @Volatile
    internal var clock: RemoteMonotonicClock = RemoteMonotonicClock(initialHighWaterMs)
    internal var onTransportLost: ((Long) -> Unit)? = null
    private var revoked: Boolean = false
    private var nextGeneration: ULong = 0uL
    private var activeGeneration: ULong = 0uL
    private var activeRoute: RemoteRouteKind? = null
    private var activeEpochs: RemoteSessionEpochs? = null
    private var lanStableSinceMs: Long? = null
    private var lanStableNetworkId: Long? = null
    private var sessionStartedAtMs: Long? = null
    private var txBytes: Long = 0L
    private var rxBytes: Long = 0L

    internal fun claimForAdapter(): Boolean = attachedToAdapter.compareAndSet(false, true)

    internal fun releaseAdapterClaim() {
        attachedToAdapter.set(false)
    }

    val currentGeneration: ULong
        get() = synchronized(stateLock) { activeGeneration }

    val currentRoute: RemoteRouteKind?
        get() = synchronized(stateLock) { activeRoute }

    val currentActiveEpochs: RemoteSessionEpochs?
        get() = synchronized(stateLock) { activeEpochs }

    val currentHighWaterMs: Long
        get() = synchronized(stateLock) { clock.highWaterNowMs }

    val isRevoked: Boolean
        get() = synchronized(stateLock) { revoked }

    fun lanDwellMs(nowMs: Long): Long = synchronized(stateLock) {
        val start = lanStableSinceMs ?: return@synchronized 0L
        if (nowMs < 0L || nowMs < clock.highWaterNowMs || nowMs < start) {
            return@synchronized 0L
        }
        saturatingElapsedMs(nowMs, start)
    }

    fun recordNetworkPath(path: RemoteNetworkPath, nowMs: Long): Boolean = synchronized(stateLock) {
        if (revoked) {
            return@synchronized false
        }
        if (nowMs < 0L || nowMs < clock.highWaterNowMs) {
            lanStableSinceMs = null
            lanStableNetworkId = null
            return@synchronized false
        }
        clock.highWaterNowMs = nowMs
        if (path.isLanCandidate) {
            if (lanStableSinceMs == null || lanStableNetworkId != path.networkId) {
                lanStableSinceMs = nowMs
                lanStableNetworkId = path.networkId
            }
        } else {
            lanStableSinceMs = null
            lanStableNetworkId = null
        }
        true
    }

    fun resetLanDwell() {
        synchronized(stateLock) {
            lanStableSinceMs = null
            lanStableNetworkId = null
        }
    }

    fun handleTransportLost(nowMs: Long) {
        val callback = synchronized(stateLock) {
            if (attachedToAdapter.get()) {
                onTransportLost ?: throw IllegalStateException("route_controller_attached_to_adapter")
            } else {
                handleTransportLostLocked(nowMs)
                null
            }
        }
        callback?.invoke(nowMs)
    }

    internal fun handleTransportLostLocked(nowMs: Long) {
        if (nowMs >= 0L && nowMs >= clock.highWaterNowMs) {
            clock.highWaterNowMs = nowMs
        }
        lanStableSinceMs = null
        lanStableNetworkId = null
        activeGeneration = 0uL
        activeRoute = null
        activeEpochs = null
    }

    internal fun invalidateActiveRouteLocked() {
        activeGeneration = 0uL
        activeRoute = null
        activeEpochs = null
    }

    fun trySwitchToCandidate(candidate: RemoteRouteCandidate, nowMs: Long): ULong =
        synchronized(stateLock) {
            if (attachedToAdapter.get()) {
                throw IllegalStateException("route_controller_attached_to_adapter")
            }
            validateAndAdvanceClockForSwitchLocked(nowMs)
            validateCandidateLocked(candidate, nowMs)
            commitSwitchLocked(candidate, nowMs)
        }

    internal fun validateAndAdvanceClockForSwitchLocked(nowMs: Long) {
        if (revoked) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        if (nowMs < 0L || nowMs < clock.highWaterNowMs) {
            lanStableSinceMs = null
            lanStableNetworkId = null
            throw RemoteContinuityException.ClockRollback(nowMs, clock.highWaterNowMs)
        }
        clock.highWaterNowMs = nowMs
    }

    internal fun validateCandidateLocked(candidate: RemoteRouteCandidate, nowMs: Long) {
        if (revoked) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        if (!candidate.verifiedHostKeyMatchesPin) {
            throw RemoteContinuityException.HostKeyMismatch("candidate_unpinned")
        }
        if (!candidate.candidateAuthenticated) {
            throw RemoteContinuityException.HandshakeRequired()
        }
        if (!candidate.resetsRekeyWindow && sessionStartedAtMs != null) {
            val rekeyReason = evaluateRekeyLocked(nowMs)
            if (rekeyReason != null) {
                throw RemoteContinuityException.RekeyRequired(rekeyReason)
            }
        }
        if (candidate.kind == RemoteRouteKind.LAN) {
            val start = lanStableSinceMs
                ?: throw RemoteContinuityException.LanDwellIncomplete(0L, lanDwellThresholdMs)
            if (nowMs < start) {
                lanStableSinceMs = null
                lanStableNetworkId = null
                throw RemoteContinuityException.ClockRollback(nowMs, start)
            }
            val observedDwell = saturatingElapsedMs(nowMs, start)
            if (observedDwell < lanDwellThresholdMs) {
                throw RemoteContinuityException.LanDwellIncomplete(observedDwell, lanDwellThresholdMs)
            }
        }
        if (nextGeneration == ULong.MAX_VALUE) {
            throw RemoteContinuityException.RekeyRequired(RemoteRekeyReason.BYTE_LIMIT_REACHED)
        }
    }

    internal fun commitSwitchLocked(
        candidate: RemoteRouteCandidate,
        nowMs: Long,
        epochs: RemoteSessionEpochs? = null,
    ): ULong {
        nextGeneration += 1uL
        activeGeneration = nextGeneration
        activeRoute = candidate.kind
        activeEpochs = epochs
        if (candidate.resetsRekeyWindow || sessionStartedAtMs == null) {
            sessionStartedAtMs = nowMs
            txBytes = 0L
            rxBytes = 0L
        }
        return activeGeneration
    }

    internal fun validateWriteClockAndRekeyLocked(
        generation: ULong,
        txDeltaBytes: Long,
        nowMs: Long,
    ): Long {
        if (revoked) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        if (activeGeneration == 0uL) {
            throw RemoteContinuityException.RouteUnavailable()
        }
        if (generation != activeGeneration) {
            throw RemoteContinuityException.StaleGeneration(activeGeneration, generation)
        }
        if (nowMs < 0L || nowMs < clock.highWaterNowMs) {
            throw RemoteContinuityException.ClockRollback(nowMs, clock.highWaterNowMs)
        }
        clock.highWaterNowMs = nowMs
        val preCheck = evaluateRekeyLocked(nowMs)
        if (preCheck != null) {
            throw RemoteContinuityException.RekeyRequired(preCheck)
        }
        val candidateTxBytes = saturatingAddNonNegative(txBytes, txDeltaBytes)
        val postCheck = evaluateRekeyLocked(nowMs, txBytesOverride = candidateTxBytes)
        if (postCheck != null) {
            throw RemoteContinuityException.RekeyRequired(postCheck)
        }
        return clock.highWaterNowMs
    }

    internal fun commitWriteBytesLocked(txDeltaBytes: Long) {
        txBytes = saturatingAddNonNegative(txBytes, txDeltaBytes)
    }

    fun validateWrite(generation: ULong, txDeltaBytes: Long = 0L, nowMs: Long) {
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (activeGeneration == 0uL) {
                throw RemoteContinuityException.RouteUnavailable()
            }
            if (generation != activeGeneration) {
                throw RemoteContinuityException.StaleGeneration(activeGeneration, generation)
            }
            if (nowMs < 0L || nowMs < clock.highWaterNowMs) {
                throw RemoteContinuityException.ClockRollback(nowMs, clock.highWaterNowMs)
            }
            clock.highWaterNowMs = nowMs
            val preCheck = evaluateRekeyLocked(nowMs)
            if (preCheck != null) {
                throw RemoteContinuityException.RekeyRequired(preCheck)
            }
            txBytes = saturatingAddNonNegative(txBytes, txDeltaBytes)
            val postCheck = evaluateRekeyLocked(nowMs)
            if (postCheck != null) {
                throw RemoteContinuityException.RekeyRequired(postCheck)
            }
        }
    }

    fun recordReceive(generation: ULong, rxDeltaBytes: Long, nowMs: Long): RemoteRekeyReason? =
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (activeGeneration == 0uL) {
                throw RemoteContinuityException.RouteUnavailable()
            }
            if (generation != activeGeneration) {
                throw RemoteContinuityException.StaleGeneration(activeGeneration, generation)
            }
            if (nowMs < 0L || nowMs < clock.highWaterNowMs) {
                return@synchronized RemoteRekeyReason.CLOCK_ROLLBACK
            }
            clock.highWaterNowMs = nowMs
            rxBytes = saturatingAddNonNegative(rxBytes, rxDeltaBytes)
            evaluateRekeyLocked(nowMs)
        }

    fun evaluateRekey(nowMs: Long): RemoteRekeyReason? = synchronized(stateLock) {
        if (revoked) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        if (nowMs < 0L || nowMs < clock.highWaterNowMs) {
            return@synchronized RemoteRekeyReason.CLOCK_ROLLBACK
        }
        clock.highWaterNowMs = nowMs
        evaluateRekeyLocked(nowMs)
    }

    fun revoke() {
        synchronized(stateLock) {
            revoked = true
            activeGeneration = 0uL
            activeRoute = null
            activeEpochs = null
            lanStableSinceMs = null
            lanStableNetworkId = null
            sessionStartedAtMs = null
            txBytes = 0L
            rxBytes = 0L
        }
    }

    private fun evaluateRekeyLocked(
        nowMs: Long,
        txBytesOverride: Long = txBytes,
        rxBytesOverride: Long = rxBytes,
    ): RemoteRekeyReason? {
        val started = sessionStartedAtMs ?: return null
        if (nowMs < 0L || started < 0L || nowMs < started) {
            return RemoteRekeyReason.CLOCK_ROLLBACK
        }
        val elapsed = saturatingElapsedMs(nowMs, started)
        if (elapsed >= rekeyAfterMs) {
            return RemoteRekeyReason.TIME_LIMIT_REACHED
        }
        if (txBytesOverride >= rekeyAfterBytes || rxBytesOverride >= rekeyAfterBytes) {
            return RemoteRekeyReason.BYTE_LIMIT_REACHED
        }
        return null
    }

    private fun saturatingAddNonNegative(current: Long, delta: Long): Long {
        if (delta < 0L) {
            throw RemoteContinuityException.RekeyRequired(RemoteRekeyReason.BYTE_LIMIT_REACHED)
        }
        return if (current > Long.MAX_VALUE - delta) Long.MAX_VALUE else current + delta
    }
}

data class ResumeTicketBinding(
    val hostId: String,
    val deviceId: String,
    val hostKeyEpoch: ULong,
    val deviceEpoch: ULong,
    val permissionEpoch: ULong,
) {
    init {
        HostKeyCrypto.validateIdentifier(hostId, "hostId")
        HostKeyCrypto.validateIdentifier(deviceId, "deviceId")
    }
}

data class ResumeTicket(
    val ticketId: String,
    val binding: ResumeTicketBinding,
    val issuedAtMs: Long,
    val expiresAtMs: Long,
)

internal data class IssuedTicketSnapshot(
    val instanceId: Long,
    val ticket: ResumeTicket,
) {
    val ticketId: String get() = ticket.ticketId
    val issuedAtMs: Long get() = ticket.issuedAtMs
    val expiresAtMs: Long get() = ticket.expiresAtMs
    val binding: ResumeTicketBinding get() = ticket.binding
}

class ResumeTicketStore(
    private val maxTtlMs: Long = REMOTE_DEFAULT_RESUME_TICKET_TTL_MS,
    private val maxConsumedHistory: Int = REMOTE_DEFAULT_MAX_CONSUMED_TICKETS,
    private val maxActiveTickets: Int = REMOTE_DEFAULT_MAX_ACTIVE_TICKETS,
    initialHighWaterMs: Long = 0L,
    private val persistHighWaterMs: (Long) -> Unit = {},
) {
    init {
        require(maxTtlMs > 0L)
        require(maxConsumedHistory > 0)
        require(maxActiveTickets > 0)
        require(initialHighWaterMs >= 0L)
    }

    private val attachedToAdapter = AtomicBoolean(false)
    @Volatile
    internal var stateLock: Any = Any()
    @Volatile
    internal var clock: RemoteMonotonicClock = RemoteMonotonicClock(initialHighWaterMs)
    internal var authoritativeBindingProvider: (() -> ResumeTicketBinding)? = null
    private val persistLock = Any()
    private var lastPersistedHighWaterMs: Long = initialHighWaterMs
    private var revoked: Boolean = false
    private var nextTicketInstanceId: Long = 0L
    private val activeTickets = LinkedHashMap<String, IssuedTicketSnapshot>()
    private val consumedHistory = LinkedHashMap<String, Long>()

    internal fun claimForAdapter(): Boolean = attachedToAdapter.compareAndSet(false, true)

    internal fun releaseAdapterClaim() {
        attachedToAdapter.set(false)
    }

    val currentHighWaterMs: Long
        get() = synchronized(stateLock) { clock.highWaterNowMs }

    val activeCount: Int
        get() = synchronized(stateLock) { activeTickets.size }

    val consumedCount: Int
        get() = synchronized(stateLock) { consumedHistory.size }

    val isRevoked: Boolean
        get() = synchronized(stateLock) { revoked }

    fun revoke() {
        synchronized(stateLock) {
            revoked = true
            activeTickets.clear()
            consumedHistory.clear()
        }
    }

    internal fun revokeActiveTicketsLocked() {
        activeTickets.clear()
    }

    fun revokeActiveTickets() {
        synchronized(stateLock) {
            activeTickets.clear()
        }
    }

    internal fun flushHighWater(candidateWatermark: Long?) {
        if (candidateWatermark == null) {
            return
        }
        synchronized(persistLock) {
            val toPersist = maxOf(lastPersistedHighWaterMs, candidateWatermark)
            persistHighWaterMs(toPersist)
            lastPersistedHighWaterMs = toPersist
        }
    }

    fun issue(ticket: ResumeTicket, nowMs: Long) {
        var persistedNow: Long? = null
        var pendingError: RemoteContinuityException? = null
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            HostKeyCrypto.validateIdentifier(ticket.ticketId, "ticketId")
            val rollback = advanceClockLocked(nowMs)
            persistedNow = clock.highWaterNowMs
            if (rollback != null) {
                pendingError = rollback
            } else {
                try {
                    validateIssueLocked(ticket, persistedNow!!)
                } catch (ex: RemoteContinuityException) {
                    pendingError = ex
                }
            }
        }
        flushHighWater(persistedNow)
        pendingError?.let { throw it }
        var confirmedWatermark = persistedNow!!
        while (true) {
            var nextWatermarkToFlush: Long? = null
            val committed = synchronized(stateLock) {
                val currentNow = clock.highWaterNowMs
                validateIssueLocked(ticket, currentNow)
                if (currentNow > confirmedWatermark) {
                    nextWatermarkToFlush = currentNow
                    null
                } else {
                    commitIssueLocked(ticket)
                    true
                }
            }
            if (committed != null) {
                return
            }
            val flushTarget = nextWatermarkToFlush!!
            flushHighWater(flushTarget)
            confirmedWatermark = flushTarget
        }
    }

    internal fun validateIssueLocked(ticket: ResumeTicket, effectiveNow: Long) {
        if (revoked) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        HostKeyCrypto.validateIdentifier(ticket.ticketId, "ticketId")
        validateTicketWindowLocked(ticket, effectiveNow)
        if (ticket.ticketId in consumedHistory || ticket.ticketId in activeTickets) {
            throw RemoteContinuityException.TicketAlreadyConsumed()
        }
        pruneExpiredActiveLocked(effectiveNow)
        if (activeTickets.size >= maxActiveTickets) {
            throw RemoteContinuityException.TicketCapacityExceeded()
        }
        if (nextTicketInstanceId == Long.MAX_VALUE) {
            throw RemoteContinuityException.TicketCapacityExceeded()
        }
    }

    internal fun commitIssueLocked(ticket: ResumeTicket) {
        nextTicketInstanceId += 1L
        activeTickets[ticket.ticketId] = IssuedTicketSnapshot(
            instanceId = nextTicketInstanceId,
            ticket = ticket,
        )
    }

    fun consume(
        ticketId: String,
        expectedBinding: ResumeTicketBinding,
        newNoiseHandshakeCompleted: Boolean,
        containsZeroRttBusinessWrite: Boolean = false,
        nowMs: Long,
    ): ResumeTicket {
        var persistedNow: Long? = null
        var pendingError: RemoteContinuityException? = null
        var verifiedSnapshot: IssuedTicketSnapshot? = null
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            HostKeyCrypto.validateIdentifier(ticketId, "ticketId")
            val rollback = advanceClockLocked(nowMs)
            persistedNow = clock.highWaterNowMs
            if (rollback != null) {
                pendingError = rollback
            } else {
                try {
                    verifiedSnapshot = validateConsumeLocked(
                        ticketId = ticketId,
                        fallbackBinding = expectedBinding,
                        newNoiseHandshakeCompleted = newNoiseHandshakeCompleted,
                        containsZeroRttBusinessWrite = containsZeroRttBusinessWrite,
                        effectiveNow = persistedNow!!,
                    )
                } catch (ex: RemoteContinuityException) {
                    pendingError = ex
                }
            }
        }
        flushHighWater(persistedNow)
        pendingError?.let { throw it }
        val expectedSnapshot = verifiedSnapshot ?: throw RemoteContinuityException.TicketNotFound()
        var confirmedWatermark = persistedNow!!
        while (true) {
            var nextWatermarkToFlush: Long? = null
            val committed = synchronized(stateLock) {
                val currentNow = clock.highWaterNowMs
                val snapshot = validateConsumeLocked(
                    ticketId = ticketId,
                    fallbackBinding = expectedBinding,
                    newNoiseHandshakeCompleted = newNoiseHandshakeCompleted,
                    containsZeroRttBusinessWrite = containsZeroRttBusinessWrite,
                    effectiveNow = currentNow,
                    expectedSnapshot = expectedSnapshot,
                )
                if (currentNow > confirmedWatermark) {
                    nextWatermarkToFlush = currentNow
                    null
                } else {
                    commitConsumeLocked(snapshot)
                    snapshot
                }
            }
            if (committed != null) {
                return committed.ticket
            }
            val flushTarget = nextWatermarkToFlush!!
            flushHighWater(flushTarget)
            confirmedWatermark = flushTarget
        }
    }

    internal fun advanceClockLocked(nowMs: Long): RemoteContinuityException.ClockRollback? {
        if (nowMs < 0L || nowMs < clock.highWaterNowMs) {
            return RemoteContinuityException.ClockRollback(nowMs, clock.highWaterNowMs)
        }
        clock.highWaterNowMs = nowMs
        return null
    }

    internal fun validateConsumeLocked(
        ticketId: String,
        fallbackBinding: ResumeTicketBinding?,
        newNoiseHandshakeCompleted: Boolean,
        containsZeroRttBusinessWrite: Boolean,
        effectiveNow: Long,
        expectedSnapshot: IssuedTicketSnapshot? = null,
    ): IssuedTicketSnapshot {
        if (revoked) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        if (containsZeroRttBusinessWrite) {
            throw RemoteContinuityException.ZeroRttBusinessWriteDenied()
        }
        if (!newNoiseHandshakeCompleted) {
            throw RemoteContinuityException.HandshakeRequired()
        }
        if (ticketId in consumedHistory) {
            throw RemoteContinuityException.TicketAlreadyConsumed()
        }
        val snapshot = activeTickets[ticketId]
            ?: throw RemoteContinuityException.TicketNotFound()
        if (expectedSnapshot != null) {
            validateTicketSnapshotUnchangedLocked(expectedSnapshot, snapshot)
        }
        val ticket = snapshot.ticket
        val authoritative = authoritativeBindingProvider?.invoke()
            ?: fallbackBinding
            ?: throw RemoteContinuityException.TicketBindingMismatch("authoritative_binding_unset")
        if (ticket.binding.hostId != authoritative.hostId) {
            throw RemoteContinuityException.TicketBindingMismatch("hostId")
        }
        if (ticket.binding.deviceId != authoritative.deviceId) {
            throw RemoteContinuityException.TicketBindingMismatch("deviceId")
        }
        if (ticket.binding.hostKeyEpoch != authoritative.hostKeyEpoch) {
            throw RemoteContinuityException.TicketBindingMismatch("hostKeyEpoch")
        }
        if (ticket.binding.deviceEpoch != authoritative.deviceEpoch) {
            throw RemoteContinuityException.TicketBindingMismatch("deviceEpoch")
        }
        if (ticket.binding.permissionEpoch != authoritative.permissionEpoch) {
            throw RemoteContinuityException.TicketBindingMismatch("permissionEpoch")
        }
        try {
            validateTicketWindowLocked(ticket, effectiveNow)
        } catch (ex: RemoteContinuityException.TicketExpired) {
            if (effectiveNow >= ticket.expiresAtMs || ticket.expiresAtMs <= ticket.issuedAtMs || ticket.issuedAtMs > effectiveNow) {
                activeTickets.remove(ticketId)
            }
            throw ex
        }
        pruneExpiredConsumedLocked(effectiveNow)
        if (consumedHistory.size >= maxConsumedHistory) {
            throw RemoteContinuityException.TicketCapacityExceeded()
        }
        return snapshot
    }

    internal fun commitConsumeLocked(snapshot: IssuedTicketSnapshot) {
        val current = activeTickets[snapshot.ticketId]
            ?: throw RemoteContinuityException.TicketNotFound()
        validateTicketSnapshotUnchangedLocked(snapshot, current)
        activeTickets.remove(snapshot.ticketId)
        consumedHistory[snapshot.ticketId] = snapshot.expiresAtMs
    }

    private fun validateTicketSnapshotUnchangedLocked(
        expected: IssuedTicketSnapshot,
        current: IssuedTicketSnapshot,
    ) {
        if (current.instanceId != expected.instanceId ||
            current.ticketId != expected.ticketId ||
            current.issuedAtMs != expected.issuedAtMs ||
            current.expiresAtMs != expected.expiresAtMs ||
            current.binding != expected.binding
        ) {
            throw RemoteContinuityException.TicketNotFound()
        }
    }

    fun assertZeroRttWriteBlocked(
        isZeroRtt: Boolean,
        newNoiseHandshakeCompleted: Boolean,
    ) {
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
        }
        if (isZeroRtt) {
            throw RemoteContinuityException.ZeroRttBusinessWriteDenied()
        }
        if (!newNoiseHandshakeCompleted) {
            throw RemoteContinuityException.HandshakeRequired()
        }
    }

    fun clearAll() {
        synchronized(stateLock) {
            activeTickets.clear()
            pruneExpiredConsumedLocked(clock.highWaterNowMs)
        }
    }

    private fun validateTicketWindowLocked(ticket: ResumeTicket, effectiveNow: Long) {
        if (ticket.issuedAtMs < 0L || ticket.expiresAtMs <= ticket.issuedAtMs) {
            throw RemoteContinuityException.TicketExpired()
        }
        if (ticket.issuedAtMs > effectiveNow || effectiveNow >= ticket.expiresAtMs) {
            throw RemoteContinuityException.TicketExpired()
        }
        if (ticket.expiresAtMs - ticket.issuedAtMs > maxTtlMs) {
            throw RemoteContinuityException.TicketExpired()
        }
        if (ticket.expiresAtMs - effectiveNow > maxTtlMs) {
            throw RemoteContinuityException.TicketExpired()
        }
    }

    private fun pruneExpiredActiveLocked(nowMs: Long) {
        val iterator = activeTickets.entries.iterator()
        while (iterator.hasNext()) {
            if (iterator.next().value.expiresAtMs <= nowMs) {
                iterator.remove()
            }
        }
    }

    private fun pruneExpiredConsumedLocked(nowMs: Long) {
        val iterator = consumedHistory.entries.iterator()
        while (iterator.hasNext()) {
            if (iterator.next().value <= nowMs) {
                iterator.remove()
            }
        }
    }
}

data class ParsedEventCursor(
    val globalSeq: ULong,
    val runSeq: ULong? = null,
)

data class StoredStreamCursor(
    val streamKey: String,
    val globalSeq: ULong,
    val runSeq: ULong?,
    val permissionEpoch: ULong,
    val scope: String,
    val projectId: String?,
)

class RemoteCursorStore(
    initialScope: String = "mobile:readonly",
    initialPermissionEpoch: ULong = 0uL,
    initialAllowedProjectIds: Set<String> = emptySet(),
) {
    private val attachedToAdapter = AtomicBoolean(false)
    @Volatile
    internal var stateLock: Any = Any()
    internal var onPermissionChanged: ((ULong, Boolean) -> Unit)? = null
    private var revoked: Boolean = false
    private var currentScope: String = initialScope
    private var currentPermissionEpoch: ULong = initialPermissionEpoch
    private var allowedProjectIds: Set<String> = initialAllowedProjectIds.toSet()
    private var requiresPermissionRecheck: Boolean = false
    private val cursors = LinkedHashMap<String, StoredStreamCursor>()

    internal fun claimForAdapter(): Boolean = attachedToAdapter.compareAndSet(false, true)

    internal fun releaseAdapterClaim() {
        attachedToAdapter.set(false)
    }

    internal fun syncInitialPermissionEpochLocked(epoch: ULong) {
        if (epoch < currentPermissionEpoch) {
            throw RemoteContinuityException.PermissionEpochMismatch(currentPermissionEpoch, epoch)
        }
        if (epoch > currentPermissionEpoch) {
            currentPermissionEpoch = epoch
            var removedAny = false
            val iterator = cursors.entries.iterator()
            while (iterator.hasNext()) {
                if (iterator.next().value.permissionEpoch != currentPermissionEpoch) {
                    iterator.remove()
                    removedAny = true
                }
            }
            if (removedAny) {
                requiresPermissionRecheck = true
            }
        }
    }

    val isRevoked: Boolean
        get() = synchronized(stateLock) { revoked }

    val isPermissionRecheckRequired: Boolean
        get() = synchronized(stateLock) { requiresPermissionRecheck }

    val permissionEpoch: ULong
        get() = synchronized(stateLock) { currentPermissionEpoch }

    val scope: String
        get() = synchronized(stateLock) { currentScope }

    fun revoke() {
        synchronized(stateLock) {
            revoked = true
            requiresPermissionRecheck = true
            cursors.clear()
        }
    }

    fun saveCursor(
        streamKey: String,
        globalSeq: ULong,
        runSeq: ULong? = null,
        eventPermissionEpoch: ULong,
        projectId: String? = null,
    ) {
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            validateStreamKey(streamKey)
            if (requiresPermissionRecheck) {
                throw RemoteContinuityException.PermissionRecheckRequired()
            }
            if (eventPermissionEpoch != currentPermissionEpoch) {
                throw RemoteContinuityException.PermissionEpochMismatch(currentPermissionEpoch, eventPermissionEpoch)
            }
            if (projectId != null && projectId !in allowedProjectIds) {
                throw RemoteContinuityException.PermissionRecheckRequired()
            }
            val existing = cursors[streamKey]
            if (existing != null) {
                if (globalSeq < existing.globalSeq) {
                    throw RemoteContinuityException.CursorSequenceRegression("globalSeq", existing.globalSeq, globalSeq)
                }
                if (existing.runSeq != null) {
                    if (runSeq == null) {
                        throw RemoteContinuityException.CursorSequenceRegression("runSeq", existing.runSeq, 0uL)
                    }
                    if (runSeq < existing.runSeq) {
                        throw RemoteContinuityException.CursorSequenceRegression("runSeq", existing.runSeq, runSeq)
                    }
                }
            }
            cursors[streamKey] = StoredStreamCursor(
                streamKey = streamKey,
                globalSeq = globalSeq,
                runSeq = runSeq,
                permissionEpoch = eventPermissionEpoch,
                scope = currentScope,
                projectId = projectId,
            )
        }
    }

    fun saveLastEventId(
        streamKey: String,
        rawLastEventId: String,
        eventPermissionEpoch: ULong,
        projectId: String? = null,
    ) {
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            val parsed = parseLastEventId(rawLastEventId)
            saveCursor(
                streamKey = streamKey,
                globalSeq = parsed.globalSeq,
                runSeq = parsed.runSeq,
                eventPermissionEpoch = eventPermissionEpoch,
                projectId = projectId,
            )
        }
    }

    fun getCursor(streamKey: String): StoredStreamCursor? = synchronized(stateLock) {
        if (revoked) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        validateStreamKey(streamKey)
        if (requiresPermissionRecheck) {
            throw RemoteContinuityException.PermissionRecheckRequired()
        }
        val cursor = cursors[streamKey] ?: return@synchronized null
        if (cursor.permissionEpoch != currentPermissionEpoch) {
            throw RemoteContinuityException.PermissionEpochMismatch(currentPermissionEpoch, cursor.permissionEpoch)
        }
        if (cursor.scope != currentScope) {
            throw RemoteContinuityException.PermissionRecheckRequired()
        }
        if (cursor.projectId != null && cursor.projectId !in allowedProjectIds) {
            throw RemoteContinuityException.PermissionRecheckRequired()
        }
        cursor
    }

    fun handlePermissionChanged(
        newScope: String,
        newPermissionEpoch: ULong,
        newAllowedProjectIds: Set<String>,
    ) {
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (newPermissionEpoch < currentPermissionEpoch) {
                requiresPermissionRecheck = true
                cursors.clear()
                onPermissionChanged?.invoke(currentPermissionEpoch, true)
                throw RemoteContinuityException.PermissionEpochMismatch(currentPermissionEpoch, newPermissionEpoch)
            }
            val nextProjects = newAllowedProjectIds.toSet()
            val changed = newScope != currentScope ||
                newPermissionEpoch != currentPermissionEpoch ||
                nextProjects != allowedProjectIds
            if (changed) {
                currentScope = newScope
                currentPermissionEpoch = newPermissionEpoch
                allowedProjectIds = nextProjects
                requiresPermissionRecheck = true
                val iterator = cursors.entries.iterator()
                while (iterator.hasNext()) {
                    val entry = iterator.next().value
                    val projectInvalid = entry.projectId != null && entry.projectId !in allowedProjectIds
                    if (entry.permissionEpoch != currentPermissionEpoch ||
                        entry.scope != currentScope ||
                        projectInvalid
                    ) {
                        iterator.remove()
                    }
                }
                onPermissionChanged?.invoke(currentPermissionEpoch, true)
            }
        }
    }

    internal fun handlePermissionChangedKeepingProjectsLocked(
        newScope: String,
        newPermissionEpoch: ULong,
        newAllowedProjectIds: Set<String>?,
    ) {
        handlePermissionChanged(
            newScope = newScope,
            newPermissionEpoch = newPermissionEpoch,
            newAllowedProjectIds = newAllowedProjectIds ?: allowedProjectIds,
        )
    }

    fun completePermissionRecheck(verifiedPermissionEpoch: ULong) {
        synchronized(stateLock) {
            if (revoked) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (verifiedPermissionEpoch != currentPermissionEpoch) {
                throw RemoteContinuityException.PermissionEpochMismatch(currentPermissionEpoch, verifiedPermissionEpoch)
            }
            val iterator = cursors.entries.iterator()
            while (iterator.hasNext()) {
                val entry = iterator.next().value
                val projectInvalid = entry.projectId != null && entry.projectId !in allowedProjectIds
                if (entry.permissionEpoch != currentPermissionEpoch ||
                    entry.scope != currentScope ||
                    projectInvalid
                ) {
                    iterator.remove()
                }
            }
            requiresPermissionRecheck = false
        }
    }

    fun clearAll() {
        synchronized(stateLock) {
            cursors.clear()
        }
    }

    val size: Int
        get() = synchronized(stateLock) { cursors.size }

    private fun validateStreamKey(streamKey: String) {
        if (streamKey.isEmpty() || streamKey.length > REMOTE_MAX_ID_LENGTH) {
            throw RemoteContinuityException.InvalidCursorFormat(streamKey)
        }
        for (ch in streamKey) {
            if (ch.code < 0x20 || ch.code == 0x7F) {
                throw RemoteContinuityException.InvalidCursorFormat(streamKey)
            }
        }
    }

    companion object {
        fun parseLastEventId(raw: String): ParsedEventCursor {
            if (raw.isEmpty()) {
                throw RemoteContinuityException.InvalidCursorFormat(raw)
            }
            for (ch in raw) {
                if (ch == '\n' || ch == '\r' || ch == '\u0000' || ch == ' ' || ch == '\t') {
                    throw RemoteContinuityException.InvalidCursorFormat(raw)
                }
            }
            val parts = raw.split(',')
            return when (parts.size) {
                1 -> {
                    val part = parts[0]
                    if (!part.startsWith("g:")) {
                        throw RemoteContinuityException.InvalidCursorFormat(raw)
                    }
                    ParsedEventCursor(globalSeq = parseAsciiULong(part.substring(2), raw))
                }
                2 -> {
                    val runPart = parts[0]
                    val globalPart = parts[1]
                    if (!runPart.startsWith("r:") || !globalPart.startsWith("g:")) {
                        throw RemoteContinuityException.InvalidCursorFormat(raw)
                    }
                    ParsedEventCursor(
                        globalSeq = parseAsciiULong(globalPart.substring(2), raw),
                        runSeq = parseAsciiULong(runPart.substring(2), raw),
                    )
                }
                else -> throw RemoteContinuityException.InvalidCursorFormat(raw)
            }
        }

        fun formatAgUiLastEventId(runSeq: ULong, globalSeq: ULong): String = "r:$runSeq,g:$globalSeq"

        fun formatComputerLastEventId(globalSeq: ULong): String = "g:$globalSeq"

        private fun parseAsciiULong(digits: String, raw: String): ULong {
            if (digits.isEmpty()) {
                throw RemoteContinuityException.InvalidCursorFormat(raw)
            }
            var acc = 0uL
            for (ch in digits) {
                if (ch !in '0'..'9') {
                    throw RemoteContinuityException.InvalidCursorFormat(raw)
                }
                val digit = (ch - '0').toULong()
                if (acc > (ULong.MAX_VALUE - digit) / 10uL) {
                    throw RemoteContinuityException.InvalidCursorFormat(raw)
                }
                acc = acc * 10uL + digit
            }
            return acc
        }
    }
}

enum class RemoteOperationKind {
    READ,
    MESSAGE_SEND,
    ABORT,
    APPROVE,
    AGENT_RUN,
    GIT_COMMIT,
    GIT_PUSH,
    DEVICE_ENROLL,
    DEVICE_REVOKE,
    SETTINGS_WRITE,
}

object RemoteRetryPolicy {
    fun canAutoRetry(
        operation: RemoteOperationKind,
        clientMessageId: String? = null,
    ): Boolean = when (operation) {
        RemoteOperationKind.READ -> true
        RemoteOperationKind.MESSAGE_SEND -> isValidClientMessageId(clientMessageId)
        RemoteOperationKind.ABORT,
        RemoteOperationKind.APPROVE,
        RemoteOperationKind.AGENT_RUN,
        RemoteOperationKind.GIT_COMMIT,
        RemoteOperationKind.GIT_PUSH,
        RemoteOperationKind.DEVICE_ENROLL,
        RemoteOperationKind.DEVICE_REVOKE,
        RemoteOperationKind.SETTINGS_WRITE,
        -> false
    }

    private fun isValidClientMessageId(clientMessageId: String?): Boolean {
        if (clientMessageId.isNullOrBlank()) {
            return false
        }
        return clientMessageId.none { it.code < 0x20 || it.code == 0x7F }
    }
}

class RemoteContinuityAdapter(
    val isEncryptedRemoteEnabled: Boolean = false,
    val pinStore: HostKeyPinStore = HostKeyPinStore(),
    val routeController: RemoteRouteController = RemoteRouteController(),
    val ticketStore: ResumeTicketStore = ResumeTicketStore(),
    val cursorStore: RemoteCursorStore = RemoteCursorStore(),
    pathProvider: RemoteNetworkPathProvider? = null,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
    private val onUserAbort: () -> Unit = {},
    initialHostId: String? = null,
    initialDeviceId: String? = null,
    initialHostKeyEpoch: ULong = 0uL,
    initialDeviceEpoch: ULong = 0uL,
    initialPermissionEpoch: ULong = cursorStore.permissionEpoch,
    initialHighWaterMs: Long = 0L,
) : Closeable {

    private val lock = Any()
    private val sharedClock: RemoteMonotonicClock
    private var deviceTrustState: DeviceTrustState = DeviceTrustState.PINNED
    private var userJobState: UserJobState = UserJobState.IDLE
    private var logicalSessionState: LogicalSessionState = LogicalSessionState.DISCONNECTED
    private var physicalSocketState: PhysicalSocketState = PhysicalSocketState.DOWN
    private var boundHostId: String? = initialHostId
    private var boundDeviceId: String? = initialDeviceId
    private var currentHostKeyEpoch: ULong = initialHostKeyEpoch
    private var currentDeviceEpoch: ULong = initialDeviceEpoch
    private var currentPermissionEpoch: ULong = initialPermissionEpoch
    private var activeSessionEpochs: RemoteSessionEpochs? = null
    private var disconnectRevision: Long = 0L
    private val jobBookmarks = LinkedHashMap<String, String>()

    init {
        require(initialHighWaterMs >= 0L)
        if (initialHostId != null) {
            HostKeyCrypto.validateIdentifier(initialHostId, "hostId")
        }
        if (initialDeviceId != null) {
            HostKeyCrypto.validateIdentifier(initialDeviceId, "deviceId")
        }
        var claimedPin = false
        var claimedRoute = false
        var claimedTicket = false
        var claimedCursor = false
        try {
            if (!pinStore.claimForAdapter()) {
                throw IllegalStateException("store_already_attached:pinStore")
            }
            claimedPin = true
            if (!routeController.claimForAdapter()) {
                throw IllegalStateException("store_already_attached:routeController")
            }
            claimedRoute = true
            if (!ticketStore.claimForAdapter()) {
                throw IllegalStateException("store_already_attached:ticketStore")
            }
            claimedTicket = true
            if (!cursorStore.claimForAdapter()) {
                throw IllegalStateException("store_already_attached:cursorStore")
            }
            claimedCursor = true
            synchronized(cursorStore.stateLock) {
                cursorStore.syncInitialPermissionEpochLocked(initialPermissionEpoch)
            }
            val mergedHighWater = maxOf(
                initialHighWaterMs,
                routeController.currentHighWaterMs,
                ticketStore.currentHighWaterMs,
            )
            sharedClock = RemoteMonotonicClock(mergedHighWater)
            pinStore.stateLock = lock
            routeController.stateLock = lock
            ticketStore.stateLock = lock
            cursorStore.stateLock = lock
            routeController.clock = sharedClock
            ticketStore.clock = sharedClock
            val pinnedEpoch = initialHostId?.let { pinStore.get(it)?.hostKeyEpoch }
            if (pinnedEpoch != null && pinnedEpoch > currentHostKeyEpoch) {
                currentHostKeyEpoch = pinnedEpoch
            }
            pinStore.onRotationApplied = { rotatedPin ->
                if (boundHostId == rotatedPin.hostId) {
                    if (rotatedPin.hostKeyEpoch > currentHostKeyEpoch) {
                        currentHostKeyEpoch = rotatedPin.hostKeyEpoch
                    }
                    invalidateSessionAndTicketsLocked()
                }
            }
            cursorStore.onPermissionChanged = { epoch, changed ->
                currentPermissionEpoch = epoch
                if (changed) {
                    invalidateSessionAndTicketsLocked()
                }
            }
            ticketStore.authoritativeBindingProvider = {
                currentBindingLocked()
            }
            routeController.onTransportLost = { nowMs ->
                disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = nowMs)
            }
        } catch (t: Throwable) {
            routeController.onTransportLost = null
            if (claimedCursor) cursorStore.releaseAdapterClaim()
            if (claimedTicket) ticketStore.releaseAdapterClaim()
            if (claimedRoute) routeController.releaseAdapterClaim()
            if (claimedPin) pinStore.releaseAdapterClaim()
            throw t
        }
    }

    val observer: EncryptedRemoteNetworkObserver? = pathProvider?.let { provider ->
        EncryptedRemoteNetworkObserver(
            provider = provider,
            isStartAllowed = {
                synchronized(lock) {
                    isEncryptedRemoteEnabled && deviceTrustState != DeviceTrustState.REVOKED
                }
            },
            onStopped = {
                routeController.resetLanDwell()
            },
            onPathEvent = { path ->
                handleObservedNetworkPath(path)
            },
        )
    }

    val trustState: DeviceTrustState
        get() = synchronized(lock) { deviceTrustState }

    val jobState: UserJobState
        get() = synchronized(lock) { userJobState }

    val sessionState: LogicalSessionState
        get() = synchronized(lock) { logicalSessionState }

    val socketState: PhysicalSocketState
        get() = synchronized(lock) { physicalSocketState }

    val hostId: String?
        get() = synchronized(lock) { boundHostId }

    val deviceId: String?
        get() = synchronized(lock) { boundDeviceId }

    val hostKeyEpoch: ULong
        get() = synchronized(lock) { effectiveHostKeyEpochLocked() }

    val deviceEpoch: ULong
        get() = synchronized(lock) { currentDeviceEpoch }

    val permissionEpoch: ULong
        get() = synchronized(lock) { currentPermissionEpoch }

    val currentHighWaterMs: Long
        get() = synchronized(lock) { sharedClock.highWaterNowMs }

    fun currentBinding(): ResumeTicketBinding = synchronized(lock) {
        if (deviceTrustState == DeviceTrustState.REVOKED) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        currentBindingLocked()
    }

    fun start(): Boolean {
        synchronized(lock) {
            if (deviceTrustState == DeviceTrustState.REVOKED) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (!isEncryptedRemoteEnabled) {
                throw RemoteContinuityException.Disabled()
            }
        }
        return observer?.start() ?: false
    }

    fun stop() {
        try {
            observer?.stop()
        } finally {
            routeController.resetLanDwell()
        }
    }

    fun markJobRunning(jobId: String, bookmark: String) {
        synchronized(lock) {
            if (deviceTrustState == DeviceTrustState.REVOKED) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (!isEncryptedRemoteEnabled) {
                throw RemoteContinuityException.Disabled()
            }
            userJobState = UserJobState.RUNNING
            jobBookmarks[jobId] = bookmark
        }
    }

    fun getJobBookmark(jobId: String): String? = synchronized(lock) { jobBookmarks[jobId] }

    fun updateHostKeyEpoch(newHostKeyEpoch: ULong) {
        synchronized(lock) {
            requireEnabledAndActiveLocked()
            val effective = effectiveHostKeyEpochLocked()
            if (newHostKeyEpoch < effective) {
                throw RemoteContinuityException.HostEpochDowngrade(effective, newHostKeyEpoch)
            }
            if (newHostKeyEpoch > currentHostKeyEpoch) {
                currentHostKeyEpoch = newHostKeyEpoch
                invalidateSessionAndTicketsLocked()
            }
        }
    }

    fun updateDeviceEpoch(newDeviceEpoch: ULong) {
        synchronized(lock) {
            requireEnabledAndActiveLocked()
            if (newDeviceEpoch < currentDeviceEpoch) {
                throw RemoteContinuityException.TicketBindingMismatch("deviceEpoch")
            }
            if (newDeviceEpoch > currentDeviceEpoch) {
                currentDeviceEpoch = newDeviceEpoch
                invalidateSessionAndTicketsLocked()
            }
        }
    }

    fun updatePermissionEpoch(
        newScope: String = cursorStore.scope,
        newPermissionEpoch: ULong,
        newAllowedProjectIds: Set<String>? = null,
    ) {
        synchronized(lock) {
            requireEnabledAndActiveLocked()
            if (newPermissionEpoch <= currentPermissionEpoch) {
                throw RemoteContinuityException.PermissionEpochMismatch(currentPermissionEpoch, newPermissionEpoch)
            }
            cursorStore.handlePermissionChangedKeepingProjectsLocked(
                newScope = newScope,
                newPermissionEpoch = newPermissionEpoch,
                newAllowedProjectIds = newAllowedProjectIds,
            )
        }
    }

    fun completePermissionRecheck(verifiedPermissionEpoch: ULong) {
        synchronized(lock) {
            requireEnabledAndActiveLocked()
            cursorStore.completePermissionRecheck(verifiedPermissionEpoch)
        }
    }

    fun issueResumeTicket(
        ticketId: String,
        ttlMs: Long = REMOTE_DEFAULT_RESUME_TICKET_TTL_MS,
        nowMs: Long = clockMs(),
    ): ResumeTicket {
        require(ttlMs > 0L)
        HostKeyCrypto.validateIdentifier(ticketId, "ticketId")
        var persistedNow: Long? = null
        var pendingError: RemoteContinuityException? = null
        var initialDisconnectRevision: Long = 0L
        val candidateTicket = synchronized(lock) {
            requireEnabledAndActiveLocked()
            if (cursorStore.isPermissionRecheckRequired) {
                throw RemoteContinuityException.PermissionRecheckRequired()
            }
            if (disconnectRevision == Long.MAX_VALUE) {
                throw RemoteContinuityException.RouteUnavailable()
            }
            val rollback = ticketStore.advanceClockLocked(nowMs)
            persistedNow = sharedClock.highWaterNowMs
            if (rollback != null) {
                pendingError = rollback
                return@synchronized null
            }
            val effectiveNow = sharedClock.highWaterNowMs
            if (effectiveNow > Long.MAX_VALUE - ttlMs) {
                pendingError = RemoteContinuityException.TicketExpired()
                return@synchronized null
            }
            try {
                val binding = currentBindingLocked()
                val ticket = ResumeTicket(
                    ticketId = ticketId,
                    binding = binding,
                    issuedAtMs = effectiveNow,
                    expiresAtMs = effectiveNow + ttlMs,
                )
                ticketStore.validateIssueLocked(ticket, effectiveNow)
                initialDisconnectRevision = disconnectRevision
                ticket
            } catch (ex: RemoteContinuityException) {
                persistedNow = sharedClock.highWaterNowMs
                pendingError = ex
                null
            }
        }
        ticketStore.flushHighWater(persistedNow)
        pendingError?.let { throw it }
        val ticket = candidateTicket ?: throw RemoteContinuityException.TicketExpired()
        var confirmedWatermark = persistedNow!!
        while (true) {
            var nextWatermarkToFlush: Long? = null
            val committed = synchronized(lock) {
                requireEnabledAndActiveLocked()
                if (cursorStore.isPermissionRecheckRequired) {
                    throw RemoteContinuityException.PermissionRecheckRequired()
                }
                if (disconnectRevision != initialDisconnectRevision) {
                    throw RemoteContinuityException.RouteUnavailable()
                }
                validateBindingMatchesLocked(ticket.binding)
                val commitNow = sharedClock.highWaterNowMs
                ticketStore.validateIssueLocked(ticket, commitNow)
                if (commitNow > confirmedWatermark) {
                    nextWatermarkToFlush = commitNow
                    null
                } else {
                    ticketStore.commitIssueLocked(ticket)
                    ticket
                }
            }
            if (committed != null) {
                return committed
            }
            val flushTarget = nextWatermarkToFlush!!
            ticketStore.flushHighWater(flushTarget)
            confirmedWatermark = flushTarget
        }
    }

    fun activateSession(candidate: RemoteRouteCandidate, nowMs: Long = clockMs()): ULong =
        cutover(candidate, nowMs)

    fun cutover(candidate: RemoteRouteCandidate, nowMs: Long = clockMs()): ULong {
        var persistedNow: Long? = null
        var pendingError: RemoteContinuityException? = null
        var initialDisconnectRevision: Long = 0L
        synchronized(lock) {
            if (deviceTrustState == DeviceTrustState.REVOKED) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (!isEncryptedRemoteEnabled) {
                throw RemoteContinuityException.Disabled()
            }
            if (cursorStore.isPermissionRecheckRequired) {
                throw RemoteContinuityException.PermissionRecheckRequired()
            }
            if (disconnectRevision == Long.MAX_VALUE) {
                throw RemoteContinuityException.RouteUnavailable()
            }
            try {
                routeController.validateAndAdvanceClockForSwitchLocked(nowMs)
                persistedNow = sharedClock.highWaterNowMs
                initialDisconnectRevision = disconnectRevision
                validateCandidateEpochsLocked(candidate)
                routeController.validateCandidateLocked(candidate, persistedNow!!)
            } catch (ex: RemoteContinuityException) {
                persistedNow = sharedClock.highWaterNowMs
                pendingError = ex
            }
        }
        ticketStore.flushHighWater(persistedNow)
        pendingError?.let { throw it }
        var confirmedWatermark = persistedNow!!
        while (true) {
            var nextWatermarkToFlush: Long? = null
            val switched = synchronized(lock) {
                if (deviceTrustState == DeviceTrustState.REVOKED) {
                    throw RemoteContinuityException.DeviceRevoked()
                }
                if (!isEncryptedRemoteEnabled) {
                    throw RemoteContinuityException.Disabled()
                }
                if (cursorStore.isPermissionRecheckRequired) {
                    throw RemoteContinuityException.PermissionRecheckRequired()
                }
                if (disconnectRevision != initialDisconnectRevision) {
                    throw RemoteContinuityException.RouteUnavailable()
                }
                val commitNow = sharedClock.highWaterNowMs
                validateCandidateEpochsLocked(candidate)
                routeController.validateCandidateLocked(candidate, commitNow)
                if (commitNow > confirmedWatermark) {
                    nextWatermarkToFlush = commitNow
                    null
                } else {
                    val epochs = currentAuthoritativeEpochsLocked()
                    val gen = routeController.commitSwitchLocked(candidate, commitNow, epochs)
                    activeSessionEpochs = epochs
                    logicalSessionState = LogicalSessionState.ACTIVE
                    physicalSocketState = PhysicalSocketState.CONNECTED
                    gen
                }
            }
            if (switched != null) {
                return switched
            }
            val flushTarget = nextWatermarkToFlush!!
            ticketStore.flushHighWater(flushTarget)
            confirmedWatermark = flushTarget
        }
    }

    fun resume(
        ticketId: String,
        candidate: RemoteRouteCandidate,
        newNoiseHandshakeCompleted: Boolean,
        containsZeroRttBusinessWrite: Boolean = false,
        nowMs: Long = clockMs(),
    ): ULong {
        var persistedNow: Long? = null
        var pendingError: RemoteContinuityException? = null
        var verifiedSnapshot: IssuedTicketSnapshot? = null
        var initialDisconnectRevision: Long = 0L
        synchronized(lock) {
            if (deviceTrustState == DeviceTrustState.REVOKED) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (!isEncryptedRemoteEnabled) {
                throw RemoteContinuityException.Disabled()
            }
            HostKeyCrypto.validateIdentifier(ticketId, "ticketId")
            if (cursorStore.isPermissionRecheckRequired) {
                throw RemoteContinuityException.PermissionRecheckRequired()
            }
            if (disconnectRevision == Long.MAX_VALUE) {
                throw RemoteContinuityException.RouteUnavailable()
            }
            val rollback = ticketStore.advanceClockLocked(nowMs)
            persistedNow = sharedClock.highWaterNowMs
            if (rollback != null) {
                routeController.resetLanDwell()
                pendingError = rollback
            } else {
                try {
                    verifiedSnapshot = ticketStore.validateConsumeLocked(
                        ticketId = ticketId,
                        fallbackBinding = null,
                        newNoiseHandshakeCompleted = newNoiseHandshakeCompleted,
                        containsZeroRttBusinessWrite = containsZeroRttBusinessWrite,
                        effectiveNow = persistedNow!!,
                    )
                    initialDisconnectRevision = disconnectRevision
                    validateCandidateEpochsLocked(candidate)
                    routeController.validateCandidateLocked(candidate, persistedNow!!)
                } catch (ex: RemoteContinuityException) {
                    pendingError = ex
                }
            }
        }
        ticketStore.flushHighWater(persistedNow)
        pendingError?.let { throw it }
        val expectedSnapshot = verifiedSnapshot ?: throw RemoteContinuityException.TicketNotFound()
        var confirmedWatermark = persistedNow!!
        while (true) {
            var nextWatermarkToFlush: Long? = null
            val switched = synchronized(lock) {
                if (deviceTrustState == DeviceTrustState.REVOKED) {
                    throw RemoteContinuityException.DeviceRevoked()
                }
                if (!isEncryptedRemoteEnabled) {
                    throw RemoteContinuityException.Disabled()
                }
                if (cursorStore.isPermissionRecheckRequired) {
                    throw RemoteContinuityException.PermissionRecheckRequired()
                }
                if (disconnectRevision != initialDisconnectRevision) {
                    throw RemoteContinuityException.RouteUnavailable()
                }
                val commitNow = sharedClock.highWaterNowMs
                val snapshot = ticketStore.validateConsumeLocked(
                    ticketId = ticketId,
                    fallbackBinding = null,
                    newNoiseHandshakeCompleted = newNoiseHandshakeCompleted,
                    containsZeroRttBusinessWrite = containsZeroRttBusinessWrite,
                    effectiveNow = commitNow,
                    expectedSnapshot = expectedSnapshot,
                )
                validateCandidateEpochsLocked(candidate)
                routeController.validateCandidateLocked(candidate, commitNow)
                if (commitNow > confirmedWatermark) {
                    nextWatermarkToFlush = commitNow
                    null
                } else {
                    val epochs = currentAuthoritativeEpochsLocked()
                    ticketStore.commitConsumeLocked(snapshot)
                    val gen = routeController.commitSwitchLocked(candidate, commitNow, epochs)
                    activeSessionEpochs = epochs
                    logicalSessionState = LogicalSessionState.ACTIVE
                    physicalSocketState = PhysicalSocketState.CONNECTED
                    gen
                }
            }
            if (switched != null) {
                return switched
            }
            val flushTarget = nextWatermarkToFlush!!
            ticketStore.flushHighWater(flushTarget)
            confirmedWatermark = flushTarget
        }
    }

    fun validateWrite(
        generation: ULong,
        txDeltaBytes: Long = 0L,
        nowMs: Long = clockMs(),
    ) {
        var persistedNow: Long? = null
        var pendingError: RemoteContinuityException? = null
        var initialDisconnectRevision: Long = 0L
        var initialEpochs: RemoteSessionEpochs? = null
        synchronized(lock) {
            if (deviceTrustState == DeviceTrustState.REVOKED) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (!isEncryptedRemoteEnabled) {
                throw RemoteContinuityException.Disabled()
            }
            if (cursorStore.isPermissionRecheckRequired) {
                throw RemoteContinuityException.PermissionRecheckRequired()
            }
            try {
                if (disconnectRevision == Long.MAX_VALUE) {
                    throw RemoteContinuityException.RouteUnavailable()
                }
                initialEpochs = validateActiveSessionAndEpochsLocked()
                initialDisconnectRevision = disconnectRevision
                persistedNow = routeController.validateWriteClockAndRekeyLocked(generation, txDeltaBytes, nowMs)
            } catch (ex: RemoteContinuityException) {
                persistedNow = sharedClock.highWaterNowMs
                pendingError = ex
            }
        }
        ticketStore.flushHighWater(persistedNow)
        pendingError?.let { throw it }
        val expectedEpochs = initialEpochs ?: throw RemoteContinuityException.RouteUnavailable()
        var confirmedWatermark = persistedNow!!
        while (true) {
            var nextWatermarkToFlush: Long? = null
            val committed = synchronized(lock) {
                if (deviceTrustState == DeviceTrustState.REVOKED) {
                    throw RemoteContinuityException.DeviceRevoked()
                }
                if (!isEncryptedRemoteEnabled) {
                    throw RemoteContinuityException.Disabled()
                }
                if (cursorStore.isPermissionRecheckRequired) {
                    throw RemoteContinuityException.PermissionRecheckRequired()
                }
                if (disconnectRevision != initialDisconnectRevision) {
                    throw RemoteContinuityException.RouteUnavailable()
                }
                val currentEpochs = validateActiveSessionAndEpochsLocked()
                if (currentEpochs != expectedEpochs) {
                    invalidateSessionAndRouteLocked()
                    throwEpochMismatch(expected = currentEpochs, actual = expectedEpochs)
                }
                val commitNow = sharedClock.highWaterNowMs
                routeController.validateWriteClockAndRekeyLocked(generation, txDeltaBytes, commitNow)
                if (commitNow > confirmedWatermark) {
                    nextWatermarkToFlush = commitNow
                    null
                } else {
                    routeController.commitWriteBytesLocked(txDeltaBytes)
                    true
                }
            }
            if (committed != null) {
                return
            }
            val flushTarget = nextWatermarkToFlush!!
            ticketStore.flushHighWater(flushTarget)
            confirmedWatermark = flushTarget
        }
    }

    fun recordReceive(
        generation: ULong,
        rxDeltaBytes: Long,
        nowMs: Long = clockMs(),
    ): RemoteRekeyReason? {
        var pendingPersist: Long? = null
        var pendingError: RemoteContinuityException? = null
        val reason = synchronized(lock) {
            if (deviceTrustState == DeviceTrustState.REVOKED) {
                throw RemoteContinuityException.DeviceRevoked()
            }
            if (!isEncryptedRemoteEnabled) {
                throw RemoteContinuityException.Disabled()
            }
            try {
                validateActiveSessionAndEpochsLocked()
                val res = routeController.recordReceive(generation, rxDeltaBytes, nowMs)
                pendingPersist = sharedClock.highWaterNowMs
                res
            } catch (ex: RemoteContinuityException) {
                pendingPersist = sharedClock.highWaterNowMs
                pendingError = ex
                null
            }
        }
        ticketStore.flushHighWater(pendingPersist)
        pendingError?.let { throw it }
        return reason
    }

    fun disconnect(reason: RemoteDisconnectReason, nowMs: Long = clockMs()): RemoteDisconnectOutcome {
        var pendingPersist: Long? = null
        var shouldCloseObserver = false
        var shouldInvokeAbort = false
        val outcome = synchronized(lock) {
            when (reason) {
                RemoteDisconnectReason.TRANSPORT_LOST -> {
                    bumpDisconnectRevisionLocked()
                    activeSessionEpochs = null
                    physicalSocketState = PhysicalSocketState.DOWN
                    if (deviceTrustState != DeviceTrustState.REVOKED) {
                        logicalSessionState = LogicalSessionState.DISCONNECTED
                    }
                    routeController.handleTransportLostLocked(nowMs)
                    pendingPersist = sharedClock.highWaterNowMs
                    RemoteDisconnectOutcome(
                        reason = reason,
                        trustPreserved = deviceTrustState == DeviceTrustState.PINNED,
                        jobsPreserved = true,
                        cursorsPreserved = deviceTrustState != DeviceTrustState.REVOKED,
                        ticketsPreserved = deviceTrustState != DeviceTrustState.REVOKED,
                        invokedAbort = false,
                        revoked = deviceTrustState == DeviceTrustState.REVOKED,
                    )
                }

                RemoteDisconnectReason.DEVICE_REVOKED -> {
                    bumpDisconnectRevisionLocked()
                    activeSessionEpochs = null
                    deviceTrustState = DeviceTrustState.REVOKED
                    logicalSessionState = LogicalSessionState.REVOKED
                    physicalSocketState = PhysicalSocketState.DOWN
                    jobBookmarks.clear()
                    cursorStore.revoke()
                    ticketStore.revoke()
                    routeController.revoke()
                    pinStore.revoke()
                    shouldCloseObserver = true
                    RemoteDisconnectOutcome(
                        reason = reason,
                        trustPreserved = false,
                        jobsPreserved = true,
                        cursorsPreserved = false,
                        ticketsPreserved = false,
                        invokedAbort = false,
                        revoked = true,
                    )
                }

                RemoteDisconnectReason.USER_ABORT -> {
                    if (deviceTrustState == DeviceTrustState.REVOKED) {
                        throw RemoteContinuityException.DeviceRevoked()
                    }
                    if (!isEncryptedRemoteEnabled) {
                        throw RemoteContinuityException.Disabled()
                    }
                    bumpDisconnectRevisionLocked()
                    userJobState = UserJobState.ABORTED
                    shouldInvokeAbort = true
                    RemoteDisconnectOutcome(
                        reason = reason,
                        trustPreserved = true,
                        jobsPreserved = false,
                        cursorsPreserved = true,
                        ticketsPreserved = true,
                        invokedAbort = true,
                        revoked = false,
                    )
                }
            }
        }
        ticketStore.flushHighWater(pendingPersist)
        if (shouldCloseObserver) {
            observer?.close()
        }
        if (shouldInvokeAbort) {
            onUserAbort()
        }
        return outcome
    }

    override fun close() {
        observer?.close()
    }

    private fun requireEnabledAndActiveLocked() {
        if (deviceTrustState == DeviceTrustState.REVOKED) {
            throw RemoteContinuityException.DeviceRevoked()
        }
        if (!isEncryptedRemoteEnabled) {
            throw RemoteContinuityException.Disabled()
        }
    }

    private fun effectiveHostKeyEpochLocked(): ULong {
        val pinEpoch = boundHostId?.let { pinStore.get(it)?.hostKeyEpoch }
        return if (pinEpoch != null && pinEpoch > currentHostKeyEpoch) pinEpoch else currentHostKeyEpoch
    }

    private fun currentAuthoritativeEpochsLocked(): RemoteSessionEpochs =
        RemoteSessionEpochs(
            hostKeyEpoch = effectiveHostKeyEpochLocked(),
            deviceEpoch = currentDeviceEpoch,
            permissionEpoch = currentPermissionEpoch,
        )

    private fun validateActiveSessionAndEpochsLocked(): RemoteSessionEpochs {
        val epochs = activeSessionEpochs
            ?: throw RemoteContinuityException.RouteUnavailable()
        val currentEpochs = currentAuthoritativeEpochsLocked()
        if (epochs != currentEpochs) {
            invalidateSessionAndRouteLocked()
            throwEpochMismatch(expected = currentEpochs, actual = epochs)
        }
        val routeEpochs = routeController.currentActiveEpochs
        if (routeEpochs == null) {
            invalidateSessionAndRouteLocked()
            throw RemoteContinuityException.RouteUnavailable()
        }
        if (routeEpochs != epochs) {
            invalidateSessionAndRouteLocked()
            throwEpochMismatch(expected = epochs, actual = routeEpochs)
        }
        return epochs
    }

    private fun validateBindingMatchesLocked(expected: ResumeTicketBinding) {
        val current = currentBindingLocked()
        if (expected.hostId != current.hostId) {
            throw RemoteContinuityException.TicketBindingMismatch("hostId")
        }
        if (expected.deviceId != current.deviceId) {
            throw RemoteContinuityException.TicketBindingMismatch("deviceId")
        }
        if (expected.hostKeyEpoch != current.hostKeyEpoch) {
            throw RemoteContinuityException.HostEpochDowngrade(current.hostKeyEpoch, expected.hostKeyEpoch)
        }
        if (expected.deviceEpoch != current.deviceEpoch) {
            throw RemoteContinuityException.TicketBindingMismatch("deviceEpoch")
        }
        if (expected.permissionEpoch != current.permissionEpoch) {
            throw RemoteContinuityException.PermissionEpochMismatch(current.permissionEpoch, expected.permissionEpoch)
        }
    }

    private fun throwEpochMismatch(
        expected: RemoteSessionEpochs,
        actual: RemoteSessionEpochs,
    ): Nothing {
        if (actual.hostKeyEpoch < expected.hostKeyEpoch) {
            throw RemoteContinuityException.HostEpochDowngrade(expected.hostKeyEpoch, actual.hostKeyEpoch)
        }
        if (actual.hostKeyEpoch != expected.hostKeyEpoch) {
            throw RemoteContinuityException.HostKeyMismatch("epoch_mismatch")
        }
        if (actual.deviceEpoch != expected.deviceEpoch) {
            throw RemoteContinuityException.TicketBindingMismatch("deviceEpoch")
        }
        throw RemoteContinuityException.PermissionEpochMismatch(
            expected.permissionEpoch,
            actual.permissionEpoch,
        )
    }

    private fun validateCandidateEpochsLocked(candidate: RemoteRouteCandidate) {
        val authoritative = currentAuthoritativeEpochsLocked()
        if (candidate.hostKeyEpoch != authoritative.hostKeyEpoch) {
            if (candidate.hostKeyEpoch < authoritative.hostKeyEpoch) {
                throw RemoteContinuityException.HostEpochDowngrade(authoritative.hostKeyEpoch, candidate.hostKeyEpoch)
            }
            throw RemoteContinuityException.HostKeyMismatch("epoch_mismatch")
        }
        if (candidate.deviceEpoch != authoritative.deviceEpoch) {
            throw RemoteContinuityException.TicketBindingMismatch("deviceEpoch")
        }
        if (candidate.permissionEpoch != authoritative.permissionEpoch) {
            throw RemoteContinuityException.PermissionEpochMismatch(
                authoritative.permissionEpoch,
                candidate.permissionEpoch,
            )
        }
    }

    private fun bumpDisconnectRevisionLocked() {
        if (disconnectRevision < Long.MAX_VALUE) {
            disconnectRevision += 1L
        }
    }

    private fun invalidateSessionAndRouteLocked() {
        bumpDisconnectRevisionLocked()
        activeSessionEpochs = null
        routeController.invalidateActiveRouteLocked()
        if (deviceTrustState != DeviceTrustState.REVOKED) {
            logicalSessionState = LogicalSessionState.DISCONNECTED
        }
        physicalSocketState = PhysicalSocketState.DOWN
    }

    private fun invalidateSessionAndTicketsLocked() {
        invalidateSessionAndRouteLocked()
        ticketStore.revokeActiveTicketsLocked()
    }

    private fun currentBindingLocked(): ResumeTicketBinding {
        val host = boundHostId ?: throw RemoteContinuityException.TicketBindingMismatch("hostId")
        val device = boundDeviceId ?: throw RemoteContinuityException.TicketBindingMismatch("deviceId")
        return ResumeTicketBinding(
            hostId = host,
            deviceId = device,
            hostKeyEpoch = effectiveHostKeyEpochLocked(),
            deviceEpoch = currentDeviceEpoch,
            permissionEpoch = currentPermissionEpoch,
        )
    }

    private fun handleObservedNetworkPath(path: RemoteNetworkPath) {
        val now = clockMs()
        val active = synchronized(lock) {
            isEncryptedRemoteEnabled && deviceTrustState != DeviceTrustState.REVOKED
        }
        if (!active) {
            return
        }
        if (!path.isAvailable || path.kind == RemoteNetworkPathKind.UNAVAILABLE) {
            disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = now)
            return
        }
        var pendingPersist: Long? = null
        synchronized(lock) {
            if (!isEncryptedRemoteEnabled || deviceTrustState == DeviceTrustState.REVOKED) {
                return
            }
            routeController.recordNetworkPath(path, now)
            pendingPersist = sharedClock.highWaterNowMs
        }
        ticketStore.flushHighWater(pendingPersist)
    }
}
