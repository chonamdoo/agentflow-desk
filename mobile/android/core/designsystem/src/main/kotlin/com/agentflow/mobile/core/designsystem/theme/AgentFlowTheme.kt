package com.agentflow.mobile.core.designsystem.theme

import androidx.compose.animation.core.SpringSpec
import androidx.compose.animation.core.spring
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.shadow.Shadow
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.BuildConfig
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.StatusTone

object AgentFlowSpacing {
    val zero = GeneratedAgentFlowSpacing.zero
    val s0_5u = GeneratedAgentFlowSpacing.s0_5u
    val s1u = GeneratedAgentFlowSpacing.s1u
    val s1_5u = GeneratedAgentFlowSpacing.s1_5u
    val s2u = GeneratedAgentFlowSpacing.s2u
    val s2_5u = GeneratedAgentFlowSpacing.s2_5u
    val s3u = GeneratedAgentFlowSpacing.s3u
    val s3_5u = GeneratedAgentFlowSpacing.s3_5u
    val s4u = GeneratedAgentFlowSpacing.s4u
    val s5u = GeneratedAgentFlowSpacing.s5u
    val s6u = GeneratedAgentFlowSpacing.s6u
    val s7u = GeneratedAgentFlowSpacing.s7u
    val s8u = GeneratedAgentFlowSpacing.s8u
    val s9u = GeneratedAgentFlowSpacing.s9u
}

object AgentFlowLegacySpacing {
    val dp1 = 1.dp
    val dp3 = 3.dp
    val dp5 = 5.dp
    val dp7 = 7.dp
    val dp9 = 9.dp
    val dp11 = 11.dp
    val dp13 = 13.dp
    val dp15 = 15.dp
    val dp17 = 17.dp
    val dp18 = 18.dp
    val dp21 = 21.dp
    val dp22 = 22.dp
    val dp44 = 44.dp
    val dp56 = 56.dp
}

object AgentFlowRadius {
    val xs = GeneratedAgentFlowRadius.xs
    val sm = GeneratedAgentFlowRadius.sm
    val md = GeneratedAgentFlowRadius.md
    val lg = GeneratedAgentFlowRadius.lg
    val xl = GeneratedAgentFlowRadius.xl
    val xxl = GeneratedAgentFlowRadius.xxl
    val checkbox = 6.dp
    val sheetTop = 20.dp
    val dock = 35.dp
    val dockTab = 29.dp
    val pill = GeneratedAgentFlowRadius.pill
}

object AgentFlowLegacyRadius {
    val dp2 = 2.dp
    val dp3 = 3.dp
    val dp10 = 10.dp
    val dp18 = 18.dp
}

object AgentFlowBorder {
    val hairline = GeneratedAgentFlowBorder.hairline
    val focus = GeneratedAgentFlowBorder.focus
    val thick = GeneratedAgentFlowBorder.thick
}

object AgentFlowTypeScale {
    val heroSize = GeneratedAgentFlowTypeScale.heroSize
    val heroLineHeight = GeneratedAgentFlowTypeScale.heroLineHeight
    val displaySize = GeneratedAgentFlowTypeScale.displaySize
    val displayLineHeight = GeneratedAgentFlowTypeScale.displayLineHeight
    val h2Size = GeneratedAgentFlowTypeScale.h2Size
    val h2LineHeight = GeneratedAgentFlowTypeScale.h2LineHeight
    val titleSize = GeneratedAgentFlowTypeScale.titleSize
    val titleLineHeight = GeneratedAgentFlowTypeScale.titleLineHeight
    val bodySize = GeneratedAgentFlowTypeScale.bodySize
    val bodyLineHeight = GeneratedAgentFlowTypeScale.bodyLineHeight
    val uiSize = GeneratedAgentFlowTypeScale.uiSize
    val uiLineHeight = GeneratedAgentFlowTypeScale.uiLineHeight
    val xs2Size = GeneratedAgentFlowTypeScale.xs2Size
    val xs2LineHeight = GeneratedAgentFlowTypeScale.xs2LineHeight
    val xs3Size = GeneratedAgentFlowTypeScale.xs3Size
    val xs3LineHeight = GeneratedAgentFlowTypeScale.xs3LineHeight
}

object AgentFlowLegacyTypeScale {
    val lh14 = 14.sp
    val lh18 = 18.sp
    val lh22 = 22.sp
    val lh23 = 23.sp
    val lh24 = 24.sp
    val lh28 = 28.sp
    val size12_5 = 12.5.sp
    val size18 = 18.sp
    val size20 = 20.sp
    val size28 = 28.sp
}

object AgentFlowLetterSpacing {
    val label = 0.8.sp
    val code = 4.sp
}

object AgentFlowOpacity {
    const val TINT_BG = GeneratedAgentFlowOpacity.TINT_BG
    const val TINT_BORDER = GeneratedAgentFlowOpacity.TINT_BORDER
    const val DISABLED = GeneratedAgentFlowOpacity.DISABLED
    const val MUTED = GeneratedAgentFlowOpacity.MUTED
    const val SCRIM = GeneratedAgentFlowOpacity.SCRIM
}

object AgentFlowComponentSize {
    val iconSm = GeneratedAgentFlowComponentSize.iconSm
    val iconMd = GeneratedAgentFlowComponentSize.iconMd
    val iconLg = GeneratedAgentFlowComponentSize.iconLg
    val controlSm = GeneratedAgentFlowComponentSize.controlSm
    val controlMd = GeneratedAgentFlowComponentSize.controlMd
    val controlLg = GeneratedAgentFlowComponentSize.controlLg
    val avatarSm = GeneratedAgentFlowComponentSize.avatarSm
    val avatarMd = GeneratedAgentFlowComponentSize.avatarMd
    val composerMaxWidth = GeneratedAgentFlowComponentSize.composerMaxWidth
    val composerMinHeight = GeneratedAgentFlowComponentSize.composerMinHeight
    val composerRadius = GeneratedAgentFlowComponentSize.composerRadius
    val composerButton = GeneratedAgentFlowComponentSize.composerButton
    val composerCompactButton = GeneratedAgentFlowComponentSize.composerCompactButton
    val composerPanel = GeneratedAgentFlowComponentSize.composerPanel
    val pillSm = 34.dp
    val pillMd = 36.dp
}

object AgentFlowTopBarMetrics {
    val compactMinHeight = 62.dp
    val minHeight = 74.dp
}

object AgentFlowConversationMetrics {
    val userBubbleMaxWidth = 312.dp
}

object AgentFlowModelPickerMetrics {
    val optionMinHeight = 54.dp
    const val SHEET_HEIGHT_FRACTION = 0.94f
    val railWidth = 60.dp
    val landscapeMinWidth = 560.dp
    val landscapeOptionsWidth = 240.dp
    val optionsMaxHeight = 248.dp
    val effortListMaxHeight = 380.dp
}

object AgentFlowVoiceMetrics {
    val activeHalo = 42.dp
    val taskStopMinWidth = 62.dp
    val waveStep = 5.5.dp
    val waveStroke = 2.5.dp
    val waveInset = waveStroke / 2
}

object AgentFlowAppUpdateMetrics {
    val rowMinHeight = 68.dp
    val summaryMinHeight = 46.dp
    val entryTile = 34.dp
    val entryIcon = 19.dp
    val statusMark = 46.dp
    val alertTile = 30.dp
}

object AgentFlowDrawerMetrics {
    val panelShadow = Shadow(
        radius = BuildConfig.MOBILE_DRAWER_SHADOW_BLUR.dp,
        offset = DpOffset(BuildConfig.MOBILE_DRAWER_SHADOW_OFFSET_X.dp, 0.dp),
        color = Color(
            red = BuildConfig.MOBILE_DRAWER_SHADOW_RED,
            green = BuildConfig.MOBILE_DRAWER_SHADOW_GREEN,
            blue = BuildConfig.MOBILE_DRAWER_SHADOW_BLUE,
            alpha = BuildConfig.MOBILE_DRAWER_SHADOW_ALPHA_BYTE,
        ),
    )

    fun widthFor(viewport: Dp): Dp =
        minOf(NaraResponsiveMetrics.drawerMaxWidth, viewport - AgentFlowSpacing.s9u).coerceAtLeast(AgentFlowSpacing.zero)

    val contentInset = AgentFlowSpacing.s3u
    val headerInset = AgentFlowSpacing.s5u
    val footerInset = AgentFlowSpacing.s3u
}

object AgentFlowProjectMetrics {
    val splitMinWidth = BuildConfig.MOBILE_PROJECT_SPLIT_MIN_WIDTH.dp
    val listWidth = BuildConfig.MOBILE_PROJECT_LIST_WIDTH.dp
}

object AgentFlowDockMetrics {
    val tabletMinWidth = BuildConfig.MOBILE_TABLET_MIN_WIDTH.dp
    val horizontalInset = BuildConfig.MOBILE_TAB_HORIZONTAL_INSET.dp
    val bottomGap = BuildConfig.MOBILE_TAB_BOTTOM_GAP.dp
    val capsulePadding = BuildConfig.MOBILE_TAB_PADDING.dp
    val tabMinHeight = BuildConfig.MOBILE_TAB_HEIGHT.dp
    val tabGap = BuildConfig.MOBILE_TAB_GAP.dp
    val labelSize = GeneratedAgentFlowTypeScale.xs3Size
    val labelHeight = GeneratedAgentFlowTypeScale.xs3LineHeight
}

object AgentFlowStartMetrics {
    val panelTop = AgentFlowSpacing.s2u
    val panelBottom = AgentFlowSpacing.s3u
    val groupGap = AgentFlowSpacing.s3u
    val logoGap = AgentFlowSpacing.s3_5u
    val directoryGap = AgentFlowSpacing.s1u
    val directoryMinWidth = BuildConfig.MOBILE_START_DIRECTORY_MIN_WIDTH.dp
    val directoryIcon = AgentFlowComponentSize.iconMd + AgentFlowSpacing.s0_5u
    val directoryArrow = AgentFlowComponentSize.iconMd - AgentFlowSpacing.s0_5u
    val referenceHeader = AgentFlowLegacySpacing.dp56
    val referenceComposerGap = AgentFlowLegacySpacing.dp3
    val logo = BuildConfig.START_LOGO.dp
    fun heading(width: Int) = (width * BuildConfig.MOBILE_START_HEADING_WIDTH_PERMILLE / 1000f)
        .coerceIn(BuildConfig.MOBILE_START_HEADING_SIZE.toFloat(), BuildConfig.MOBILE_START_HEADING_MAX.toFloat()).sp

    val headingLineRatio = BuildConfig.MOBILE_START_HEADING_LINE_PERCENT / 100f
    fun headingLine(width: Int, density: Density) = with(density) {
        (heading(width) * headingLineRatio).roundToPx().toSp()
    }
    val rowGap = BuildConfig.MOBILE_START_STACKED_ROW_GAP.dp
    val cardPadding = AgentFlowSpacing.s3u + AgentFlowBorder.hairline
    private val roomyHeight = 368.dp
    private val recentRowHeight = 84.dp
    fun compact(available: Dp, hasRecent: Boolean, fontScale: Float) =
        available < (if (hasRecent) roomyHeight + recentRowHeight else roomyHeight) * fontScale.coerceAtLeast(1f)
    fun stacked(width: Int) = width >= BuildConfig.MOBILE_START_STACKED_MIN_WIDTH
    fun horizontalInset(stacked: Boolean) = if (stacked) AgentFlowSpacing.s4u else AgentFlowSpacing.s3u
    fun cardMinHeight(stacked: Boolean) =
        if (stacked) BuildConfig.MOBILE_START_STACKED_CARD_HEIGHT.dp else BuildConfig.MOBILE_START_CARD_HEIGHT.dp
    val statusBorder = BuildConfig.MOBILE_STATUS_DOT_BORDER.dp
    val statusDot = BuildConfig.MOBILE_STATUS_DOT_SIZE.dp + statusBorder * 2
}

object AgentFlowComposerMetrics {
    val topGap = AgentFlowSpacing.s2u
    fun horizontalInset(width: Int) = if (AgentFlowStartMetrics.stacked(width)) {
        BuildConfig.MOBILE_ANDROID_WIDE_COMPOSER_HORIZONTAL_INSET.dp
    } else AgentFlowSpacing.s2u
    val minHeight = BuildConfig.MOBILE_ANDROID_COMPOSER_HEIGHT.dp
    val compactMinHeight = 96.dp
    val controlInset = BuildConfig.MOBILE_ANDROID_COMPOSER_CONTROL_INSET.dp
    val compactControlInset = AgentFlowSpacing.s1u
    val compactTopInset = AgentFlowSpacing.s1u
    val imeTopInset = AgentFlowSpacing.s1u
    val bottomGap = BuildConfig.MOBILE_COMPOSER_TAB_GAP.dp
    val topInset = (minHeight - AgentFlowComponentSize.controlMd * 2 - controlInset).coerceAtLeast(AgentFlowSpacing.s0_5u)
    val sideInset = AgentFlowSpacing.s3u
    val textInset = AgentFlowSpacing.s4u
    val inputVerticalInset = AgentFlowSpacing.s1_5u
    val attachmentGap = AgentFlowSpacing.s3u - inputVerticalInset
    val inputMaxHeight = 132.dp
    const val INPUT_MAX_SCREEN_FRACTION = 0.24f
    val directoryMaxHeight = 220.dp
    val attachmentNameMaxWidth = 160.dp
}

object AgentFlowWorkingCardMetrics {
    val horizontalInset = 15.dp
    val compactVerticalInset = 11.dp
    val detailVerticalInset = 13.dp
    val headerGap = 11.dp
}

object NaraQuestionDockMetrics {
    val phoneSideMargin = AgentFlowSpacing.s3u
    val desktopSideMargin = AgentFlowSpacing.s5u
    val phoneHorizontalPadding = AgentFlowSpacing.s3u
    val desktopHorizontalPadding = AgentFlowSpacing.s4u
    val collapsedBarMinHeight = 44.dp
    val optionMinHeight = 48.dp
    val indicatorSize = 20.dp
    val actionVisualMinWidth = 80.dp
    val actionVisualMinHeight = 40.dp
    val actionTouchMinWidth = 84.dp
    val compactLandscapeMaxHeight = 380.dp
    val compactLandscapeOptionsMaxHeight = 208.dp
    val portraitOptionsMaxHeight = 400.dp
    val desktopOptionsMaxHeight = 430.dp
    val defaultAvailableHeight = 740.dp
    val minSideBySideInputWidth = 120.dp
    val composerOverlap = AgentFlowSpacing.s5u
    val composerMaxWidth = AgentFlowComponentSize.composerMaxWidth
    const val PORTRAIT_HEIGHT_FRACTION = 0.46f
    const val DESKTOP_HEIGHT_FRACTION = 0.50f
}

object NaraResponsiveMetrics {
    val wideMinWidth = 1180.dp
    val mediumMinWidth = 860.dp
    val narrowMinWidth = 600.dp
    val wideSidebarMinWidth = 1024.dp
    val phoneLandscapeMaxHeight = 480.dp
    val compactLandscapeMaxHeight = 380.dp
    val sidebarWideWidth = 248.dp
    val sidebarCompactWidth = 216.dp
    val drawerMaxWidth = 304.dp
    val rightPanelWideWidth = 400.dp
    val rightPanelLiveWideWidth = 560.dp
    val rightPanelLiveMediumMaxWidth = 480.dp
    val narrowOverlayEdgeInset = 56.dp
    val overlayGap = AgentFlowSpacing.s2u
    const val MEDIUM_OVERLAY_WIDTH_FRACTION = 0.6f
}

object AgentFlowDuration {
    const val dur1Ms = GeneratedAgentFlowDuration.dur1Ms
    const val dur2Ms = GeneratedAgentFlowDuration.dur2Ms
    const val dur3Ms = GeneratedAgentFlowDuration.dur3Ms
    const val dur4Ms = GeneratedAgentFlowDuration.dur4Ms
}

object AgentFlowMotion {
    const val SPRING_DAMPING_RATIO = 0.75f
    const val SPRING_STIFFNESS = 420f
    const val PRESS_SCALE = GeneratedAgentFlowMotion.PRESS_SCALE
    const val CHIP_PRESS_SCALE = 0.96f

    fun <T> springSpec(): SpringSpec<T> = spring(
        dampingRatio = SPRING_DAMPING_RATIO,
        stiffness = SPRING_STIFFNESS,
    )
}

@Immutable
data class VoiceComposerColors(
    val fg: Color,
    val sub: Color,
    val chip: Color,
    val panel: Color,
    val line: Color,
)

private val lightVoiceComposer = VoiceComposerColors(
    fg = GeneratedAgentFlowLightColors.fg,
    sub = GeneratedAgentFlowLightColors.fg3,
    chip = GeneratedAgentFlowLightColors.s2,
    panel = GeneratedAgentFlowLightColors.s1,
    line = GeneratedAgentFlowLightColors.line,
)

private val darkVoiceComposer = VoiceComposerColors(
    fg = GeneratedAgentFlowDarkColors.fg,
    sub = GeneratedAgentFlowDarkColors.fg3,
    chip = GeneratedAgentFlowDarkColors.s2,
    panel = GeneratedAgentFlowDarkColors.s1,
    line = GeneratedAgentFlowDarkColors.line,
)

@Immutable
data class AgentFlowColors(
    val isDark: Boolean,
    val bg: Color,
    val sunk: Color,
    val s1: Color,
    val lift: Color,
    val ambs: Color,
    val s2: Color,
    val s3: Color,
    val fg: Color,
    val fg2: Color,
    val fg3: Color,
    val fg4: Color,
    val hl: Color,
    val hl2: Color,
    val line: Color,
    val line2: Color,
    val hov: Color,
    val sel: Color,
    val tint: Color,
    val edge: Color,
    val mkl: Color,
    val scrim: Color,
    val ember: Color,
    val emberInk: Color,
    val running: Color,
    val needs: Color,
    val done: Color,
    val failed: Color,
    val idle: Color,
    val refusal: Color,
    val sealed: Color,
    val human: Color,
    val merged: Color,
    val taint: Color,
    val amb: Color,
    val diffAdd: Color,
    val diffDel: Color,
    val ring: Color,
    val agent1: Color,
    val agent2: Color,
    val agent3: Color,
    val agent4: Color,
    val agent5: Color,
    val agent6: Color,
    val agent7: Color,
    val tileBg: Color = s1,
    val tileFg: Color = ring,
    val action: Color = fg,
    val actionInk: Color = bg,
    val secondaryAction: Color = if (isDark) s3 else s2,
    val accent: Color = needs,
    val accentTint: Color = tileBg,
    val accentTintInk: Color = tileFg,
    val sheetBg: Color = if (isDark) s1 else bg,
    val userBubble: Color = s2,
    val userBubbleInk: Color = fg,
) {
    val voiceComposer: VoiceComposerColors
        get() = if (isDark) darkVoiceComposer else lightVoiceComposer

    fun mobileShell(): AgentFlowColors = copy(
        s2 = Color(if (isDark) BuildConfig.SHELL_S2_DARK else BuildConfig.SHELL_S2_LIGHT),
        fg = Color(if (isDark) BuildConfig.SHELL_FG_DARK else BuildConfig.SHELL_FG_LIGHT),
        fg2 = Color(if (isDark) BuildConfig.SHELL_FG2_DARK else BuildConfig.SHELL_FG2_LIGHT),
        fg3 = Color(if (isDark) BuildConfig.SHELL_FG3_DARK else BuildConfig.SHELL_FG3_LIGHT),
        fg4 = Color(if (isDark) BuildConfig.SHELL_FG4_DARK else BuildConfig.SHELL_FG4_LIGHT),
        line = Color(if (isDark) BuildConfig.SHELL_LINE_DARK else BuildConfig.SHELL_LINE_LIGHT),
        line2 = Color(if (isDark) BuildConfig.SHELL_LINE2_DARK else BuildConfig.SHELL_LINE2_LIGHT),
        accent = Color(if (isDark) BuildConfig.SHELL_ACTION_DARK else BuildConfig.SHELL_ACTION_LIGHT),
        accentTint = Color(if (isDark) BuildConfig.SHELL_TILE_BG_DARK else BuildConfig.SHELL_TILE_BG_LIGHT),
        accentTintInk = Color(if (isDark) BuildConfig.SHELL_TILE_FG_DARK else BuildConfig.SHELL_TILE_FG_LIGHT),
        done = Color(if (isDark) BuildConfig.SHELL_DONE_DARK else BuildConfig.SHELL_DONE_LIGHT),
        bg = Color(if (isDark) BuildConfig.SHELL_CANVAS_DARK else BuildConfig.SHELL_CANVAS_LIGHT),
    )

    val liftControl: Color
        get() = if (isDark) s2 else Color(0xFFFFFFFF)

    val mobileSurface: Color
        get() = Color(if (isDark) BuildConfig.SHELL_S1_DARK else BuildConfig.SHELL_S1_LIGHT)

    val mint: Color
        get() = Color(if (isDark) BuildConfig.SHELL_MINT_DARK else BuildConfig.SHELL_MINT_LIGHT)

    val mintSoft: Color
        get() = Color(if (isDark) BuildConfig.SHELL_MINT_SOFT_DARK else BuildConfig.SHELL_MINT_SOFT_LIGHT)

    val mintInk: Color
        get() = Color(if (isDark) BuildConfig.SHELL_MERGED_DARK else BuildConfig.SHELL_MERGED_LIGHT)

    val menuBackground: Color
        get() = Color(if (isDark) BuildConfig.DRAWER_DARK else BuildConfig.DRAWER_LIGHT)

    val menuScrim: Color
        get() = Color.Black.copy(alpha = 0.45f)

    val ok: Color
        get() = diffAdd

    fun accessibleToneTextColor(tone: StatusTone): Color = when {
        tone == StatusTone.IDLE -> fg2
        !isDark && tone in setOf(
            StatusTone.RUNNING,
            StatusTone.NEEDS,
            StatusTone.DONE,
            StatusTone.FAILED,
            StatusTone.HUMAN,
        ) -> fg2
        else -> toneColor(tone)
    }

    fun toneColor(tone: StatusTone): Color = when (tone) {
        StatusTone.IDLE -> idle
        StatusTone.RUNNING -> running
        StatusTone.NEEDS -> needs
        StatusTone.FAILED -> failed
        StatusTone.DONE -> done
        StatusTone.HUMAN -> human
        StatusTone.MERGED -> merged
        StatusTone.REFUSAL -> refusal
        StatusTone.SEALED -> sealed
        StatusTone.TAINT -> taint
    }

    fun agentHue(slot: AgentHueSlot): Color = when (slot) {
        AgentHueSlot.SLOT_1 -> agent1
        AgentHueSlot.SLOT_2 -> agent2
        AgentHueSlot.SLOT_3 -> agent3
        AgentHueSlot.SLOT_4 -> agent4
        AgentHueSlot.SLOT_5 -> agent5
        AgentHueSlot.SLOT_6 -> agent6
        AgentHueSlot.SLOT_7 -> agent7
    }
}

val AgentFlowDarkColors = AgentFlowColors(
    isDark = true,
    bg = GeneratedAgentFlowDarkColors.bg,
    sunk = GeneratedAgentFlowDarkColors.sunk,
    s1 = GeneratedAgentFlowDarkColors.s1,
    lift = GeneratedAgentFlowDarkColors.lift,
    ambs = GeneratedAgentFlowDarkColors.ambs,
    s2 = GeneratedAgentFlowDarkColors.s2,
    s3 = GeneratedAgentFlowDarkColors.s3,
    fg = GeneratedAgentFlowDarkColors.fg,
    fg2 = GeneratedAgentFlowDarkColors.fg2,
    fg3 = GeneratedAgentFlowDarkColors.fg3,
    fg4 = GeneratedAgentFlowDarkColors.fg4,
    hl = GeneratedAgentFlowDarkColors.hl,
    hl2 = GeneratedAgentFlowDarkColors.hl2,
    line = GeneratedAgentFlowDarkColors.line,
    line2 = GeneratedAgentFlowDarkColors.line2,
    hov = GeneratedAgentFlowDarkColors.hov,
    sel = GeneratedAgentFlowDarkColors.sel,
    tint = GeneratedAgentFlowDarkColors.tint,
    edge = GeneratedAgentFlowDarkColors.edge,
    mkl = GeneratedAgentFlowDarkColors.mkl,
    scrim = GeneratedAgentFlowDarkColors.scrim,
    ember = GeneratedAgentFlowDarkColors.ember,
    emberInk = GeneratedAgentFlowDarkColors.emberInk,
    running = GeneratedAgentFlowDarkColors.running,
    needs = GeneratedAgentFlowDarkColors.needs,
    done = GeneratedAgentFlowDarkColors.done,
    failed = GeneratedAgentFlowDarkColors.failed,
    idle = GeneratedAgentFlowDarkColors.idle,
    refusal = GeneratedAgentFlowDarkColors.refusal,
    sealed = GeneratedAgentFlowDarkColors.sealed,
    human = GeneratedAgentFlowDarkColors.human,
    merged = GeneratedAgentFlowDarkColors.merged,
    taint = GeneratedAgentFlowDarkColors.taint,
    amb = GeneratedAgentFlowDarkColors.amb,
    diffAdd = GeneratedAgentFlowDarkColors.diffAdd,
    diffDel = GeneratedAgentFlowDarkColors.diffDel,
    ring = GeneratedAgentFlowDarkColors.ring,
    agent1 = GeneratedAgentFlowDarkColors.agent1,
    agent2 = GeneratedAgentFlowDarkColors.agent2,
    agent3 = GeneratedAgentFlowDarkColors.agent3,
    agent4 = GeneratedAgentFlowDarkColors.agent4,
    agent5 = GeneratedAgentFlowDarkColors.agent5,
    agent6 = GeneratedAgentFlowDarkColors.agent6,
    agent7 = GeneratedAgentFlowDarkColors.agent7,
    tileBg = GeneratedAgentFlowDarkColors.tileBg,
    tileFg = GeneratedAgentFlowDarkColors.tileFg,
    action = GeneratedAgentFlowDarkColors.action,
    actionInk = GeneratedAgentFlowDarkColors.actionInk,
)

val AgentFlowLightColors = AgentFlowColors(
    isDark = false,
    bg = GeneratedAgentFlowLightColors.bg,
    sunk = GeneratedAgentFlowLightColors.sunk,
    s1 = GeneratedAgentFlowLightColors.s1,
    lift = GeneratedAgentFlowLightColors.lift,
    ambs = GeneratedAgentFlowLightColors.ambs,
    s2 = GeneratedAgentFlowLightColors.s2,
    s3 = GeneratedAgentFlowLightColors.s3,
    fg = GeneratedAgentFlowLightColors.fg,
    fg2 = GeneratedAgentFlowLightColors.fg2,
    fg3 = GeneratedAgentFlowLightColors.fg3,
    fg4 = GeneratedAgentFlowLightColors.fg4,
    hl = GeneratedAgentFlowLightColors.hl,
    hl2 = GeneratedAgentFlowLightColors.hl2,
    line = GeneratedAgentFlowLightColors.line,
    line2 = GeneratedAgentFlowLightColors.line2,
    hov = GeneratedAgentFlowLightColors.hov,
    sel = GeneratedAgentFlowLightColors.sel,
    tint = GeneratedAgentFlowLightColors.tint,
    edge = GeneratedAgentFlowLightColors.edge,
    mkl = GeneratedAgentFlowLightColors.mkl,
    scrim = GeneratedAgentFlowLightColors.scrim,
    ember = GeneratedAgentFlowLightColors.ember,
    emberInk = GeneratedAgentFlowLightColors.emberInk,
    running = GeneratedAgentFlowLightColors.running,
    needs = GeneratedAgentFlowLightColors.needs,
    done = GeneratedAgentFlowLightColors.done,
    failed = GeneratedAgentFlowLightColors.failed,
    idle = GeneratedAgentFlowLightColors.idle,
    refusal = GeneratedAgentFlowLightColors.refusal,
    sealed = GeneratedAgentFlowLightColors.sealed,
    human = GeneratedAgentFlowLightColors.human,
    merged = GeneratedAgentFlowLightColors.merged,
    taint = GeneratedAgentFlowLightColors.taint,
    amb = GeneratedAgentFlowLightColors.amb,
    diffAdd = GeneratedAgentFlowLightColors.diffAdd,
    diffDel = GeneratedAgentFlowLightColors.diffDel,
    ring = GeneratedAgentFlowLightColors.ring,
    agent1 = GeneratedAgentFlowLightColors.agent1,
    agent2 = GeneratedAgentFlowLightColors.agent2,
    agent3 = GeneratedAgentFlowLightColors.agent3,
    agent4 = GeneratedAgentFlowLightColors.agent4,
    agent5 = GeneratedAgentFlowLightColors.agent5,
    agent6 = GeneratedAgentFlowLightColors.agent6,
    agent7 = GeneratedAgentFlowLightColors.agent7,
    tileBg = GeneratedAgentFlowLightColors.tileBg,
    tileFg = GeneratedAgentFlowLightColors.tileFg,
    action = GeneratedAgentFlowLightColors.action,
    actionInk = GeneratedAgentFlowLightColors.actionInk,
)

val LocalAgentFlowColors = staticCompositionLocalOf { AgentFlowDarkColors }

private val KoreanPhraseLineBreak = LineBreak(
    strategy = LineBreak.Strategy.Simple,
    strictness = LineBreak.Strictness.Strict,
    wordBreak = LineBreak.WordBreak.Phrase,
)

private val AgentFlowTypography = Typography(
    displayLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.heroSize, lineHeight = GeneratedAgentFlowTypeScale.heroLineHeight, fontWeight = FontWeight.Bold, letterSpacing = (-1.0).sp, lineBreak = KoreanPhraseLineBreak),
    displaySmall = TextStyle(fontSize = GeneratedAgentFlowTypeScale.displaySize, lineHeight = GeneratedAgentFlowTypeScale.displayLineHeight, fontWeight = FontWeight.Bold, letterSpacing = (-0.875).sp, lineBreak = KoreanPhraseLineBreak),
    headlineSmall = TextStyle(fontSize = GeneratedAgentFlowTypeScale.h2Size, lineHeight = GeneratedAgentFlowTypeScale.h2LineHeight, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.57).sp, lineBreak = KoreanPhraseLineBreak),
    titleMedium = TextStyle(fontSize = GeneratedAgentFlowTypeScale.titleSize, lineHeight = GeneratedAgentFlowTypeScale.titleLineHeight, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.35).sp, lineBreak = KoreanPhraseLineBreak),
    bodyLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.bodySize, lineHeight = GeneratedAgentFlowTypeScale.bodyLineHeight, fontWeight = FontWeight.Normal, letterSpacing = (-0.32).sp, lineBreak = KoreanPhraseLineBreak),
    bodyMedium = TextStyle(fontSize = 15.sp, lineHeight = 23.sp, fontWeight = FontWeight.Normal, letterSpacing = (-0.3).sp, lineBreak = KoreanPhraseLineBreak),
    labelLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.uiSize, lineHeight = GeneratedAgentFlowTypeScale.uiLineHeight, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.28).sp, lineBreak = KoreanPhraseLineBreak),
    labelMedium = TextStyle(fontSize = GeneratedAgentFlowTypeScale.xs2Size, lineHeight = GeneratedAgentFlowTypeScale.xs2LineHeight, fontWeight = FontWeight.Medium, lineBreak = KoreanPhraseLineBreak),
    labelSmall = TextStyle(
        fontSize = GeneratedAgentFlowTypeScale.xs3Size,
        lineHeight = GeneratedAgentFlowTypeScale.xs3LineHeight,
        fontWeight = FontWeight.SemiBold,
        fontFamily = FontFamily.Monospace,
        letterSpacing = 0.2.sp,
        lineBreak = KoreanPhraseLineBreak,
    ),
)

object AgentFlowTokens {
    val colors: AgentFlowColors
        @Composable
        get() = LocalAgentFlowColors.current
}

@Composable
fun AgentFlowTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    val tokens = if (darkTheme) AgentFlowDarkColors else AgentFlowLightColors
    val m3Scheme = if (darkTheme) {
        darkColorScheme(
            primary = tokens.action,
            onPrimary = tokens.actionInk,
            primaryContainer = tokens.accentTint,
            onPrimaryContainer = tokens.accentTintInk,
            secondary = tokens.accent,
            onSecondary = tokens.actionInk,
            tertiary = tokens.sealed,
            background = tokens.bg,
            onBackground = tokens.fg,
            surface = tokens.s1,
            onSurface = tokens.fg,
            surfaceVariant = tokens.s2,
            onSurfaceVariant = tokens.fg2,
            surfaceContainerLowest = tokens.sunk,
            surfaceContainerLow = tokens.s1,
            surfaceContainer = tokens.s2,
            surfaceContainerHigh = tokens.s3,
            surfaceContainerHighest = tokens.s3,
            outline = tokens.line2,
            outlineVariant = tokens.line,
            error = tokens.failed,
            onError = tokens.bg,
        )
    } else {
        lightColorScheme(
            primary = tokens.action,
            onPrimary = tokens.actionInk,
            primaryContainer = tokens.accentTint,
            onPrimaryContainer = tokens.accentTintInk,
            secondary = tokens.accent,
            onSecondary = tokens.actionInk,
            tertiary = tokens.sealed,
            background = tokens.bg,
            onBackground = tokens.fg,
            surface = tokens.bg,
            onSurface = tokens.fg,
            surfaceVariant = tokens.s2,
            onSurfaceVariant = tokens.fg2,
            surfaceContainerLowest = tokens.bg,
            surfaceContainerLow = tokens.s1,
            surfaceContainer = tokens.s2,
            surfaceContainerHigh = tokens.s3,
            surfaceContainerHighest = tokens.s3,
            outline = tokens.line2,
            outlineVariant = tokens.line,
            error = tokens.failed,
            onError = tokens.actionInk,
        )
    }

    CompositionLocalProvider(LocalAgentFlowColors provides tokens) {
        MaterialTheme(
            colorScheme = m3Scheme,
            typography = AgentFlowTypography,
            content = content,
        )
    }
}
