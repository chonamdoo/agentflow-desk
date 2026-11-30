package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import java.net.URI
import java.net.URLDecoder
import java.nio.charset.StandardCharsets
import java.time.Instant
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive

@Serializable
enum class TailscaleTransportKind(val labelKo: String) {
    TAILSCALE_MAGIC_DNS("Tailscale MagicDNS"),
    TAILSCALE_CGNAT_IPV4("Tailscale VPN (100.64/10)"),
    LAN_FALLBACK("로컬 LAN"),
}

@Immutable
@Serializable
data class HostProfile(
    val id: String,
    val displayName: String,
    val baseUrl: String,
    val tailscaleHost: String? = null,
    val lanHost: String? = null,
    val transportKind: TailscaleTransportKind,
    val environmentId: String? = null,
    val scope: String = "mobile:standard",
    val agUiTemplate: String = "/api/ag-ui/bots/{botId}/stream",
    val isActive: Boolean = false,
    val pairedAtEpochMs: Long = 0L,
)

@Immutable
@Serializable
data class PairingPayload(
    val primaryBaseUrl: String,
    val tailscaleHost: String?,
    val lanHost: String?,
    val pairingCodeOrToken: String,
    val environmentId: String?,
    val scope: String,
    val serverVersion: String?,
    val agUiTemplate: String,
    val transportKind: TailscaleTransportKind,
    val isExchangeCode: Boolean,
    val expiresAtEpochMs: Long? = null,
    val sasHost: String? = null,
) {
    fun isExpiredAt(nowMs: Long): Boolean = expiresAtEpochMs != null && nowMs >= expiresAtEpochMs
}

@Immutable
@Serializable
data class HostProbeResult(
    val reachable: Boolean,
    val serverVersion: String? = null,
    val latencyMs: Long = 0L,
    val errorMessage: String? = null,
)

@Immutable
@Serializable
data class VpnTransportState(
    val vpnInterfaceActive: Boolean = false,
    val hasValidatedInternet: Boolean = false,
    val activeTransportLabel: String = "연결 확인 중",
)

@Stable
sealed interface HostValidationResult {
    @Immutable
    data class Valid(
        val normalizedBaseUrl: String,
        val host: String,
        val transportKind: TailscaleTransportKind,
        val port: Int = 443,
        val sasBaseUrl: String = normalizedBaseUrl,
    ) : HostValidationResult

    @Immutable
    data class Invalid(val reason: String) : HostValidationResult
}

object TailscaleHostValidator {
    const val DEFAULT_AG_UI_TEMPLATE = "/api/ag-ui/bots/{botId}/stream"
    private val magicDnsRegex = Regex("^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*\\.ts\\.net$")
    private val ipv4Regex = Regex("^(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})$")
    private val agUiTemplateRegex = Regex("^/api/ag-ui/[A-Za-z0-9_{}/-]+$")

    fun isMagicDnsHost(host: String): Boolean {
        val normalized = host.trim().lowercase().trimEnd('.')
        return magicDnsRegex.matches(normalized)
    }

    fun isTailscaleCgnatIpv4(host: String): Boolean {
        val octets = parseIpv4Octets(host) ?: return false
        val first = octets[0]
        val second = octets[1]
        return first == 100 && second in 64..127
    }

    fun isLoopbackHost(host: String): Boolean {
        val normalized = host.trim().lowercase().trim('[', ']').trimEnd('.')
        return normalized == "localhost" ||
            normalized == "127.0.0.1" ||
            normalized == "::1" ||
            normalized == "10.0.2.2"
    }

    fun isPrivateLanHost(host: String): Boolean {
        val normalized = host.trim().lowercase().trim('[', ']')
        if (isLoopbackHost(normalized) || normalized.endsWith(".local")) {
            return true
        }
        val octets = parseIpv4Octets(normalized) ?: return false
        return when {
            octets[0] == 10 -> true
            octets[0] == 172 && octets[1] in 16..31 -> true
            octets[0] == 192 && octets[1] == 168 -> true
            else -> false
        }
    }

    fun classifyHost(host: String): TailscaleTransportKind? {
        val normalized = host.trim().lowercase().trim('[', ']').trimEnd('.')
        if (normalized.isEmpty()) return null
        return when {
            isMagicDnsHost(normalized) -> TailscaleTransportKind.TAILSCALE_MAGIC_DNS
            isTailscaleCgnatIpv4(normalized) -> TailscaleTransportKind.TAILSCALE_CGNAT_IPV4
            isPrivateLanHost(normalized) -> TailscaleTransportKind.LAN_FALLBACK
            else -> null
        }
    }

    fun isSecureForBearer(scheme: String, host: String): Boolean =
        scheme.equals("https", ignoreCase = true) ||
            (scheme.equals("http", ignoreCase = true) && isLoopbackHost(host))

    fun isSecureForBearer(baseUrl: String): Boolean {
        val uri = runCatching { URI(baseUrl.trim()) }.getOrNull() ?: return false
        val scheme = uri.scheme ?: return false
        val host = uri.host ?: return false
        return isSecureForBearer(scheme, host)
    }

    fun isValidAgUiTemplate(template: String): Boolean {
        val trimmed = template.trim()
        if (!agUiTemplateRegex.matches(trimmed)) return false
        if (trimmed.contains("..") || trimmed.contains("//")) return false
        return true
    }

    fun validateEndpoint(
        rawInput: String,
        requiresBearerAuth: Boolean = false,
    ): HostValidationResult {
        val trimmed = rawInput.trim()
        if (trimmed.isEmpty()) {
            return HostValidationResult.Invalid("호스트 주소를 입력해 주세요")
        }
        val candidate = if (trimmed.contains("://")) {
            trimmed
        } else {
            val bareHost = extractBareHost(trimmed)
            val scheme = if (isLoopbackHost(bareHost)) {
                "http"
            } else if (requiresBearerAuth || isMagicDnsHost(bareHost)) {
                "https"
            } else {
                "http"
            }
            val authorityAndPath = bracketBareIpv6IfNeeded(trimmed)
            "$scheme://$authorityAndPath"
        }

        val uri = runCatching { URI(candidate) }.getOrElse {
            return HostValidationResult.Invalid("잘못된 URL 형식입니다")
        }
        val scheme = uri.scheme?.lowercase()
        if (scheme != "https" && scheme != "http") {
            return HostValidationResult.Invalid("http 또는 https 주소만 허용됩니다")
        }
        if (uri.rawUserInfo != null || uri.rawQuery != null || uri.rawFragment != null) {
            return HostValidationResult.Invalid("호스트 URL에는 사용자 정보, 쿼리 또는 프래그먼트를 포함할 수 없습니다")
        }
        val rawHost = uri.host?.lowercase()
            ?: return HostValidationResult.Invalid("호스트 이름을 확인할 수 없습니다")
        val host = rawHost.trimEnd('.')

        val kind = classifyHost(host)
            ?: return HostValidationResult.Invalid("Tailscale(*.ts.net, 100.64.0.0/10) 또는 사설 LAN 주소만 허용됩니다")

        if (kind == TailscaleTransportKind.TAILSCALE_MAGIC_DNS && scheme != "https") {
            return HostValidationResult.Invalid("Tailscale MagicDNS 호스트는 HTTPS를 사용해야 합니다")
        }

        if (requiresBearerAuth && !isSecureForBearer(scheme, host)) {
            return HostValidationResult.Invalid("인증 토큰(Bearer)을 사용하는 원격 호스트는 HTTPS를 사용해야 합니다")
        }

        val resolvedPort = when {
            uri.port != -1 -> uri.port
            scheme == "https" -> 443
            else -> 80
        }
        val portPart = when {
            uri.port == -1 -> ""
            scheme == "https" && uri.port == 443 -> ""
            scheme == "http" && uri.port == 80 -> ""
            else -> ":${uri.port}"
        }
        return HostValidationResult.Valid(
            normalizedBaseUrl = "$scheme://$host$portPart",
            host = host,
            transportKind = kind,
            port = resolvedPort,
            sasBaseUrl = "$scheme://$rawHost$portPart",
        )
    }

    internal fun extractBareHost(rawInput: String): String {
        val authority = rawInput.substringBefore("/")
        if (authority.startsWith("[")) {
            val closing = authority.indexOf(']')
            if (closing > 0) {
                return authority.substring(1, closing)
            }
        }
        val firstColon = authority.indexOf(':')
        val lastColon = authority.lastIndexOf(':')
        if (firstColon >= 0 && firstColon != lastColon) {
            return authority
        }
        return if (firstColon >= 0) authority.substring(0, firstColon) else authority
    }

    private fun bracketBareIpv6IfNeeded(rawInput: String): String {
        val slashIndex = rawInput.indexOf('/')
        val authority = if (slashIndex >= 0) rawInput.substring(0, slashIndex) else rawInput
        val remainder = if (slashIndex >= 0) rawInput.substring(slashIndex) else ""
        if (authority.startsWith("[")) return rawInput
        val firstColon = authority.indexOf(':')
        val lastColon = authority.lastIndexOf(':')
        return if (firstColon >= 0 && firstColon != lastColon) {
            "[$authority]$remainder"
        } else {
            rawInput
        }
    }

    private fun parseIpv4Octets(host: String): IntArray? {
        val match = ipv4Regex.matchEntire(host.trim()) ?: return null
        val octets = IntArray(4)
        for (i in 0 until 4) {
            val value = match.groupValues[i + 1].toIntOrNull() ?: return null
            if (value !in 0..255) return null
            octets[i] = value
        }
        return octets
    }
}

@Stable
sealed interface PairingParseResult {
    @Immutable
    data class Success(val payload: PairingPayload) : PairingParseResult
    @Immutable
    data class Failure(val reason: String) : PairingParseResult
}

object PairingUriParser {
    private val json = Json { ignoreUnknownKeys = true }

    fun parse(rawPayload: String): PairingParseResult {
        val trimmed = rawPayload.trim()
        if (trimmed.isEmpty()) {
            return PairingParseResult.Failure("페어링 데이터가 비어 있습니다")
        }
        if (trimmed.startsWith("{")) {
            return parseJsonPayload(trimmed)
        }
        return parseUriPayload(trimmed)
    }

    private fun parseUriPayload(rawUri: String): PairingParseResult {
        val uri = runCatching { URI(rawUri) }.getOrElse {
            return PairingParseResult.Failure("페어링 URI를 해석할 수 없습니다")
        }
        val scheme = uri.scheme?.lowercase()
        val authority = uri.host?.lowercase()
        val isAgentFlowPair = scheme == "agentflow" && authority == "pair"
        val isAfdeskPair = scheme == "afdesk-pair" && (authority == "v1" || authority.isNullOrEmpty())
        if (!isAgentFlowPair && !isAfdeskPair) {
            return PairingParseResult.Failure("지원하지 않는 페어링 스킴입니다: ${uri.scheme.orEmpty()}")
        }

        val params = parseQueryParams(uri.rawQuery.orEmpty())
        return buildPayload(
            rawHost = params["url"] ?: params["host"],
            tailscaleHost = params["tailscaleHost"] ?: params["tsHost"],
            lanHost = params["lanHost"],
            tokenOrCode = params["code"] ?: params["token"],
            env = params["env"] ?: params["hostId"],
            scope = params["scope"] ?: "mobile:standard",
            version = params["version"],
            agUiTemplate = params["agUiTemplate"] ?: "/api/ag-ui/bots/{botId}/stream",
            explicitCode = params.containsKey("code"),
            expiresAtEpochMs = parseExpiresAt(params["expiresAt"]),
        )
    }

    private fun parseJsonPayload(rawJson: String): PairingParseResult {
        val obj = runCatching { json.decodeFromString(JsonObject.serializer(), rawJson) }.getOrElse {
            return PairingParseResult.Failure("QR JSON 페이로드 형식이 올바르지 않습니다")
        }
        fun field(name: String): String? = obj[name]?.jsonPrimitive?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
        return buildPayload(
            rawHost = field("url") ?: field("host"),
            tailscaleHost = field("tailscaleHost"),
            lanHost = field("lanHost"),
            tokenOrCode = field("code") ?: field("token"),
            env = field("env") ?: field("hostId"),
            scope = field("scope") ?: "mobile:standard",
            version = field("version"),
            agUiTemplate = field("agUiTemplate") ?: "/api/ag-ui/bots/{botId}/stream",
            explicitCode = field("code") != null,
            expiresAtEpochMs = parseExpiresAt(field("expiresAt")),
        )
    }

    internal fun parseExpiresAt(raw: String?): Long? {
        val trimmed = raw?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        if (trimmed.all { it.isDigit() }) {
            return trimmed.toLongOrNull()?.takeIf { it > 0L }
        }
        return runCatching { Instant.parse(trimmed).toEpochMilli() }.getOrNull()
    }

    private fun buildPayload(
        rawHost: String?,
        tailscaleHost: String?,
        lanHost: String?,
        tokenOrCode: String?,
        env: String?,
        scope: String,
        version: String?,
        agUiTemplate: String,
        explicitCode: Boolean,
        expiresAtEpochMs: Long?,
    ): PairingParseResult {
        val secret = tokenOrCode?.trim().orEmpty()
        if (secret.isEmpty()) {
            return PairingParseResult.Failure("페어링 코드 또는 토큰이 누락되었습니다")
        }

        val preferredEndpoint = tailscaleHost?.takeIf { it.isNotBlank() }
            ?: rawHost?.takeIf { it.isNotBlank() }
            ?: lanHost?.takeIf { it.isNotBlank() }
            ?: return PairingParseResult.Failure("연결할 호스트가 누락되었습니다")

        val normalizedTemplate = agUiTemplate.trim().ifBlank { TailscaleHostValidator.DEFAULT_AG_UI_TEMPLATE }
        if (!TailscaleHostValidator.isValidAgUiTemplate(normalizedTemplate)) {
            return PairingParseResult.Failure("유효하지 않은 AG-UI 스트림 경로 템플릿입니다")
        }

        val validated = when (
            val result = TailscaleHostValidator.validateEndpoint(preferredEndpoint, requiresBearerAuth = true)
        ) {
            is HostValidationResult.Valid -> result
            is HostValidationResult.Invalid -> return PairingParseResult.Failure(result.reason)
        }

        val validatedLan = lanHost?.takeIf { it.isNotBlank() }?.let { candidate ->
            when (val res = TailscaleHostValidator.validateEndpoint(candidate, requiresBearerAuth = false)) {
                is HostValidationResult.Valid ->
                    res.normalizedBaseUrl.takeIf { res.transportKind == TailscaleTransportKind.LAN_FALLBACK }
                is HostValidationResult.Invalid -> null
            }
        }

        val validatedTs = tailscaleHost?.takeIf { it.isNotBlank() }?.let { candidate ->
            when (val res = TailscaleHostValidator.validateEndpoint(candidate, requiresBearerAuth = true)) {
                is HostValidationResult.Valid -> res.normalizedBaseUrl
                is HostValidationResult.Invalid -> null
            }
        } ?: if (validated.transportKind != TailscaleTransportKind.LAN_FALLBACK) {
            validated.normalizedBaseUrl
        } else {
            null
        }

        return PairingParseResult.Success(
            PairingPayload(
                primaryBaseUrl = validated.normalizedBaseUrl,
                tailscaleHost = validatedTs,
                lanHost = validatedLan,
                pairingCodeOrToken = secret,
                environmentId = env?.takeIf { it.isNotBlank() },
                scope = scope,
                serverVersion = version?.takeIf { it.isNotBlank() },
                agUiTemplate = normalizedTemplate,
                transportKind = validated.transportKind,
                isExchangeCode = explicitCode || secret.startsWith("afp_"),
                expiresAtEpochMs = expiresAtEpochMs,
                sasHost = validated.sasBaseUrl,
            ),
        )
    }

    private fun parseQueryParams(rawQuery: String): Map<String, String> {
        if (rawQuery.isBlank()) return emptyMap()
        val result = LinkedHashMap<String, String>()
        for (pair in rawQuery.split('&')) {
            if (pair.isBlank()) continue
            val idx = pair.indexOf('=')
            val key = if (idx >= 0) pair.substring(0, idx) else pair
            val value = if (idx >= 0) pair.substring(idx + 1) else ""
            val decodedKey = URLDecoder.decode(key, StandardCharsets.UTF_8.name())
            val decodedValue = URLDecoder.decode(value, StandardCharsets.UTF_8.name())
            if (decodedKey.isNotEmpty()) {
                result[decodedKey] = decodedValue
            }
        }
        return result
    }
}
