package com.agentflow.mobile

import androidx.compose.ui.graphics.toArgb
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.ui.components.measureTopBorderRingCoverage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

class UnifiedChatComposerFocusRingTest {
    @Test
    fun darkRingStrokeMeetsCoverageThreshold() {
        val width = 120
        val height = 8
        val s2Argb = AgentFlowDarkColors.s2.toArgb()
        val ringArgb = AgentFlowDarkColors.ring.toArgb()
        val pixels = IntArray(width * height) { s2Argb }
        for (x in 0 until width) {
            pixels[2 * width + x] = ringArgb
            pixels[3 * width + x] = ringArgb
        }

        val coverage = measureTopBorderRingCoverage(
            pixels = pixels,
            width = width,
            height = height,
            expectedRingArgb = ringArgb,
        )

        assertEquals(width, coverage.totalColumns)
        assertEquals(width, coverage.matchedColumns)
        assertTrue(coverage.ratio >= 0.60f)
    }

    @Test
    fun lightRingStrokeMeetsCoverageThreshold() {
        val width = 120
        val height = 8
        val s2Argb = AgentFlowLightColors.s2.toArgb()
        val ringArgb = AgentFlowLightColors.ring.toArgb()
        val pixels = IntArray(width * height) { s2Argb }
        for (x in 0 until width) {
            pixels[2 * width + x] = ringArgb
            pixels[3 * width + x] = ringArgb
        }

        val coverage = measureTopBorderRingCoverage(
            pixels = pixels,
            width = width,
            height = height,
            expectedRingArgb = ringArgb,
        )

        assertEquals(width, coverage.totalColumns)
        assertEquals(width, coverage.matchedColumns)
        assertTrue(coverage.ratio >= 0.60f)
    }

    @Test
    fun negativeControlDarkRemovedBorderFailsRingCoverageDespiteLargeLine2ToSurfaceDelta() {
        val width = 120
        val height = 8
        val line2Argb = AgentFlowDarkColors.line2.toArgb()
        val s2Argb = AgentFlowDarkColors.s2.toArgb()
        val ringArgb = AgentFlowDarkColors.ring.toArgb()
        val naiveDelta = manhattanRgb(line2Argb, s2Argb)
        assertTrue(naiveDelta > 18)

        val unfocusedPixels = IntArray(width * height) { s2Argb }
        for (x in 0 until width) {
            unfocusedPixels[2 * width + x] = line2Argb
        }
        val transparentFocusedPixels = IntArray(width * height) { s2Argb }

        val unfocusedCoverage = measureTopBorderRingCoverage(
            pixels = unfocusedPixels,
            width = width,
            height = height,
            expectedRingArgb = ringArgb,
        )
        val removedRingCoverage = measureTopBorderRingCoverage(
            pixels = transparentFocusedPixels,
            width = width,
            height = height,
            expectedRingArgb = ringArgb,
        )

        assertEquals(0, unfocusedCoverage.matchedColumns)
        assertEquals(0, removedRingCoverage.matchedColumns)
        assertTrue(removedRingCoverage.ratio < 0.60f)
    }

    @Test
    fun negativeControlLightRemovedBorderFailsRingCoverageDespiteLargeLine2ToSurfaceDelta() {
        val width = 120
        val height = 8
        val line2Argb = AgentFlowLightColors.line2.toArgb()
        val s2Argb = AgentFlowLightColors.s2.toArgb()
        val ringArgb = AgentFlowLightColors.ring.toArgb()
        val naiveDelta = manhattanRgb(line2Argb, s2Argb)
        assertTrue(naiveDelta > 18)

        val unfocusedPixels = IntArray(width * height) { s2Argb }
        for (x in 0 until width) {
            unfocusedPixels[2 * width + x] = line2Argb
        }
        val transparentFocusedPixels = IntArray(width * height) { s2Argb }

        val unfocusedCoverage = measureTopBorderRingCoverage(
            pixels = unfocusedPixels,
            width = width,
            height = height,
            expectedRingArgb = ringArgb,
        )
        val removedRingCoverage = measureTopBorderRingCoverage(
            pixels = transparentFocusedPixels,
            width = width,
            height = height,
            expectedRingArgb = ringArgb,
        )

        assertEquals(0, unfocusedCoverage.matchedColumns)
        assertEquals(0, removedRingCoverage.matchedColumns)
        assertTrue(removedRingCoverage.ratio < 0.60f)
    }

    @Test
    fun negativeControlCrossThemeAndSparseCoverageFailThreshold() {
        val width = 100
        val height = 8
        val darkRing = AgentFlowDarkColors.ring.toArgb()
        val lightRing = AgentFlowLightColors.ring.toArgb()
        val darkSurface = AgentFlowDarkColors.s2.toArgb()

        val darkRingPixels = IntArray(width * height) { darkSurface }
        for (x in 0 until width) {
            darkRingPixels[2 * width + x] = darkRing
        }
        val wrongThemeCoverage = measureTopBorderRingCoverage(
            pixels = darkRingPixels,
            width = width,
            height = height,
            expectedRingArgb = lightRing,
        )
        assertEquals(0, wrongThemeCoverage.matchedColumns)

        val sparsePixels = IntArray(width * height) { darkSurface }
        for (x in 0 until 20) {
            sparsePixels[2 * width + x] = darkRing
        }
        val sparseCoverage = measureTopBorderRingCoverage(
            pixels = sparsePixels,
            width = width,
            height = height,
            expectedRingArgb = darkRing,
        )
        assertEquals(20, sparseCoverage.matchedColumns)
        assertTrue(sparseCoverage.ratio < 0.60f)
    }

    private fun manhattanRgb(a: Int, b: Int): Int {
        val dr = abs(((a shr 16) and 0xff) - ((b shr 16) and 0xff))
        val dg = abs(((a shr 8) and 0xff) - ((b shr 8) and 0xff))
        val db = abs((a and 0xff) - (b and 0xff))
        return dr + dg + db
    }
}
