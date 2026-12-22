package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.BusyInterval
import com.agentflow.mobile.core.model.DevicePresenceState
import com.agentflow.mobile.core.model.DeviceRespondOutcome
import com.agentflow.mobile.core.model.PendingDeviceQueryRequest
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalAssistOverview
import com.agentflow.mobile.core.model.PersonalQueryKind
import com.agentflow.mobile.core.model.PersonalWebHandoffStatusModel
import com.agentflow.mobile.core.model.SelectedContactShare

sealed interface PersonalAssistResult<out T> {
    data class Success<T>(val value: T) : PersonalAssistResult<T>
    data class Forbidden(val code: String, val message: String) : PersonalAssistResult<Nothing>
    data class CapabilityUnavailable(val capability: String, val message: String) : PersonalAssistResult<Nothing>
    data class PermissionChanged(val message: String) : PersonalAssistResult<Nothing>
    data class AlreadyDecided(
        val message: String,
        val latestAction: PersonalActionSummaryModel? = null,
    ) : PersonalAssistResult<Nothing>
    data class Expired(val message: String) : PersonalAssistResult<Nothing>
    data class InvalidPayload(val message: String) : PersonalAssistResult<Nothing>
    data class OwnerHostRequired(val guidance: String) : PersonalAssistResult<Nothing>
    data class Offline(val message: String) : PersonalAssistResult<Nothing>
    data class Failure(val message: String) : PersonalAssistResult<Nothing>
}

interface PersonalAssistRepository {
    fun onHostInvalidated(listener: () -> Unit): () -> Unit

    suspend fun fetchOverview(): PersonalAssistResult<PersonalAssistOverview>

    suspend fun updateDevicePresence(
        online: Boolean,
        supportedKinds: List<PersonalQueryKind>,
        ttlSecs: Long = 60L,
    ): PersonalAssistResult<DevicePresenceState>

    suspend fun fetchPendingDeviceQueries(): PersonalAssistResult<List<PendingDeviceQueryRequest>>

    suspend fun respondToDeviceQuery(
        request: PendingDeviceQueryRequest,
        accepted: Boolean,
        busyIntervals: List<BusyInterval>? = null,
        selectedContact: SelectedContactShare? = null,
    ): PersonalAssistResult<DeviceRespondOutcome>

    suspend fun listPersonalActions(): PersonalAssistResult<List<PersonalActionSummaryModel>>

    suspend fun getPersonalAction(actionId: String): PersonalAssistResult<PersonalActionSummaryModel>

    suspend fun approvePersonalAction(
        action: PersonalActionSummaryModel,
    ): PersonalAssistResult<PersonalActionSummaryModel>

    suspend fun rejectPersonalAction(
        actionId: String,
        reason: String? = null,
    ): PersonalAssistResult<PersonalActionSummaryModel>

    suspend fun executePersonalAction(
        action: PersonalActionSummaryModel,
    ): PersonalAssistResult<PersonalActionSummaryModel>

    suspend fun reconcilePersonalAction(actionId: String): PersonalAssistResult<PersonalActionSummaryModel>

    suspend fun fetchWebHandoffSessionStatus(
        sessionId: String,
    ): PersonalAssistResult<PersonalWebHandoffStatusModel>
}
