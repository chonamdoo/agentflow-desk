package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.api.ApplyPersonalStyle
import com.agentflow.mobile.core.network.api.CreatePersonalDraft
import com.agentflow.mobile.core.network.api.ReplyStyleAccount
import com.agentflow.mobile.core.network.api.ReplyStyleApi
import com.agentflow.mobile.core.network.api.ReplyStyleIdentity
import com.agentflow.mobile.core.network.api.ReviewConfigApi
import com.agentflow.mobile.core.network.api.SaveReplyStyleExample
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.PersonalDraftSource
import com.agentflow.mobile.domain.repository.ReplyStyleRepository
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.StyledPersonalDraft
import java.io.IOException
import javax.inject.Inject
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import retrofit2.Response

internal fun styleFailure(status: Int, saving: Boolean): ReplyStyleResult = when (status) {
    401, 403 -> ReplyStyleResult.Denied
    400, 422 -> if (saving) ReplyStyleResult.Rejected else ReplyStyleResult.Retry
    else -> ReplyStyleResult.Retry
}

private val deniedDraftStatuses = setOf(401, 403, 503)

internal fun personalDraftFailure(status: Int, body: String?): PersonalDraftOutcome<Nothing> {
    if (status in deniedDraftStatuses) return PersonalDraftOutcome.Denied
    val code = runCatching {
        Json.parseToJsonElement(body.orEmpty()).jsonObject["error"]?.jsonObject?.get("code")?.jsonPrimitive?.contentOrNull
    }.getOrNull().orEmpty()
    return when {
        code.startsWith("draft_") || code.startsWith("style_facts_") -> PersonalDraftOutcome.Refused(code)
        status == 400 || status == 422 -> PersonalDraftOutcome.Rejected
        code.startsWith("style_") -> PersonalDraftOutcome.Refused(code)
        else -> PersonalDraftOutcome.Unconfirmed
    }
}

private class ReplyStyleFailure(val result: ReplyStyleResult) : Exception()

private class PersonalDraftFailure(val outcome: PersonalDraftOutcome<Nothing>) : Exception()

private data class DraftOwner(val binding: HostBinding, val identity: ReplyStyleIdentity)

class ReplyStyleRepositoryImpl @Inject constructor(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val expiry: SessionExpiry,
    private val snapshots: ReviewConfigApi,
    private val api: ReplyStyleApi,
) : ReplyStyleRepository {
    override fun onInvalidation(block: () -> Unit) = registry.addInvalidationListener(block)

    override suspend fun open(host: HostProfile): ReplyStyleResult {
        val binding = registry.snapshot()?.binding ?: return ReplyStyleResult.Denied
        return access(host, binding)
    }

    private suspend fun ensureHost(host: HostProfile, binding: HostBinding) {
        currentCoroutineContext().ensureActive()
        val endpoint = registry.snapshot()
        if (endpoint == null || endpoint.binding !== binding || endpoint.isRevoked ||
            endpoint.baseUrl != host.baseUrl || profiles.activeProfile.value != host ||
            expiry.isExpired(host) || !MobileScope.isMobileOwner(host.scope)
        ) throw ReplyStyleFailure(ReplyStyleResult.Denied)
    }

    private inner class DraftAccess(
        private val host: HostProfile,
        private val binding: HostBinding,
        private val identity: ReplyStyleIdentity,
    ) {
        val owner = DraftOwner(binding, identity)

        private suspend fun <T> call(request: suspend () -> Response<T>): T {
            ensureHost(host, binding)
            val response = request()
            ensureHost(host, binding)
            if (response.code() == 401) expiry.expire(host)
            if (response.code() in deniedDraftStatuses) {
                response.errorBody()?.close()
                throw PersonalDraftFailure(PersonalDraftOutcome.Denied)
            }
            if (!response.isSuccessful) {
                throw PersonalDraftFailure(personalDraftFailure(response.code(), response.errorBody()?.string()))
            }
            return response.body() ?: throw PersonalDraftFailure(PersonalDraftOutcome.InvalidReply)
        }

        private suspend fun verifyOwner() {
            if (call { api.context(binding) } != identity) throw PersonalDraftFailure(PersonalDraftOutcome.Denied)
        }

        private suspend fun denyChangedOwner() {
            try {
                verifyOwner()
            } catch (failure: PersonalDraftFailure) {
                if (failure.outcome == PersonalDraftOutcome.Denied) throw failure
            } catch (_: IOException) {
                ensureHost(host, binding)
            } catch (_: SerializationException) {
                ensureHost(host, binding)
            }
        }

        private fun requireCurrent(isCurrent: () -> Boolean, refusal: String) {
            if (!isCurrent()) throw PersonalDraftFailure(PersonalDraftOutcome.Refused(refusal))
        }

        private suspend fun <T> post(request: suspend () -> Response<T>): T = try {
            call(request)
        } catch (failure: PersonalDraftFailure) {
            if (failure.outcome != PersonalDraftOutcome.Denied) denyChangedOwner()
            throw failure
        }

        private suspend fun examplesAfterApply(): List<String> {
            try {
                return examples()
            } catch (failure: PersonalDraftFailure) {
                if (failure.outcome == PersonalDraftOutcome.Denied) throw failure
            } catch (_: IOException) {
                ensureHost(host, binding)
            } catch (_: SerializationException) {
                ensureHost(host, binding)
            }
            denyChangedOwner()
            throw PersonalDraftFailure(PersonalDraftOutcome.Unconfirmed)
        }

        private suspend fun examples(): List<String> {
            val style = call { api.style(binding, identity.accountId) }
            if (!style.matches(identity)) throw PersonalDraftFailure(PersonalDraftOutcome.Denied)
            return style.examples.map {
                it.exampleId ?: throw PersonalDraftFailure(PersonalDraftOutcome.InvalidReply)
            }.sorted()
        }

        private suspend fun <T> outcome(block: suspend () -> T): PersonalDraftOutcome<T> = try {
            PersonalDraftOutcome.Success(block())
        } catch (failure: PersonalDraftFailure) {
            failure.outcome
        } catch (_: ReplyStyleFailure) {
            PersonalDraftOutcome.Denied
        } catch (_: SerializationException) {
            PersonalDraftOutcome.InvalidReply
        } catch (_: IOException) {
            PersonalDraftOutcome.Unconfirmed
        }

        suspend fun create(
            key: String,
            input: String,
            isCurrent: () -> Boolean,
        ): PersonalDraftOutcome<PersonalDraftSource> = outcome {
            verifyOwner()
            requireCurrent(isCurrent, "draft_cancelled")
            val reply = post {
                requireCurrent(isCurrent, "draft_cancelled")
                api.createDraft(binding, CreatePersonalDraft(key, input))
            }
            verifyOwner()
            if (!ReplyStyleIdentity.validRequestId(reply.requestId) || reply.draft.isBlank()) {
                throw PersonalDraftFailure(PersonalDraftOutcome.InvalidReply)
            }
            PersonalDraftSource(reply.requestId, reply.draft, owner)
        }

        suspend fun apply(
            draft: PersonalDraftSource,
            isCurrent: () -> Boolean,
        ): PersonalDraftOutcome<StyledPersonalDraft> = outcome {
            if (draft.access != owner) throw PersonalDraftFailure(PersonalDraftOutcome.Denied)
            val before = examples()
            verifyOwner()
            requireCurrent(isCurrent, "style_changed")
            val reply = post {
                requireCurrent(isCurrent, "style_changed")
                api.applyStyle(binding, draft.requestId, ApplyPersonalStyle())
            }
            if (examplesAfterApply() != before) {
                denyChangedOwner()
                throw PersonalDraftFailure(PersonalDraftOutcome.Refused("style_changed"))
            }
            verifyOwner()
            if (reply.requestId != draft.requestId || reply.styledDraft.isBlank() || reply.styledDraft == draft.body) {
                throw PersonalDraftFailure(PersonalDraftOutcome.InvalidReply)
            }
            StyledPersonalDraft(reply.styledDraft, before)
        }

        suspend fun check(): PersonalDraftOutcome<List<String>> = outcome {
            val current = examples()
            verifyOwner()
            current
        }
    }

    private suspend fun access(
        host: HostProfile,
        binding: HostBinding,
        expected: ReplyStyleIdentity? = null,
        change: suspend (String) -> Boolean = { true },
    ): ReplyStyleResult {
        suspend fun checkHost() = ensureHost(host, binding)
        suspend fun <T> Response<T>.verified(saving: Boolean = false): T {
            checkHost()
            if (code() == 401) expiry.expire(host)
            if (!isSuccessful) {
                errorBody()?.close()
                throw ReplyStyleFailure(styleFailure(code(), saving))
            }
            return body() ?: throw IOException()
        }
        suspend fun attempt(): ReplyStyleResult {
            checkHost()
            val capabilities = snapshots.snapshot(binding).verified().capabilities
            if (capabilities?.schema != 1 || capabilities.items["personal_assist.reply_style"]?.state != "available") return if (expected == null) ReplyStyleResult.Denied else ReplyStyleResult.Retry
            val identity = api.context(binding).verified()
            if (!identity.valid || (expected != null && identity != expected)) return ReplyStyleResult.Denied
            try {
                if (!change(identity.accountId)) return ReplyStyleResult.Denied
            } catch (failure: ReplyStyleFailure) {
                if (failure.result != ReplyStyleResult.Rejected) throw failure
                checkHost()
                if (api.context(binding).verified() != identity) return ReplyStyleResult.Denied
                return ReplyStyleResult.Rejected
            }
            checkHost()
            val style = api.style(binding, identity.accountId).verified()
            if (!style.matches(identity) || api.context(binding).verified() != identity) return ReplyStyleResult.Denied
            val drafts = DraftAccess(host, binding, identity)
            return ReplyStyleResult.Ready(object : ReplyStyleSession {
                override val count = style.examples.size
                override val access: Any = drafts.owner
                override suspend fun createDraft(key: String, input: String, isCurrent: () -> Boolean) =
                    if (canRequestDraft(input)) drafts.create(key, input, isCurrent) else PersonalDraftOutcome.Rejected
                override suspend fun applyStyle(draft: PersonalDraftSource, isCurrent: () -> Boolean) =
                    drafts.apply(draft, isCurrent)
                override suspend fun checkExamples() = drafts.check()
                override suspend fun save(text: String, isCurrent: () -> Boolean) = access(host, binding, identity) { account ->
                    if (!canSave(text)) throw ReplyStyleFailure(ReplyStyleResult.Rejected)
                    if (!isCurrent()) throw ReplyStyleFailure(ReplyStyleResult.Retry)
                    api.save(binding, SaveReplyStyleExample(account, text.trim()))
                        .verified(saving = true).example.accountId == account
                }
                override suspend fun revoke(isCurrent: () -> Boolean) = access(host, binding, identity) { account ->
                    if (!isCurrent()) throw ReplyStyleFailure(ReplyStyleResult.Retry)
                    if (!api.revoke(binding, ReplyStyleAccount(account)).verified().revoked) throw IOException()
                    true
                }
            })
        }
        return try {
            attempt()
        } catch (failure: ReplyStyleFailure) {
            failure.result
        } catch (_: IOException) {
            ReplyStyleResult.Retry
        } catch (_: SerializationException) {
            ReplyStyleResult.Retry
        }
    }
}
