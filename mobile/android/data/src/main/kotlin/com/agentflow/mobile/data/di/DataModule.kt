package com.agentflow.mobile.data.di

import com.agentflow.mobile.data.repository.AfActionRepositoryImpl
import com.agentflow.mobile.data.repository.ApprovalRepositoryImpl
import com.agentflow.mobile.data.repository.EvidenceRepositoryImpl
import com.agentflow.mobile.data.repository.IncidentRepositoryImpl
import com.agentflow.mobile.data.repository.BotPromptRepositoryImpl
import com.agentflow.mobile.data.repository.QuickInstructionRepositoryImpl
import com.agentflow.mobile.data.repository.SharedPrefsNotificationReadStore
import com.agentflow.mobile.data.repository.UsageRepositoryImpl
import com.agentflow.mobile.data.repository.BotStreamRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.EstopRepositoryImpl
import com.agentflow.mobile.data.repository.HostConnectionRepositoryImpl
import com.agentflow.mobile.domain.repository.AfActionRepository
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.EvidenceRepository
import com.agentflow.mobile.domain.repository.IncidentRepository
import com.agentflow.mobile.domain.repository.NotificationReadStore
import com.agentflow.mobile.domain.repository.BotPromptRepository
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.domain.repository.UsageRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.EstopRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Singleton

@Module
@InstallIn(SingletonComponent::class)
abstract class DataModule {

    @Binds
    @Singleton
    abstract fun bindHostConnectionRepository(
        impl: HostConnectionRepositoryImpl,
    ): HostConnectionRepository

    @Binds
    @Singleton
    abstract fun bindDeskSnapshotRepository(
        impl: DeskSnapshotRepositoryImpl,
    ): DeskSnapshotRepository

    @Binds
    @Singleton
    abstract fun bindApprovalRepository(
        impl: ApprovalRepositoryImpl,
    ): ApprovalRepository

    @Binds
    @Singleton
    abstract fun bindBotStreamRepository(
        impl: BotStreamRepositoryImpl,
    ): BotStreamRepository

    @Binds
    @Singleton
    abstract fun bindEstopRepository(
        impl: EstopRepositoryImpl,
    ): EstopRepository

    @Binds
    @Singleton
    abstract fun bindEvidenceRepository(impl: EvidenceRepositoryImpl): EvidenceRepository

    @Binds
    @Singleton
    abstract fun bindAfActionRepository(impl: AfActionRepositoryImpl): AfActionRepository

    @Binds
    @Singleton
    abstract fun bindUsageRepository(impl: UsageRepositoryImpl): UsageRepository

    @Binds
    @Singleton
    abstract fun bindIncidentRepository(impl: IncidentRepositoryImpl): IncidentRepository

    @Binds
    @Singleton
    abstract fun bindQuickInstructionRepository(impl: QuickInstructionRepositoryImpl): QuickInstructionRepository

    @Binds
    @Singleton
    abstract fun bindBotPromptRepository(impl: BotPromptRepositoryImpl): BotPromptRepository

    @Binds
    @Singleton
    abstract fun bindNotificationReadStore(impl: SharedPrefsNotificationReadStore): NotificationReadStore
}
