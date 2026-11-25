package com.agentflow.mobile.data.di

import com.agentflow.mobile.data.repository.ApprovalRepositoryImpl
import com.agentflow.mobile.data.repository.BotStreamRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.EstopRepositoryImpl
import com.agentflow.mobile.data.repository.HostConnectionRepositoryImpl
import com.agentflow.mobile.domain.repository.ApprovalRepository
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
}
