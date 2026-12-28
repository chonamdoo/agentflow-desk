package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.NaraResponsiveMetrics

enum class NaraLayoutTier {
    PHONE,
    NARROW,
    MEDIUM,
    WIDE,
    ;

    val showsPersistentLeftList: Boolean
        get() = this == MEDIUM || this == WIDE

    val showsPersistentRightPanel: Boolean
        get() = this == WIDE

    val showsBottomTabs: Boolean
        get() = this == PHONE

    val showsNavToggle: Boolean
        get() = this == NARROW

    val showsRightPanelToggle: Boolean
        get() = this != PHONE
}

@Immutable
data class NaraViewport(
    val widthDp: Int,
    val heightDp: Int,
) {
    val tier: NaraLayoutTier
        get() = resolveNaraLayoutTier(widthDp, heightDp)

    val isCompactLandscape: Boolean
        get() = widthDp > heightDp && heightDp <= NaraResponsiveMetrics.compactLandscapeMaxHeight.value.toInt()

    val isPhoneLandscape: Boolean
        get() = widthDp > heightDp && heightDp < NaraResponsiveMetrics.phoneLandscapeMaxHeight.value.toInt()

    val leftSidebarWidth: Dp
        get() = when {
            widthDp >= NaraResponsiveMetrics.wideSidebarMinWidth.value.toInt() -> NaraResponsiveMetrics.sidebarWideWidth
            else -> NaraResponsiveMetrics.sidebarCompactWidth
        }

    val drawerMaxWidth: Dp
        get() = minOf(NaraResponsiveMetrics.drawerMaxWidth, widthDp.dp.coerceAtLeast(AgentFlowSpacing.zero))

    fun rightPanelWidth(isWideLive: Boolean = false): Dp = when (tier) {
        NaraLayoutTier.WIDE -> if (isWideLive) {
            NaraResponsiveMetrics.rightPanelLiveWideWidth
        } else {
            NaraResponsiveMetrics.rightPanelWideWidth
        }
        NaraLayoutTier.MEDIUM -> {
            val cap = if (isWideLive) {
                NaraResponsiveMetrics.rightPanelLiveMediumMaxWidth
            } else {
                NaraResponsiveMetrics.rightPanelWideWidth
            }
            minOf((widthDp * NaraResponsiveMetrics.MEDIUM_OVERLAY_WIDTH_FRACTION).dp, cap)
        }
        NaraLayoutTier.NARROW -> {
            minOf(
                NaraResponsiveMetrics.rightPanelWideWidth,
                (widthDp.dp - NaraResponsiveMetrics.narrowOverlayEdgeInset).coerceAtLeast(AgentFlowSpacing.zero),
            )
        }
        NaraLayoutTier.PHONE -> widthDp.dp.coerceAtLeast(AgentFlowSpacing.zero)
    }

    fun hidesBottomTabs(questionDockExpanded: Boolean): Boolean =
        !tier.showsBottomTabs || (isCompactLandscape && questionDockExpanded)
}

fun resolveNaraLayoutTier(widthDp: Int, heightDp: Int): NaraLayoutTier = when {
    widthDp > heightDp && heightDp < NaraResponsiveMetrics.phoneLandscapeMaxHeight.value.toInt() -> NaraLayoutTier.PHONE
    widthDp < NaraResponsiveMetrics.narrowMinWidth.value.toInt() -> NaraLayoutTier.PHONE
    widthDp < NaraResponsiveMetrics.mediumMinWidth.value.toInt() -> NaraLayoutTier.NARROW
    widthDp < NaraResponsiveMetrics.wideMinWidth.value.toInt() -> NaraLayoutTier.MEDIUM
    else -> NaraLayoutTier.WIDE
}

@Immutable
data class NaraLayoutFoldState(
    val viewport: NaraViewport,
    val activeRightPanel: String? = DEFAULT_RIGHT_PANEL,
    val savedRightPanel: String? = null,
    val navDrawerOpen: Boolean = false,
    val rightPanelExplicitlyClosed: Boolean = false,
    val defaultRightPanel: String = DEFAULT_RIGHT_PANEL,
) {
    val tier: NaraLayoutTier
        get() = viewport.tier

    val isRightPanelOpen: Boolean
        get() = activeRightPanel != null

    val showsDockedRightPanel: Boolean
        get() = tier.showsPersistentRightPanel && activeRightPanel != null

    val showsOverlayRightPanel: Boolean
        get() = !tier.showsPersistentRightPanel && activeRightPanel != null

    fun onResize(nextWidthDp: Int, nextHeightDp: Int): NaraLayoutFoldState {
        val nextViewport = NaraViewport(nextWidthDp, nextHeightDp)
        val prevTier = viewport.tier
        val nextTier = nextViewport.tier
        if (prevTier == nextTier) {
            return copy(viewport = nextViewport)
        }
        val closesDrawer = navDrawerOpen && !nextTier.showsNavToggle
        val nextNavDrawerOpen = if (prevTier != nextTier || closesDrawer) false else navDrawerOpen

        return when {
            nextTier == NaraLayoutTier.WIDE && prevTier != NaraLayoutTier.WIDE -> {
                val restored = activeRightPanel ?: savedRightPanel ?: if (!rightPanelExplicitlyClosed) {
                    defaultRightPanel
                } else {
                    null
                }
                copy(
                    viewport = nextViewport,
                    activeRightPanel = restored,
                    savedRightPanel = null,
                    navDrawerOpen = false,
                )
            }
            nextTier.ordinal < prevTier.ordinal -> {
                val toSave = activeRightPanel ?: savedRightPanel
                copy(
                    viewport = nextViewport,
                    activeRightPanel = null,
                    savedRightPanel = toSave,
                    navDrawerOpen = false,
                )
            }
            else -> {
                copy(
                    viewport = nextViewport,
                    navDrawerOpen = nextNavDrawerOpen,
                )
            }
        }
    }

    fun toggleRightPanel(panel: String = defaultRightPanel): NaraLayoutFoldState {
        return if (activeRightPanel != null) {
            copy(
                activeRightPanel = null,
                savedRightPanel = null,
                rightPanelExplicitlyClosed = true,
            )
        } else {
            copy(
                activeRightPanel = panel,
                savedRightPanel = null,
                rightPanelExplicitlyClosed = false,
            )
        }
    }

    fun openRightPanel(panel: String): NaraLayoutFoldState =
        copy(
            activeRightPanel = panel,
            savedRightPanel = null,
            rightPanelExplicitlyClosed = false,
        )

    fun closeRightPanel(): NaraLayoutFoldState =
        copy(
            activeRightPanel = null,
            savedRightPanel = null,
            rightPanelExplicitlyClosed = true,
        )

    fun setNavDrawerOpen(open: Boolean): NaraLayoutFoldState =
        copy(navDrawerOpen = open && tier.showsNavToggle)

    fun onConversationChanged(): NaraLayoutFoldState =
        copy(
            savedRightPanel = null,
            navDrawerOpen = false,
        )

    companion object {
        const val DEFAULT_RIGHT_PANEL = "overview"

        fun initial(
            widthDp: Int,
            heightDp: Int,
            defaultRightPanel: String = DEFAULT_RIGHT_PANEL,
        ): NaraLayoutFoldState {
            val viewport = NaraViewport(widthDp, heightDp)
            return NaraLayoutFoldState(
                viewport = viewport,
                activeRightPanel = if (viewport.tier.showsPersistentRightPanel) defaultRightPanel else null,
                savedRightPanel = null,
                navDrawerOpen = false,
                rightPanelExplicitlyClosed = false,
                defaultRightPanel = defaultRightPanel,
            )
        }
    }
}

val LocalNaraQuestionDockExpanded = staticCompositionLocalOf { false }
val LocalNaraLayoutFoldState = staticCompositionLocalOf<NaraLayoutFoldState?> { null }
