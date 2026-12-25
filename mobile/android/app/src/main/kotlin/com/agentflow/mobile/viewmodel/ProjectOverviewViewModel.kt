package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import com.agentflow.mobile.domain.repository.ProjectOverviewRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject

@HiltViewModel
class ProjectOverviewViewModel @Inject constructor(
    val repository: ProjectOverviewRepository,
) : ViewModel()
