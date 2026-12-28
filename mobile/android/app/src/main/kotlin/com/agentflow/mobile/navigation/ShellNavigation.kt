package com.agentflow.mobile.navigation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.input.key.Key
import androidx.navigation3.runtime.NavKey
import com.agentflow.mobile.core.designsystem.components.nara.NaraPhoneLock
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMobileDepth
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.NotificationDeepLinkTarget
import com.agentflow.mobile.core.model.RegisteredProject

@Immutable
internal data class ShellUiState(
    val tab: TopLevelTab?,
    val pendingConfirmCount: Int,
    val showingBots: Boolean = false,
    val projectDetail: Boolean = false,
    val projectTarget: Boolean = false,
) {
    val selectedTab: TopLevelTab?
        get() = if (tab == TopLevelTab.HOME && projectTarget) TopLevelTab.PROJECTS else tab

    fun showsTabs(tablet: Boolean, splitProjects: Boolean): Boolean = when {
        showingBots -> AgentFlowMobileDepth.BOT_DIRECTORY.showsTabs(tablet)
        tab == TopLevelTab.PROJECTS && projectDetail -> AgentFlowMobileDepth.PROJECT_DETAIL.showsTabs(splitProjects)
        tab != null -> AgentFlowMobileDepth.ROOT.showsTabs(tablet)
        else -> AgentFlowMobileDepth.TASK.showsTabs(tablet)
    }
}

internal fun shellUiState(current: NavKey, pendingConfirmCount: Int, projectDetail: Boolean = false, projectTarget: Boolean = false) =
    ShellUiState(
        tab = TopLevelTab.entries.firstOrNull { it.destination == current },
        pendingConfirmCount = pendingConfirmCount,
        showingBots = current == AppDestination.Bots,
        projectDetail = projectDetail,
        projectTarget = projectTarget,
    )

@Immutable
internal sealed interface ShellAction {
    data class SelectTab(val tab: TopLevelTab) : ShellAction
    data class Open(val destination: AppDestination) : ShellAction
    data class Notification(val target: NotificationDeepLinkTarget) : ShellAction
    data object Back : ShellAction
}

internal fun shellShortcut(key: Key): ShellAction? = when (key) {
    Key.K -> ShellAction.Open(AppDestination.Search())
    Key.Comma -> ShellAction.Open(AppDestination.Settings())
    Key.Two -> ShellAction.SelectTab(TopLevelTab.PROJECTS)
    Key.Three -> ShellAction.SelectTab(TopLevelTab.HOME)
    Key.Five -> ShellAction.SelectTab(TopLevelTab.APPROVALS)
    Key.Six -> ShellAction.Open(AppDestination.Bots)
    else -> null
}

internal fun MutableList<NavKey>.ensureShellRoot() {
    if (isEmpty() || first() == AppDestination.Bots) add(0, AppDestination.Home)
}

@Composable
internal fun MutableList<NavKey>.rememberSettingsCloseFor(child: AppDestination): (() -> Unit)? =
    remember(this, child) { settingsCloseFor(child) }

internal fun MutableList<NavKey>.settingsCloseFor(child: AppDestination): (() -> Unit)? {
    val index = indexOfLast { it == child }
    if (index < 2) return null
    val parent = this[index - 1] as? AppDestination.Settings ?: return null
    return {
        if (lastIndex == index && last() == child && this[index - 1] == parent) {
            dispatchShell(ShellAction.Back)
            dispatchShell(ShellAction.Back)
        }
    }
}

private fun AppDestination.belongsToOneHost(): Boolean = when (this) {
    is AppDestination.Approval,
    is AppDestination.EvidenceDetail,
    is AppDestination.ProjectSession,
    is AppDestination.BotThread,
    is AppDestination.RoomThread,
    is AppDestination.QaDetail,
    -> true
    AppDestination.Home,
    AppDestination.Approvals,
    is AppDestination.Projects,
    is AppDestination.Search,
    AppDestination.Bots,
    AppDestination.Notifications,
    AppDestination.GlobalHalt,
    is AppDestination.Settings,
    AppDestination.AppUpdates,
    AppDestination.Scope,
    AppDestination.Usage,
    AppDestination.Incidents,
    AppDestination.Pairing,
    is AppDestination.Reference,
    AppDestination.BotCatalog,
    AppDestination.Schedules,
    AppDestination.HealthStudio,
    AppDestination.PersonalAssistant,
    AppDestination.QaList,
    AppDestination.HostModeDetail,
    -> false
}

internal fun isSameHostPairing(first: HostProfile?, second: HostProfile?): Boolean =
    first?.id == second?.id &&
        first?.baseUrl == second?.baseUrl &&
        first?.pairedAtEpochMs == second?.pairedAtEpochMs

internal fun MutableList<NavKey>.followActiveHost(previous: HostProfile?, current: HostProfile?) {
    if (previous == null || previous == current) return
    if (!isSameHostPairing(previous, current)) {
        removeAll { (it as? AppDestination)?.belongsToOneHost() == true }
        ensureShellRoot()
    } else if (lastOrNull() is AppDestination.ProjectSession) {
        dispatchShell(ShellAction.Back)
    }
}

internal fun MutableList<NavKey>.dispatchShell(action: ShellAction) {
    ensureShellRoot()
    when (action) {
        is ShellAction.SelectTab -> {
            if (size == 1 && first() == action.tab.destination) return
            clear()
            add(action.tab.destination)
        }
        ShellAction.Back -> if (size > 1) removeAt(lastIndex)
        is ShellAction.Open -> {
            if (last() == action.destination) return
            if (action.destination == AppDestination.Bots && contains(AppDestination.Bots)) {
                while (last() != AppDestination.Bots) removeAt(lastIndex)
            } else {
                add(action.destination)
            }
        }
        is ShellAction.Notification -> openNotification(action.target)
    }
}

internal data class SavedConversationRef(
    val projectId: String,
    val sessionId: String,
)

internal sealed interface StartupRestoreDecision {
    data object Wait : StartupRestoreDecision
    data object LockHost : StartupRestoreDecision
    data class OpenSession(val destination: AppDestination.ProjectSession) : StartupRestoreDecision
}

internal fun decideStartupRestore(
    hostId: String?,
    restoredHostId: String?,
    snapshotLoaded: Boolean,
    projects: List<RegisteredProject>,
    hasDeepLink: Boolean,
    hasUserActivityOnHome: Boolean,
    backStackIsRootHome: Boolean,
    saved: SavedConversationRef?,
): StartupRestoreDecision {
    if (hostId.isNullOrBlank() || restoredHostId == hostId) return StartupRestoreDecision.Wait
    if (hasDeepLink || hasUserActivityOnHome || !backStackIsRootHome) {
        return StartupRestoreDecision.LockHost
    }
    if (!snapshotLoaded) return StartupRestoreDecision.Wait
    val target = resolveStartupDestination(projects, saved)
    return if (target is AppDestination.ProjectSession) {
        StartupRestoreDecision.OpenSession(target)
    } else {
        StartupRestoreDecision.LockHost
    }
}

internal fun resolveStartupDestination(
    projects: List<RegisteredProject>,
    saved: SavedConversationRef?,
): AppDestination {
    val activeSessions = projects.flatMap { project ->
        project.sessions
            .filter { !it.isArchived && !it.isSideChat }
            .map { session -> Triple(project, session, session.updatedAtEpochMs) }
    }
    if (saved != null) {
        activeSessions.firstOrNull { (project, session, _) ->
            project.projectId == saved.projectId && session.sessionId == saved.sessionId
        }?.let { (project, session, _) ->
            return AppDestination.ProjectSession(session.sessionId, project.name)
        }
        activeSessions
            .filter { (project, _, _) -> project.projectId == saved.projectId }
            .maxByOrNull { (_, _, updatedAt) -> updatedAt }
            ?.let { (project, session, _) ->
                return AppDestination.ProjectSession(session.sessionId, project.name)
            }
    }
    activeSessions
        .maxByOrNull { (_, _, updatedAt) -> updatedAt }
        ?.let { (project, session, _) ->
            return AppDestination.ProjectSession(session.sessionId, project.name)
        }
    return AppDestination.Home
}

internal fun shellNavigationDepth(backStack: List<NavKey>): Int = backStack.size.coerceAtLeast(1)

internal fun isWithinPhoneDepthLimit(backStack: List<NavKey>): Boolean =
    shellNavigationDepth(backStack) <= NaraPhoneLock.MAX_PHONE_DEPTH

private fun MutableList<NavKey>.openNotification(target: NotificationDeepLinkTarget) {
    fun openThread(thread: AppDestination) {
        if (last() == thread) return
        dispatchShell(ShellAction.Open(AppDestination.Bots))
        add(thread)
    }
    when (target) {
        is NotificationDeepLinkTarget.BotThread -> openThread(AppDestination.BotThread(target.botId))
        is NotificationDeepLinkTarget.RoomThread -> openThread(AppDestination.RoomThread(target.roomId))
        is NotificationDeepLinkTarget.Approval -> {
            dispatchShell(ShellAction.SelectTab(TopLevelTab.APPROVALS))
            add(AppDestination.Approval(target.approvalId))
        }
        is NotificationDeepLinkTarget.ProjectSession -> {
            dispatchShell(ShellAction.SelectTab(TopLevelTab.PROJECTS))
            add(AppDestination.ProjectSession(target.sessionId, target.projectName))
        }
        is NotificationDeepLinkTarget.QaDetail -> with(target.anchor) {
            dispatchShell(ShellAction.SelectTab(TopLevelTab.HOME))
            add(AppDestination.QaList)
            add(AppDestination.QaDetail(afRun, requestId, attempt, platform?.wire))
        }
        NotificationDeepLinkTarget.NotificationsInbox -> {
            dispatchShell(ShellAction.SelectTab(TopLevelTab.HOME))
            add(AppDestination.Notifications)
        }
    }
}
