package com.agentflow.mobile.data.di

import com.agentflow.mobile.data.repository.AccountFailoverRepositoryImpl
import com.agentflow.mobile.data.repository.AfActionRepositoryImpl
import com.agentflow.mobile.data.repository.AfParityRepositoryImpl
import com.agentflow.mobile.data.repository.ApprovalRepositoryImpl
import com.agentflow.mobile.data.repository.BotParityRepositoryImpl
import com.agentflow.mobile.data.repository.SecretRequestRepositoryImpl
import com.agentflow.mobile.data.repository.SessionParityRepositoryImpl
import com.agentflow.mobile.domain.repository.AfParityRepository
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.domain.repository.SecretRequestRepository
import com.agentflow.mobile.domain.repository.SessionParityRepository
import com.agentflow.mobile.data.repository.EvidenceRepositoryImpl
import com.agentflow.mobile.data.repository.IncidentRepositoryImpl
import com.agentflow.mobile.data.repository.PersonalAssistRepositoryImpl
import com.agentflow.mobile.data.repository.PmWorkTasksRepositoryImpl
import com.agentflow.mobile.data.repository.BiometricKeyRepositoryImpl
import com.agentflow.mobile.data.repository.BotBrowserRepositoryImpl
import com.agentflow.mobile.data.repository.BotChatRepositoryImpl
import com.agentflow.mobile.data.repository.BotOperationsRepositoryImpl
import com.agentflow.mobile.data.repository.DeviceRepositoryImpl
import com.agentflow.mobile.data.repository.EvidenceImageRepositoryImpl
import com.agentflow.mobile.data.repository.GenUiRepositoryImpl
import com.agentflow.mobile.data.repository.HealthStudioRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.data.repository.OutboundSendRepositoryImpl
import com.agentflow.mobile.data.repository.PushRegistrationRepositoryImpl
import com.agentflow.mobile.data.repository.QuickInstructionRepositoryImpl
import com.agentflow.mobile.data.repository.SessionOverviewRepositoryImpl
import com.agentflow.mobile.data.repository.SessionRecoveryRepositoryImpl
import com.agentflow.mobile.data.repository.SessionWorkItemsRepositoryImpl
import com.agentflow.mobile.data.repository.SwarmBatchRepositoryImpl
import com.agentflow.mobile.data.repository.UpdatesRepositoryImpl
import com.agentflow.mobile.data.repository.SharedPrefsNotificationReadStore
import com.agentflow.mobile.data.repository.UsageRepositoryImpl
import com.agentflow.mobile.data.repository.ReplyStyleRepositoryImpl
import com.agentflow.mobile.data.repository.ReviewConfigRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.ReplyStyleRepository
import com.agentflow.mobile.domain.repository.ReviewConfigRepository
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.data.repository.BotStreamRepositoryImpl
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.EstopRepositoryImpl
import com.agentflow.mobile.data.repository.HostConnectionRepositoryImpl
import com.agentflow.mobile.data.repository.HostModeRepositoryImpl
import com.agentflow.mobile.data.repository.LiveSurfaceRepositoryImpl
import com.agentflow.mobile.data.repository.QaRepositoryImpl
import com.agentflow.mobile.data.repository.RoomRepositoryImpl
import com.agentflow.mobile.data.repository.SharedPrefsGenUiHoldArchive
import com.agentflow.mobile.data.repository.SharedPrefsQaResumeStore
import com.agentflow.mobile.domain.approval.OutboundSendRepository
import com.agentflow.mobile.domain.repository.AccountFailoverRepository
import com.agentflow.mobile.domain.repository.AccountManagementRepository
import com.agentflow.mobile.data.repository.AccountManagementRepositoryImpl
import com.agentflow.mobile.domain.repository.AfActionRepository
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.EvidenceRepository
import com.agentflow.mobile.domain.repository.IncidentRepository
import com.agentflow.mobile.domain.repository.NotificationReadStore
import com.agentflow.mobile.domain.repository.BiometricKeyRepository
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.DeviceRepository
import com.agentflow.mobile.domain.repository.EvidenceImageRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.HealthStudioRepository
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.PushRegistrationRepository
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.domain.repository.UsageRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.EstopRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostModeRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.PersonalAssistRepository
import com.agentflow.mobile.domain.repository.PmWorkTasksRepository
import com.agentflow.mobile.domain.repository.QaRepository
import com.agentflow.mobile.domain.repository.QaResumeStore
import com.agentflow.mobile.domain.repository.RoomRepository
import com.agentflow.mobile.domain.repository.SessionOverviewRepository
import com.agentflow.mobile.domain.repository.SessionRecoveryRepository
import com.agentflow.mobile.domain.repository.SessionWorkItemsRepository
import com.agentflow.mobile.domain.repository.SwarmBatchRepository
import com.agentflow.mobile.domain.repository.UpdatesRepository
import com.agentflow.mobile.domain.usecase.GenUiHoldArchive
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
    abstract fun bindOutboundSendRepository(impl: OutboundSendRepositoryImpl): OutboundSendRepository

    @Binds
    @Singleton
    abstract fun bindBotStreamRepository(
        impl: BotStreamRepositoryImpl,
    ): BotStreamRepository

    @Binds
    @Singleton
    abstract fun bindBotChatRepository(
        impl: BotChatRepositoryImpl,
    ): BotChatRepository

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
    abstract fun bindWorkspace(impl: WorkspaceRepository): Workspace

    @Binds
    @Singleton
    abstract fun bindReplyStyleRepository(impl: ReplyStyleRepositoryImpl): ReplyStyleRepository

    @Binds
    @Singleton
    abstract fun bindReviewConfigRepository(impl: ReviewConfigRepositoryImpl): ReviewConfigRepository

    @Binds
    @Singleton
    abstract fun bindIncidentRepository(impl: IncidentRepositoryImpl): IncidentRepository

    @Binds
    @Singleton
    abstract fun bindQuickInstructionRepository(impl: QuickInstructionRepositoryImpl): QuickInstructionRepository

    @Binds
    @Singleton
    abstract fun bindProjectSessionRepository(impl: ProjectSessionRepositoryImpl): ProjectSessionRepository

    @Binds
    @Singleton
    abstract fun bindGenUiRepository(impl: GenUiRepositoryImpl): GenUiRepository

    @Binds
    @Singleton
    abstract fun bindGenUiHoldArchive(impl: SharedPrefsGenUiHoldArchive): GenUiHoldArchive

    @Binds
    @Singleton
    abstract fun bindBiometricKeyRepository(impl: BiometricKeyRepositoryImpl): BiometricKeyRepository

    @Binds
    @Singleton
    abstract fun bindDeviceRepository(impl: DeviceRepositoryImpl): DeviceRepository

    @Binds
    @Singleton
    abstract fun bindPushRegistrationRepository(impl: PushRegistrationRepositoryImpl): PushRegistrationRepository

    @Binds
    @Singleton
    abstract fun bindEvidenceImageRepository(impl: EvidenceImageRepositoryImpl): EvidenceImageRepository

    @Binds
    @Singleton
    abstract fun bindNotificationReadStore(impl: SharedPrefsNotificationReadStore): NotificationReadStore

    @Binds
    @Singleton
    abstract fun bindHostModeRepository(impl: HostModeRepositoryImpl): HostModeRepository

    @Binds
    @Singleton
    abstract fun bindQaRepository(impl: QaRepositoryImpl): QaRepository

    @Binds
    @Singleton
    abstract fun bindQaResumeStore(impl: SharedPrefsQaResumeStore): QaResumeStore

    @Binds
    @Singleton
    abstract fun bindBotBrowserRepository(impl: BotBrowserRepositoryImpl): BotBrowserRepository

    @Binds
    @Singleton
    abstract fun bindBotOperationsRepository(impl: BotOperationsRepositoryImpl): BotOperationsRepository

    @Binds
    @Singleton
    abstract fun bindPersonalAssistRepository(impl: PersonalAssistRepositoryImpl): PersonalAssistRepository

    @Binds
    @Singleton
    abstract fun bindSessionRecoveryRepository(impl: SessionRecoveryRepositoryImpl): SessionRecoveryRepository

    @Binds
    @Singleton
    abstract fun bindDeskRealtimeRepository(impl: DeskRealtimeRepositoryImpl): DeskRealtimeRepository

    @Binds
    @Singleton
    abstract fun bindRoomRepository(impl: RoomRepositoryImpl): RoomRepository

    @Binds
    @Singleton
    abstract fun bindHealthStudioRepository(impl: HealthStudioRepositoryImpl): HealthStudioRepository

    @Binds
    @Singleton
    abstract fun bindAccountFailoverRepository(impl: AccountFailoverRepositoryImpl): AccountFailoverRepository

    @Binds
    @Singleton
    abstract fun bindAccountManagementRepository(impl: AccountManagementRepositoryImpl): AccountManagementRepository

    @Binds
    @Singleton
    abstract fun bindUpdatesRepository(impl: UpdatesRepositoryImpl): UpdatesRepository

    @Binds
    @Singleton
    abstract fun bindSessionWorkItemsRepository(impl: SessionWorkItemsRepositoryImpl): SessionWorkItemsRepository

    @Binds
    @Singleton
    abstract fun bindSecretRequestRepository(impl: SecretRequestRepositoryImpl): SecretRequestRepository

    @Binds
    @Singleton
    abstract fun bindSwarmBatchRepository(impl: SwarmBatchRepositoryImpl): SwarmBatchRepository

    @Binds
    @Singleton
    abstract fun bindPmWorkTasksRepository(impl: PmWorkTasksRepositoryImpl): PmWorkTasksRepository

    @Binds
    @Singleton
    abstract fun bindBotParityRepository(impl: BotParityRepositoryImpl): BotParityRepository

    @Binds
    @Singleton
    abstract fun bindSessionParityRepository(impl: SessionParityRepositoryImpl): SessionParityRepository

    @Binds
    @Singleton
    abstract fun bindAfParityRepository(impl: AfParityRepositoryImpl): AfParityRepository

    @Binds
    @Singleton
    abstract fun bindLiveSurfaceRepository(impl: LiveSurfaceRepositoryImpl): LiveSurfaceRepository

    @Binds
    @Singleton
    abstract fun bindSessionOverviewRepository(impl: SessionOverviewRepositoryImpl): SessionOverviewRepository
}
