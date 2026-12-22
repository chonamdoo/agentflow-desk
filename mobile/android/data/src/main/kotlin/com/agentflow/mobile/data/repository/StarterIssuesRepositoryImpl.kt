package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.StarterIssueConflictKind
import com.agentflow.mobile.core.model.StarterIssueForbiddenKind
import com.agentflow.mobile.core.model.StarterIssueItem
import com.agentflow.mobile.core.model.StarterIssueLinkSource
import com.agentflow.mobile.core.model.StarterIssueReasonKind
import com.agentflow.mobile.core.model.StarterIssueRevalidationResult
import com.agentflow.mobile.core.model.StarterIssueRevalidationStatus
import com.agentflow.mobile.core.model.StarterIssuesListResult
import com.agentflow.mobile.core.model.StarterIssuesStatus
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.starter.StarterIssueItemDto
import com.agentflow.mobile.core.network.starter.StarterIssuesApiService
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.starter.StarterIssuesDraftPolicy
import com.agentflow.mobile.domain.starter.StarterIssuesRepository
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import java.io.IOException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

@Singleton
class StarterIssuesRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: StarterIssuesApiService,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
) : StarterIssuesRepository {

    private val errorJson = Json { ignoreUnknownKeys = true }

    override suspend fun listStarterIssues(
        projectId: String,
        limit: Int,
    ): StarterIssuesListResult {
        val cleanProjectId = sanitizeProjectId(projectId) ?: return StarterIssuesListResult(
            status = StarterIssuesStatus.UNLINKED,
            items = emptyList(),
            errorCode = "invalid_project_id",
        )
        val active = hostRepository.activeProfile.value ?: return StarterIssuesListResult(
            status = StarterIssuesStatus.OFFLINE,
            items = emptyList(),
            errorCode = "no_active_host",
        )
        val endpoint = registry.snapshot()?.takeIf { it.baseUrl == active.baseUrl } ?: return StarterIssuesListResult(
            status = StarterIssuesStatus.OFFLINE,
            items = emptyList(),
            errorCode = "host_changed",
        )
        if (sessionExpiry.isExpired(active) || endpoint.isRevoked) {
            return StarterIssuesListResult(
                status = StarterIssuesStatus.UNAUTHORIZED,
                items = emptyList(),
                errorCode = "session_revoked",
            )
        }
        val clampedLimit = limit.coerceIn(1, StarterIssuesListResult.MAX_LIMIT)
        val result = try {
            val response = api.listStarterIssues(
                projectId = cleanProjectId,
                limit = clampedLimit,
                binding = endpoint.binding,
            )
            if (response.isSuccessful) {
                val body = response.body()
                val status = body?.let { parseListStatus(it.status) }
                when {
                    body == null -> StarterIssuesListResult(
                        status = StarterIssuesStatus.SYNC_FAILED,
                        items = emptyList(),
                        errorCode = "empty_body",
                    )
                    status == null -> StarterIssuesListResult(
                        status = StarterIssuesStatus.UNSUPPORTED,
                        items = emptyList(),
                        errorCode = "unknown_status",
                    )
                    else -> {
                        val sanitizedItems = if (status == StarterIssuesStatus.OK) {
                            body.items
                                .mapNotNull(::mapItem)
                                .take(clampedLimit)
                        } else {
                            emptyList()
                        }
                        StarterIssuesListResult(
                            status = status,
                            repo = body.repo?.trim()?.takeIf { it.isNotEmpty() },
                            syncedAt = body.syncedAt?.trim()?.takeIf { it.isNotEmpty() },
                            staleAfterSec = body.staleAfterSec.coerceAtLeast(1L),
                            items = sanitizedItems,
                        )
                    }
                }
            } else {
                mapListHttpFailure(
                    httpCode = response.code(),
                    errorRaw = response.errorBody()?.string(),
                    host = active,
                    endpoint = endpoint,
                )
            }
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: IOException) {
            StarterIssuesListResult(
                status = StarterIssuesStatus.OFFLINE,
                items = emptyList(),
                errorCode = "network_offline",
            )
        } catch (_: Exception) {
            StarterIssuesListResult(
                status = StarterIssuesStatus.SYNC_FAILED,
                items = emptyList(),
                errorCode = "parse_error",
            )
        }
        return if (isSameHost(active, endpoint)) {
            result
        } else {
            StarterIssuesListResult(
                status = StarterIssuesStatus.OFFLINE,
                items = emptyList(),
                errorCode = "host_changed",
            )
        }
    }

    override suspend fun revalidateStarterIssue(
        projectId: String,
        number: Long,
        expectedRepo: String?,
        forSend: Boolean,
    ): StarterIssueRevalidationResult {
        val cleanProjectId = sanitizeProjectId(projectId) ?: return StarterIssueRevalidationResult(
            valid = false,
            status = StarterIssueRevalidationStatus.NOT_FOUND,
            number = number,
            errorCode = "invalid_project_id",
        )
        if (number <= 0L) {
            return StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.NOT_FOUND,
                number = number,
                errorCode = "invalid_issue_number",
            )
        }
        val active = hostRepository.activeProfile.value ?: return StarterIssueRevalidationResult(
            valid = false,
            status = StarterIssueRevalidationStatus.OFFLINE,
            number = number,
            errorCode = "no_active_host",
        )
        val endpoint = registry.snapshot()?.takeIf { it.baseUrl == active.baseUrl } ?: return StarterIssueRevalidationResult(
            valid = false,
            status = StarterIssueRevalidationStatus.OFFLINE,
            number = number,
            errorCode = "host_changed",
        )
        if (sessionExpiry.isExpired(active) || endpoint.isRevoked) {
            return StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.UNAUTHORIZED,
                number = number,
                errorCode = "session_revoked",
            )
        }
        if (forSend && active.scope == MobileScope.MOBILE_READONLY.wire) {
            return StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.FORBIDDEN,
                number = number,
                errorCode = "readonly_scope",
                errorMessage = "Read-only sessions cannot start or send a new conversation.",
                forbiddenKind = StarterIssueForbiddenKind.READONLY_SCOPE,
            )
        }
        val cleanRepo = expectedRepo?.trim()?.takeIf { it.isNotEmpty() }
        val result = try {
            val response = api.revalidateStarterIssue(
                projectId = cleanProjectId,
                number = number,
                repo = cleanRepo,
                forSend = if (forSend) true else null,
                binding = endpoint.binding,
            )
            if (response.isSuccessful) {
                val body = response.body()
                val status = body?.let { parseRevalidationStatus(it.status) }
                when {
                    body == null -> StarterIssueRevalidationResult(
                        valid = false,
                        status = StarterIssueRevalidationStatus.SYNC_FAILED,
                        number = number,
                        errorCode = "empty_body",
                    )
                    status == null -> StarterIssueRevalidationResult(
                        valid = false,
                        status = StarterIssueRevalidationStatus.UNSUPPORTED,
                        number = number,
                        errorCode = "unknown_status",
                    )
                    else -> {
                        val mappedItem = body.item?.let(::mapItem)
                        val responseRepo = body.repo?.trim()?.takeIf { it.isNotEmpty() }
                        val repoMatchesExpected = cleanRepo == null || (
                            mappedItem != null &&
                                mappedItem.repo.equals(cleanRepo, ignoreCase = true) &&
                                (responseRepo == null || responseRepo.equals(cleanRepo, ignoreCase = true))
                            )
                        val isValid = body.valid &&
                            status == StarterIssueRevalidationStatus.OK &&
                            mappedItem != null &&
                            mappedItem.number == number &&
                            repoMatchesExpected
                        StarterIssueRevalidationResult(
                            valid = isValid,
                            status = if (status == StarterIssueRevalidationStatus.OK && !isValid) {
                                if (!repoMatchesExpected) {
                                    StarterIssueRevalidationStatus.REPO_MISMATCH
                                } else {
                                    StarterIssueRevalidationStatus.NOT_FOUND
                                }
                            } else {
                                status
                            },
                            repo = responseRepo,
                            number = if (body.number > 0L) body.number else number,
                            syncedAt = body.syncedAt?.trim()?.takeIf { it.isNotEmpty() },
                            staleAfterSec = body.staleAfterSec.coerceAtLeast(1L),
                            item = if (isValid) mappedItem else null,
                        )
                    }
                }
            } else {
                mapRevalidationHttpFailure(
                    httpCode = response.code(),
                    number = number,
                    errorRaw = response.errorBody()?.string(),
                    host = active,
                    endpoint = endpoint,
                )
            }
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: IOException) {
            StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.OFFLINE,
                number = number,
                errorCode = "network_offline",
            )
        } catch (_: Exception) {
            StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.SYNC_FAILED,
                number = number,
                errorCode = "parse_error",
            )
        }
        return if (isSameHost(active, endpoint)) {
            result
        } else {
            StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.OFFLINE,
                number = number,
                errorCode = "host_changed",
            )
        }
    }

    private fun mapListHttpFailure(
        httpCode: Int,
        errorRaw: String?,
        host: HostProfile,
        endpoint: ActiveHostEndpoint,
    ): StarterIssuesListResult {
        val (code, message) = parseErrorEnvelope(errorRaw)
        return when (httpCode) {
            401 -> {
                expireIfCurrent(host, endpoint)
                StarterIssuesListResult(
                    status = StarterIssuesStatus.UNAUTHORIZED,
                    items = emptyList(),
                    errorCode = code ?: "unauthorized",
                    errorMessage = message,
                )
            }
            403 -> StarterIssuesListResult(
                status = StarterIssuesStatus.FORBIDDEN,
                items = emptyList(),
                errorCode = code ?: "forbidden",
                errorMessage = message,
                forbiddenKind = classifyForbidden(code),
            )
            409 -> StarterIssuesListResult(
                status = StarterIssuesStatus.CONFLICT,
                items = emptyList(),
                errorCode = code ?: "conflict",
                errorMessage = message,
                conflictKind = classifyConflict(code),
            )
            404 -> StarterIssuesListResult(
                status = if (code == "not_found" || code == "project_not_found") {
                    StarterIssuesStatus.NOT_FOUND
                } else {
                    StarterIssuesStatus.UNSUPPORTED
                },
                items = emptyList(),
                errorCode = code ?: "http_404",
                errorMessage = message,
            )
            501, 503 -> StarterIssuesListResult(
                status = if (httpCode == 503 && code != null && code != "capability_unavailable") {
                    StarterIssuesStatus.OFFLINE
                } else {
                    StarterIssuesStatus.UNSUPPORTED
                },
                items = emptyList(),
                errorCode = code ?: "http_$httpCode",
                errorMessage = message,
            )
            else -> StarterIssuesListResult(
                status = StarterIssuesStatus.SYNC_FAILED,
                items = emptyList(),
                errorCode = code ?: "http_$httpCode",
                errorMessage = message,
            )
        }
    }

    private fun mapRevalidationHttpFailure(
        httpCode: Int,
        number: Long,
        errorRaw: String?,
        host: HostProfile,
        endpoint: ActiveHostEndpoint,
    ): StarterIssueRevalidationResult {
        val (code, message) = parseErrorEnvelope(errorRaw)
        return when (httpCode) {
            401 -> {
                expireIfCurrent(host, endpoint)
                StarterIssueRevalidationResult(
                    valid = false,
                    status = StarterIssueRevalidationStatus.UNAUTHORIZED,
                    number = number,
                    errorCode = code ?: "unauthorized",
                    errorMessage = message,
                )
            }
            403 -> StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.FORBIDDEN,
                number = number,
                errorCode = code ?: "forbidden",
                errorMessage = message,
                forbiddenKind = classifyForbidden(code),
            )
            409 -> StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.CONFLICT,
                number = number,
                errorCode = code ?: "conflict",
                errorMessage = message,
                conflictKind = classifyConflict(code),
            )
            404 -> StarterIssueRevalidationResult(
                valid = false,
                status = if (code == "not_found" || code == "project_not_found") {
                    StarterIssueRevalidationStatus.NOT_FOUND
                } else {
                    StarterIssueRevalidationStatus.UNSUPPORTED
                },
                number = number,
                errorCode = code ?: "http_404",
                errorMessage = message,
            )
            501, 503 -> StarterIssueRevalidationResult(
                valid = false,
                status = if (httpCode == 503 && code != null && code != "capability_unavailable") {
                    StarterIssueRevalidationStatus.OFFLINE
                } else {
                    StarterIssueRevalidationStatus.UNSUPPORTED
                },
                number = number,
                errorCode = code ?: "http_$httpCode",
                errorMessage = message,
            )
            else -> StarterIssueRevalidationResult(
                valid = false,
                status = StarterIssueRevalidationStatus.SYNC_FAILED,
                number = number,
                errorCode = code ?: "http_$httpCode",
                errorMessage = message,
            )
        }
    }

    private fun isSameHost(host: HostProfile, endpoint: ActiveHostEndpoint): Boolean {
        val current = hostRepository.activeProfile.value
        return current != null &&
            current.id == host.id &&
            current.baseUrl == host.baseUrl &&
            current.pairedAtEpochMs == host.pairedAtEpochMs &&
            current.scope == host.scope &&
            registry.snapshot() === endpoint
    }

    private fun expireIfCurrent(host: HostProfile, endpoint: ActiveHostEndpoint) {
        if (isSameHost(host, endpoint)) {
            registry.notifyUnauthorized(endpoint)
            sessionExpiry.expire(host)
        }
    }

    private fun sanitizeProjectId(raw: String): String? {
        val trimmed = raw.trim()
        if (
            trimmed.isEmpty() ||
            trimmed.contains('/') ||
            trimmed.contains('\\') ||
            trimmed.contains('\u0000') ||
            trimmed == "." ||
            trimmed.contains("..")
        ) {
            return null
        }
        return trimmed
    }

    private fun mapItem(dto: StarterIssueItemDto): StarterIssueItem? {
        val cleanRepo = dto.repo.trim()
        if (cleanRepo.isEmpty() || dto.number <= 0L) return null
        val cleanState = dto.state.trim().lowercase()
        if (cleanState != "open") return null
        val reasonKind = parseReasonKind(dto.reasonKind) ?: return null
        val cleanTitle = StarterIssuesDraftPolicy.sanitizePlainTitle(dto.title)
        if (cleanTitle.isEmpty()) return null
        return StarterIssueItem(
            repo = cleanRepo,
            number = dto.number,
            title = cleanTitle,
            state = cleanState,
            reasonKind = reasonKind,
            lastActivityAt = dto.lastActivityAt.trim(),
            latestSessionId = dto.latestSessionId?.trim()?.takeIf { it.isNotEmpty() },
            latestSessionTitle = dto.latestSessionTitle?.let(StarterIssuesDraftPolicy::sanitizePlainTitle)?.takeIf { it.isNotEmpty() },
            linkedSessionCount = dto.linkedSessionCount.coerceAtLeast(0),
            linkSource = parseLinkSource(dto.linkSource),
        )
    }

    private fun parseListStatus(raw: String): StarterIssuesStatus? = when (raw.trim().lowercase()) {
        "ok" -> StarterIssuesStatus.OK
        "stale" -> StarterIssuesStatus.STALE
        "unlinked" -> StarterIssuesStatus.UNLINKED
        "sync_failed" -> StarterIssuesStatus.SYNC_FAILED
        "never_synced" -> StarterIssuesStatus.NEVER_SYNCED
        else -> null
    }

    private fun parseRevalidationStatus(raw: String): StarterIssueRevalidationStatus? = when (raw.trim().lowercase()) {
        "ok" -> StarterIssueRevalidationStatus.OK
        "stale" -> StarterIssueRevalidationStatus.STALE
        "unlinked" -> StarterIssueRevalidationStatus.UNLINKED
        "sync_failed" -> StarterIssueRevalidationStatus.SYNC_FAILED
        "never_synced" -> StarterIssueRevalidationStatus.NEVER_SYNCED
        "repo_mismatch" -> StarterIssueRevalidationStatus.REPO_MISMATCH
        "closed" -> StarterIssueRevalidationStatus.CLOSED
        "not_found" -> StarterIssueRevalidationStatus.NOT_FOUND
        "not_linked" -> StarterIssueRevalidationStatus.NOT_LINKED
        else -> null
    }

    private fun parseReasonKind(raw: String): StarterIssueReasonKind? = when (raw.trim().lowercase()) {
        "needs_confirmation" -> StarterIssueReasonKind.NEEDS_CONFIRMATION
        "failed_work" -> StarterIssueReasonKind.FAILED_WORK
        "linked_open" -> StarterIssueReasonKind.LINKED_OPEN
        else -> null
    }

    private fun parseLinkSource(raw: String): StarterIssueLinkSource = when (raw.trim().lowercase()) {
        "work_item" -> StarterIssueLinkSource.WORK_ITEM
        "session_and_work_item" -> StarterIssueLinkSource.SESSION_AND_WORK_ITEM
        else -> StarterIssueLinkSource.SESSION
    }

    private fun classifyForbidden(code: String?): StarterIssueForbiddenKind = when (code?.lowercase()) {
        "readonly_scope", "mobile_readonly", "mobile_scope_denied" -> StarterIssueForbiddenKind.READONLY_SCOPE
        "project_forbidden" -> StarterIssueForbiddenKind.PROJECT_FORBIDDEN
        "forbidden" -> StarterIssueForbiddenKind.QA_NODE_FORBIDDEN
        else -> StarterIssueForbiddenKind.OTHER
    }

    private fun classifyConflict(code: String?): StarterIssueConflictKind = when (code?.lowercase()) {
        "host_boot_hold" -> StarterIssueConflictKind.HOST_BOOT_HOLD
        "quarantine", "host_quarantined", "host_quarantine" -> StarterIssueConflictKind.QUARANTINE
        "adopting", "host_adopting" -> StarterIssueConflictKind.ADOPTING
        "estop_active" -> StarterIssueConflictKind.ESTOP_ACTIVE
        else -> StarterIssueConflictKind.OTHER
    }

    private fun parseErrorEnvelope(raw: String?): Pair<String?, String?> {
        if (raw.isNullOrBlank()) return null to null
        return runCatching {
            val root = errorJson.parseToJsonElement(raw).jsonObject
            val errObj = (root["error"] as? JsonObject) ?: root
            val code = errObj["code"]?.jsonPrimitive?.content?.trim()?.takeIf { it.isNotEmpty() }
            val msg = serverErrorMessageKo(code, errObj["message"]?.jsonPrimitive?.content)
            code to msg
        }.getOrDefault(null to null)
    }
}

@Module
@InstallIn(SingletonComponent::class)
abstract class StarterIssuesDataModule {
    @Binds
    @Singleton
    abstract fun bindStarterIssuesRepository(
        impl: StarterIssuesRepositoryImpl,
    ): StarterIssuesRepository
}
