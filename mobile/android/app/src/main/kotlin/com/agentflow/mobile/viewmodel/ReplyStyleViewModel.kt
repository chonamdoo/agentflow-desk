package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.ReplyStyleRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.Flow

@HiltViewModel
class ReplyStyleViewModel @Inject constructor(
    private val repository: ReplyStyleRepository,
    private val realtime: DeskRealtimeRepository,
) : ViewModel() {
    fun onInvalidation(block: () -> Unit) = repository.onInvalidation(block)
    fun events(): Flow<DeskRealtimeEvent> = realtime.observePersonalEvents()
    internal fun authority(host: HostProfile, scope: CoroutineScope) =
        PersonalAuthority(scope) { repository.open(host) }
}
