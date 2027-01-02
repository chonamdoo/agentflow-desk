package com.agentflow.mobile.core.designsystem.icons

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.dp

/** Icons redrawn on the design system's 24 grid. Path strings are copied from the mockup SVGs. */
private data class Part(val d: String, val filled: Boolean = false, val stroke: Float = 1.75f)

private fun line(d: String, stroke: Float = 1.75f) = Part(d, filled = false, stroke = stroke)
private fun solid(d: String) = Part(d, filled = true)

private fun build(name: String, vararg parts: Part): ImageVector {
    val builder = ImageVector.Builder(
        name = name,
        defaultWidth = 24.dp,
        defaultHeight = 24.dp,
        viewportWidth = 24f,
        viewportHeight = 24f,
    )
    parts.forEach { part ->
        val nodes = PathParser().parsePathString(part.d).toNodes()
        if (part.filled) {
            builder.addPath(
                pathData = nodes,
                pathFillType = PathFillType.EvenOdd,
                fill = SolidColor(Color.Black),
            )
        } else {
            builder.addPath(
                pathData = nodes,
                stroke = SolidColor(Color.Black),
                strokeLineWidth = part.stroke,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            )
        }
    }
    return builder.build()
}

object DsIcons {
    val TabHome = build(
        "tab-home",
        line("M3.6 10.6 12 3.8l8.4 6.8"),
        line("M5.6 9.4v9.4a1.6 1.6 0 0 0 1.6 1.6h9.6a1.6 1.6 0 0 0 1.6-1.6V9.4"),
        line("M9.8 20.4v-5.6a1.2 1.2 0 0 1 1.2-1.2h2a1.2 1.2 0 0 1 1.2 1.2v5.6"),
    )
    val TabApprovals = build(
        "tab-approvals",
        line("M12 3.2 20 6.2v5.8c0 4.6-3.2 7.8-8 9-4.8-1.2-8-4.4-8-9V6.2z"),
        line("M8.8 12.2l2.2 2.2 4.4-4.6"),
    )
    val TabProjects = build(
        "tab-projects",
        line("M3.4 6.4a2 2 0 0 1 2-2h4.2l2 2.2h7a2 2 0 0 1 2 2v8.8a2 2 0 0 1-2 2H5.4a2 2 0 0 1-2-2z"),
    )
    val TabBots = build(
        "tab-bots",
        line("M2.8 9.4a2.3 2.3 0 0 1 2.3-2.3h8.4a2.3 2.3 0 0 1 2.3 2.3v5.2a2.3 2.3 0 0 1-2.3 2.3H8.9L5.5 20v-3.1h-.4a2.3 2.3 0 0 1-2.3-2.3z"),
        line("M8.4 4.6a2.3 2.3 0 0 1 2.1-1.4h8.4a2.3 2.3 0 0 1 2.3 2.3v5.2a2.3 2.3 0 0 1-1.5 2.2"),
    )
    val TabBoard = build(
        "tab-board",
        line("M3.6 5.2a1.8 1.8 0 0 1 1.8-1.8h13.2a1.8 1.8 0 0 1 1.8 1.8v13.6a1.8 1.8 0 0 1-1.8 1.8H5.4a1.8 1.8 0 0 1-1.8-1.8z"),
        line("M9.9 3.4v17.2"),
        line("M14.1 3.4v17.2"),
    )
    val TabBriefing = build(
        "tab-briefing",
        line("M3.6 6.4a2.4 2.4 0 0 1 2.4-2.4h12a2.4 2.4 0 0 1 2.4 2.4v7.6a2.4 2.4 0 0 1-2.4 2.4h-7.3L6.6 20.4V16.4H6a2.4 2.4 0 0 1-2.4-2.4z"),
        line("M7.6 8.6h8.8"),
        line("M7.6 12.1h5.6"),
    )
    val TabThreads = TabBots
    val TabEvidence = build(
        "tab-evidence",
        line("M5.4 4.6a2 2 0 0 1 2-2h5.9l5.3 5.3v11.5a2 2 0 0 1-2 2H7.4a2 2 0 0 1-2-2z"),
        line("M13.1 2.8v5.2h5.2"),
        line("M8.9 14.6l2.4 2.4 4.1-4.6"),
    )
    val Back = build("back", line("M20 12H4.6"), line("M10.8 5.2 4 12l6.8 6.8"))
    val Compose = build("drawer-compose", line("M12 5H6a3 3 0 0 0-3 3v10a3 3 0 0 0 3 3h10a3 3 0 0 0 3-3v-6M10 14l1-4 8-8 3 3-8 8-4 1Z", stroke = 1.8f))
    val Search = build("drawer-search", line("M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0ZM16 16l5 5", stroke = 1.8f))
    val Recent = build("drawer-recent", line("M3 4v5h5M3 9a9 9 0 1 1 .7 8M12 7v5l3 2", stroke = 1.8f))
    val Inbox = build("drawer-review", line("M5 4h14l3 11v4a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1v-4L5 4ZM2 14h6l2 3h4l2-3h6M9 9l2 2 4-4", stroke = 1.8f))
    val Flow = build("drawer-flow", line("M5 2h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2ZM16 15h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2h-3a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2ZM6.5 9v6a3 3 0 0 0 3 3H14M14 6h6m-3-3v6", stroke = 1.8f))
    val Schedule = build("drawer-schedule", line("M6 5h12a3 3 0 0 1 3 3v10a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V8a3 3 0 0 1 3-3ZM8 3v4m8-4v4M3 11h18M8 15h3", stroke = 1.8f))
    val Channels = build("drawer-channels", line("M9 15l6-6M7 11l-2 2a4.24 4.24 0 0 0 6 6l3-3a4 4 0 0 0 .5-5M17 13l2-2a4.24 4.24 0 1 0-6-6l-3 3a4 4 0 0 0-.5 5", stroke = 1.8f))
    val Changes = build("drawer-diff", line("M7 7a2.5 2.5 0 1 1 0-.1M4.5 9v6M7 17a2.5 2.5 0 1 1 0-.1M12 6h4a3 3 0 0 1 3 3v6M15 3l-3 3 3 3M21.5 17a2.5 2.5 0 1 1 0-.1", stroke = 1.8f))
    val Operations = build("drawer-operations", line("M2 12h5l3-8 4 16 3-8h5", stroke = 1.8f))
    val Task = build("drawer-task", line("M5 4h14v16H5zM9 12h6m-3-3v6", stroke = 1.8f))
    val Settings = build("drawer-settings", line("M10 2h4l.7 2.5 2 .9 2.4-1.1L22 9l-2 1.6v2.8l2 1.6-2.9 4.7-2.4-1.1-2 .9L14 22h-4l-.7-2.5-2-.9-2.4 1.1L2 15l2-1.6v-2.8L2 9l2.9-4.7 2.4 1.1 2-.9L10 2ZM15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0", stroke = 1.8f))
    val StartMenu = build("start-menu", line("M4 6h16M4 12h16M4 18h16"))
    val BotFace = build(
        "bot-face",
        line("M12 3v4M5 7h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2zM9 12v4M15 12v4"),
    )
    val DrawerMenu = build("drawer-menu", line("M4.8 9.2h14.4"), line("M4.8 14.8h10.4"))
    val Plus = build("plus", line("M12 5.2v13.6"), line("M5.2 12h13.6"))
    val ArrowUp = build("arrow-up", line("M12 19V5.4"), line("M6.4 11 12 5.4 17.6 11"))
    val ArrowUpRight = build("arrow-up-right", line("M3 21 21 3"), line("M6 3h15v15"))
    val Chevron = build("chevron", line("M9 4.8 16.2 12 9 19.2"))
    val ChevronDown = build("chevron-down", line("M4.8 9 12 16.2 19.2 9"))
    val ChevronUp = build("chevron-up", line("M4.8 15 12 7.8 19.2 15"))
    val Close = build("close", line("M5.6 5.6 18.4 18.4M18.4 5.6 5.6 18.4"))
    val Check = build("check", line("M4.8 12.6 10 17.8 19.2 6.8"))
    val Retry = build(
        "retry",
        line("M20.4 12a8.4 8.4 0 1 1-2.6-6.1"),
        line("M20.8 4.2v5.4h-5.4"),
    )
    val Folder = build(
        "folder",
        line("M3.6 5.2a1.8 1.8 0 0 1 1.8-1.8h3.9l2.1 3h7.2a1.8 1.8 0 0 1 1.8 1.8v10.6a1.8 1.8 0 0 1-1.8 1.8H5.4a1.8 1.8 0 0 1-1.8-1.8z"),
    )
    val Bookmark = build("bookmark", line("M5 5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16l-7-4-7 4Z"))
    val Pin = build(
        "pin",
        line("M12 17v5"),
        line("M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1Z"),
    )
    val PinFilled = build(
        "pin-filled",
        line("M12 17v5"),
        solid("M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1Z"),
    )
    val Lightbulb = build("lightbulb", line("M9 17c0-4-4-4-4-8a7 7 0 0 1 14 0c0 4-4 4-4 8ZM10 21h4"))
    val Checklist = build(
        "checklist",
        line("M13 5h8M13 12h8M13 19h8M3 17l2 2 4-4M4 4h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1Z", stroke = 1.8f),
    )
    val EditNote = build(
        "edit-note",
        line("M14.364 13.634a2 2 0 0 0-.506.854l-.837 2.87a.5.5 0 0 0 .62.62l2.87-.837a2 2 0 0 0 .854-.506l4.013-4.009a1 1 0 0 0-3.004-3.004z", stroke = 1.8f),
        line("M14.487 7.858A1 1 0 0 1 14 7V2M20 19.645V20a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l2.516 2.516M8 18h1", stroke = 1.8f),
    )
    val Device = build(
        "device",
        line("M4 17V5a1 1 0 0 1 1-1h14a1 1 0 0 1 1 1v12"),
        line("M2 17h20a3 3 0 0 1-3 3H5a3 3 0 0 1-3-3Z"),
    )
    val Terminal = build(
        "terminal",
        line("M2.8 5.4a2 2 0 0 1 2-2h14.4a2 2 0 0 1 2 2v13.2a2 2 0 0 1-2 2H4.8a2 2 0 0 1-2-2z"),
        line("M6.8 9.4 9.6 12l-2.8 2.6M12.6 15.2h4.6"),
    )
    val Copy = build(
        "copy",
        line("M8.6 8.6a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2z"),
        line("M15.4 6.6V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v8.4a2 2 0 0 0 2 2h1.6"),
    )
    val Warning = build(
        "warning",
        line("M12 3.2 21.4 19.8H2.6z"),
        line("M12 9.4v4.4"),
        solid("M12 15.9a1.4 1.4 0 1 1 0 2.8 1.4 1.4 0 0 1 0-2.8Z"),
    )
    val Info = build(
        "info",
        line("M12 2.8a9.2 9.2 0 1 1 0 18.4 9.2 9.2 0 0 1 0-18.4Z"),
        line("M12 11v6"),
        solid("M12 6.4a1.35 1.35 0 1 1 0 2.7 1.35 1.35 0 0 1 0-2.7Z"),
    )
    val CheckCircle = build(
        "check-circle",
        solid("M12 2.8000000000000007a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM16.9 9.0l-1.95-1.95-4.35 4.35-1.55-1.55L7.1 11.8l3.5 3.5Z"),
    )
    val Bell = build(
        "bell",
        line("M6.6 16.4V10.8a5.4 5.4 0 0 1 10.8 0v5.6l1.6 2.2H5z"),
        line("M9.9 18.6a2.2 2.2 0 0 0 4.2 0"),
    )
    val Stop = build(
        "stop",
        solid("M5.4 7a1.6 1.6 0 0 1 1.6-1.6h10a1.6 1.6 0 0 1 1.6 1.6v10a1.6 1.6 0 0 1-1.6 1.6H7A1.6 1.6 0 0 1 5.4 17Z"),
    )
    val Fingerprint = build(
        "fingerprint",
        line("M4 11.6a8 8 0 0 1 16 0"),
        line("M7.6 12a4.4 4.4 0 0 1 8.8 0v3.4"),
        line("M11.4 12.4a.9.9 0 0 1 1.8 0v6.8"),
        line("M8 16v4"),
        line("M16.2 18.2v2.2"),
    )
    val Lock = build(
        "lock",
        line("M4.8 11.4a2 2 0 0 1 2-2h10.4a2 2 0 0 1 2 2v7.2a2 2 0 0 1-2 2H6.8a2 2 0 0 1-2-2z"),
        line("M8.2 9.4V7.2a3.8 3.8 0 0 1 7.6 0v2.2"),
    )
    val Eye = build(
        "eye",
        line("M3 12s3.300-6 9-6 9 6 9 6-3.300 6-9 6-9-6-9-6ZM12 9.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5Z"),
    )
    val EyeOff = build(
        "eye-off",
        line("M3 12s3.300-6 9-6 9 6 9 6-3.300 6-9 6-9-6-9-6ZM12 9.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5ZM5 5l14 14"),
    )
    val Globe = build(
        "globe",
        line("M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16ZM4 12h16M12 4c5 5 5 11 0 16-5-5-5-11 0-16Z"),
    )
    val Hourglass = build(
        "hourglass",
        line("M6.4 3.2h11.2"),
        line("M6.4 20.8h11.2"),
        line("M7.8 3.2c0 4.4 4.2 5.8 4.2 8.8s-4.2 4.4-4.2 8.8"),
        line("M16.2 3.2c0 4.4-4.2 5.8-4.2 8.8s4.2 4.4 4.2 8.8"),
    )
    val Gauge = build(
        "gauge",
        line("M3.4 17.6a8.6 8.6 0 1 1 17.2 0"),
        line("M12 17.2 16 10.6"),
        solid("M12 15.6a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6Z"),
    )
    val Filter = build(
        "filter",
        line("M4 7h16"),
        line("M7 12h10"),
        line("M10 17h4"),
    )
    val Person = build(
        "person",
        solid("M12 3.4a4 4 0 1 1 0 8 4 4 0 0 1 0-8Z"),
        line("M4.4 20.6c0-4 3.4-7.2 7.6-7.2s7.6 3.2 7.6 7.2"),
    )
    val Controller = build(
        "controller",
        line("M12 8.4a3.6 3.6 0 1 1 0 7.2 3.6 3.6 0 0 1 0-7.2Z"),
        line("M12 2.6v2.4M12 19v2.4M2.6 12h2.4M19 12h2.4M5.4 5.4l1.7 1.7M16.9 16.9l1.7 1.7M18.6 5.4l-1.7 1.7M7.1 16.9l-1.7 1.7"),
    )
    val Shield = build("shield", line("M12 2.8 20 6v6.4c0 4.6-3.2 8-8 9.2-4.8-1.2-8-4.6-8-9.2V6z"))
    val Palette = build(
        "palette",
        line("M12 3.2c4.9 0 8.8 3.6 8.8 8 0 2.6-2.1 4.4-4.6 4.4h-1.6c-1.2 0-2.2 1-2.2 2.2 0 .5.2 1 .5 1.4.3.4.5.8.5 1.3 0 1.2-1 2.2-2.2 2.2-4.9 0-8.8-4-8.8-8.8S7.1 3.2 12 3.2Z"),
        solid("M8 9.2a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Zm4-2.4a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Zm4.4 2.4a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z"),
    )
    val Keyboard = build(
        "keyboard",
        line("M2.6 7a2 2 0 0 1 2-2h14.8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4.6a2 2 0 0 1-2-2z"),
        line("M6.6 9.6h.02M10.2 9.6h.02M13.8 9.6h.02M17.4 9.6h.02M8.2 14.4h7.6", stroke = 2.1f),
    )
    val Dots = build(
        "dots",
        solid("M5 10.2a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6Zm7 0a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6Zm7 0a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6Z"),
    )
    val Layers = build(
        "layers",
        line("M12 3.2 21 8l-9 4.8L3 8z"),
        line("M3 12.8 12 17.6l9-4.8"),
        line("M3 17.2 12 22l9-4.8"),
    )
    val QrGrid = build(
        "qr-grid",
        line("M3.4 5.4a2 2 0 0 1 2-2h3.2a2 2 0 0 1 2 2v3.2a2 2 0 0 1-2 2H5.4a2 2 0 0 1-2-2z"),
        line("M13.4 5.4a2 2 0 0 1 2-2h3.2a2 2 0 0 1 2 2v3.2a2 2 0 0 1-2 2h-3.2a2 2 0 0 1-2-2z"),
        line("M3.4 15.4a2 2 0 0 1 2-2h3.2a2 2 0 0 1 2 2v3.2a2 2 0 0 1-2 2H5.4a2 2 0 0 1-2-2z"),
        line("M13.6 13.6h2.8v2.8M20.6 13.6v2.8M17.8 20.6h2.8M13.6 19.4v1.2"),
    )
    val Spinner = build(
        "spinner",
        solid("M12 2.8a9.2 9.2 0 1 0 9.2 9.2 1.4 1.4 0 0 0-2.8 0A6.4 6.4 0 1 1 12 5.6Z"),
    )
    val Agents = build(
        "agents",
        line("M15 20v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M12 7.5a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0ZM16 4.3a3.5 3.5 0 0 1 0 6.5M18 14a4 4 0 0 1 4 4v2"),
    )
    val Rotate = build(
        "rotate",
        line("M4 10V5h5M4 5l3 3m13 6v5h-5m5 0-3-3M2 14l8 8 12-12-8-8Z"),
    )
    val Swap = build(
        "swap",
        line("M4 8h15M15 4l4 4-4 4"),
        line("M20 16H5M9 12l-4 4 4 4"),
    )
    val Camera = build(
        "camera",
        line("M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3Z"),
        line("M12 16.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7Z"),
    )

    // card_state glyphs, identical to the desktop badge vocabulary
    val GlyphQueued = build(
        "glyph-queued",
        solid("M3.6 4.6a1.5 1.5 0 0 1 1.5-1.5h8a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5h-8a1.5 1.5 0 0 1-1.5-1.5zm2.6 2.6v6.9a1.5 1.5 0 0 0 1.5 1.5h6.9v2.3a1.5 1.5 0 0 1-1.5 1.5h-8a1.5 1.5 0 0 1-1.5-1.5v-8a1.5 1.5 0 0 1 1.5-1.5z"),
    )
    val GlyphNeeds = build(
        "glyph-needs",
        solid("M12 2.8000000000000007a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM10.75 6.6h2.5l-.45 6.6h-1.6ZM12 15.2a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z"),
    )
    val GlyphBlocked = build(
        "glyph-blocked",
        solid("M12 2.8000000000000007a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM6.9 10.6h10.2v2.8H6.9Z"),
    )
    val GlyphPaused = build(
        "glyph-paused",
        solid("M7 3.4h3.2a.9.9 0 0 1 .9.9v15.4a.9.9 0 0 1-.9.9H7a.9.9 0 0 1-.9-.9V4.3a.9.9 0 0 1 .9-.9Zm6.8 0H17a.9.9 0 0 1 .9.9v15.4a.9.9 0 0 1-.9.9h-3.2a.9.9 0 0 1-.9-.9V4.3a.9.9 0 0 1 .9-.9Z"),
    )
    val GlyphPrOpen = build(
        "glyph-pr-open",
        solid("M6.6 4.4a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Zm0 10a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Zm10.8-10a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Z"),
        line("M6.6 9.6v4.8"),
        line("M14.8 7h-5.6"),
        line("M17.4 9.6c0 3.2-2.6 4.8-5.6 4.8"),
    )
    val GlyphMerged = build(
        "glyph-merged",
        line("M5.2 4.2v4.3a4 4 0 0 0 4 4h5.4"),
        line("M5.2 19.8v-4.6"),
        solid("M13.6 8.4l4.4 4.1-4.4 4.1Z"),
    )
    val GlyphCancelled = build(
        "glyph-cancelled",
        solid("M12 2.8000000000000007a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM9.1 7.1 12 10l2.9-2.9 2 2L14 12l2.9 2.9-2 2L12 14l-2.9 2.9-2-2L10 12 7.1 9.1Z"),
    )
    val GlyphIdle = build("glyph-idle", solid("M12 7.2a4.8 4.8 0 1 1 0 9.6 4.8 4.8 0 0 1 0-9.6Z"))
}
