package com.agentflow.mobile.navigation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.input.key.Key
import androidx.navigation3.runtime.NavKey
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMobileDepth
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.NotificationDeepLinkTarget

@Immutable
internal data class ShellUiState(
    val tab: TopLevelTab?,
    val pendingConfirmCount: Int,
    val showingBots: Boolean = false,
    val projectDetail: Boolean = false,
) {
    fun showsTabs(tablet: Boolean, splitProjects: Boolean): Boolean = when {
        showingBots -> AgentFlowMobileDepth.BOT_DIRECTORY.showsTabs(tablet)
        tab == TopLevelTab.PROJECTS && projectDetail -> AgentFlowMobileDepth.PROJECT_DETAIL.showsTabs(splitProjects)
        tab != null -> AgentFlowMobileDepth.ROOT.showsTabs(tablet)
        else -> AgentFlowMobileDepth.TASK.showsTabs(tablet)
    }
}

internal fun shellUiState(current: NavKey, pendingConfirmCount: Int, projectDetail: Boolean = false, chatRoot: Boolean = false) =
    ShellUiState(
        tab = TopLevelTab.entries.firstOrNull { it.destination == current } ?: TopLevelTab.CHAT.takeIf { chatRoot },
        pendingConfirmCount = pendingConfirmCount,
        showingBots = current == AppDestination.Bots,
        projectDetail = projectDetail,
    )

@Immutable
internal sealed interface ShellAction {
    data class SelectTab(val tab: TopLevelTab) : ShellAction
    data class Open(val destination: AppDestination) : ShellAction
    data class Notification(val target: NotificationDeepLinkTarget) : ShellAction
    data object Back : ShellAction
}

internal fun shellShortcut(key: Key): ShellAction? = when (key) {
    Key.K -> ShellAction.Open(AppDestination.Search)
    Key.Comma -> ShellAction.Open(AppDestination.Settings())
    Key.Two -> ShellAction.SelectTab(TopLevelTab.PROJECTS)
    Key.Three -> ShellAction.SelectTab(TopLevelTab.CHAT)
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
    is AppDestination.StopHandoff,
    -> true
    AppDestination.Home,
    AppDestination.Approvals,
    is AppDestination.Projects,
    AppDestination.Search,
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
        val chatRoot = firstOrNull() is AppDestination.ProjectSession
        removeAll { (it as? AppDestination)?.belongsToOneHost() == true }
        if (chatRoot) add(0, AppDestination.Home) else ensureShellRoot()
    } else if (isChatRoot()) {
        this[0] = AppDestination.Home
    } else if (lastOrNull() is AppDestination.ProjectSession) {
        dispatchShell(ShellAction.Back)
    }
}

internal fun List<NavKey>.isChatRoot(): Boolean = singleOrNull() is AppDestination.ProjectSession

internal fun MutableList<NavKey>.showChat(chat: AppDestination.ProjectSession) {
    if (singleOrNull() == chat) return
    clear()
    add(chat)
}

internal fun MutableList<NavKey>.openWorkTask(task: AppDestination.ProjectSession, pmSessionId: String) {
    val current = lastOrNull() as? AppDestination.ProjectSession
    if (current == null || current.sessionId == pmSessionId) add(task) else this[lastIndex] = task
}

internal fun MutableList<NavKey>.returnToPm(pm: AppDestination.ProjectSession) {
    val opened = indexOfLast { it is AppDestination.ProjectSession && it.sessionId == pm.sessionId }
    if (opened < 0) this[lastIndex] = pm else while (lastIndex > opened) removeAt(lastIndex)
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
            dispatchShell(ShellAction.SelectTab(TopLevelTab.CHAT))
            add(AppDestination.QaList)
            add(AppDestination.QaDetail(afRun, requestId, attempt, platform?.wire))
        }
        NotificationDeepLinkTarget.NotificationsInbox -> {
            dispatchShell(ShellAction.SelectTab(TopLevelTab.CHAT))
            add(AppDestination.Notifications)
        }
    }
}
