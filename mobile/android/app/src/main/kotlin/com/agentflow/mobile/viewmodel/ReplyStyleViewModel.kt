package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.ReplyStyleRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject

@HiltViewModel
class ReplyStyleViewModel @Inject constructor(private val repository: ReplyStyleRepository) : ViewModel() {
    fun onInvalidation(block: () -> Unit) = repository.onInvalidation(block)
    suspend fun open(host: HostProfile) = repository.open(host)
}
