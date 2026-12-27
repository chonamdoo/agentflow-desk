package com.agentflow.mobile.ui.components

import com.agentflow.mobile.core.network.dto.HostLocalServerDto
import com.agentflow.mobile.core.network.dto.HostResourcesSnapshotDto
import java.text.NumberFormat
import java.util.Locale
import kotlin.math.roundToInt

enum class HostPressureKind(val wire: String) {
    CPU("cpu"),
    MEMORY("memory"),
    DISK("disk");

    companion object {
        fun fromWire(raw: String?): HostPressureKind? = when (raw?.trim()?.lowercase(Locale.ROOT)) {
            "cpu" -> CPU
            "memory" -> MEMORY
            "disk" -> DISK
            else -> null
        }
    }
}

enum class HostServerSource(val wire: String, val labelKo: String, val rank: Int) {
    PROJECT("project", "프로젝트", 1),
    AGENT("agent", "에이전트", 2),
    HOST("host", "호스트", 3);

    companion object {
        fun fromWire(raw: String?): HostServerSource = when (raw?.trim()?.lowercase(Locale.ROOT)) {
            "project" -> PROJECT
            "agent" -> AGENT
            else -> HOST
        }
    }
}

data class FormattedHostPressureAlert(
    val kind: HostPressureKind,
    val title: String,
    val reason: String? = null,
    val metrics: String = "",
)

data class HostResourcesUiState(
    val resources: HostResourcesSnapshotDto? = null,
    val servers: List<HostLocalServerDto> = emptyList(),
    val serversLoaded: Boolean = false,
    val offline: Boolean = false,
    val sheetOpen: Boolean = false,
    val hiddenPressureKind: HostPressureKind? = null,
) {
    val isPressureHidden: Boolean
        get() = !offline && hiddenPressureKind != null &&
            HostResourcesFormatter.resolvePressureKind(resources) == hiddenPressureKind

    val visiblePressure: HostResourcesSnapshotDto?
        get() = when {
            offline || resources == null -> null
            !isPressureHidden -> resources
            resources.diskLow -> resources.copy(pressureKind = HostPressureKind.DISK.wire)
            else -> null
        }

    val activePressureKind: HostPressureKind?
        get() = HostResourcesFormatter.resolvePressureKind(visiblePressure)

    fun visibleProjectServers(currentProjectId: String?): List<HostLocalServerDto> =
        HostResourcesFormatter.sortAndFilterServers(
            servers = servers,
            currentProjectId = currentProjectId,
            mobileOnly = true,
        )

    fun showPressureCard(): Boolean =
        !offline && activePressureKind != null

    fun showServerCard(currentProjectId: String?): Boolean =
        !offline &&
            activePressureKind == null &&
            serversLoaded &&
            visibleProjectServers(currentProjectId).isNotEmpty()
}

object HostResourcesUiReducer {
    fun onSnapshotUpdated(
        previous: HostResourcesUiState,
        resources: HostResourcesSnapshotDto?,
        servers: List<HostLocalServerDto>,
        serversLoaded: Boolean,
        offline: Boolean = previous.offline,
        hiddenPressureKind: HostPressureKind? = previous.hiddenPressureKind,
    ): HostResourcesUiState = previous.copy(
        resources = resources,
        servers = servers,
        serversLoaded = serversLoaded,
        offline = offline,
        hiddenPressureKind = hiddenPressureKind,
    )

    fun onOfflineChanged(
        previous: HostResourcesUiState,
        offline: Boolean,
    ): HostResourcesUiState {
        if (previous.offline == offline) return previous
        return if (offline) {
            previous.copy(offline = true, sheetOpen = false)
        } else {
            previous.copy(offline = false)
        }
    }

    fun onOpenSheet(previous: HostResourcesUiState): HostResourcesUiState =
        if (previous.offline) previous else previous.copy(sheetOpen = true)

    fun onCloseSheet(previous: HostResourcesUiState): HostResourcesUiState =
        previous.copy(sheetOpen = false)

    fun onReset(): HostResourcesUiState = HostResourcesUiState()
}

object HostResourcesFormatter {
    const val INITIAL_SERVER_COUNT: Int = 3

    private const val GIB: Double = 1024.0 * 1024.0 * 1024.0
    private const val GB: Double = 1_000_000_000.0

    fun resolvePressureKind(resources: HostResourcesSnapshotDto?): HostPressureKind? {
        if (resources == null) return null
        HostPressureKind.fromWire(resources.pressureKind)?.let { return it }
        if (resources.diskLow) return HostPressureKind.DISK
        if (resources.overloaded) return HostPressureKind.CPU
        return null
    }

    fun formatPressureAlert(
        resources: HostResourcesSnapshotDto?,
        compact: Boolean = false,
    ): FormattedHostPressureAlert? {
        if (resources == null) return null
        val kind = resolvePressureKind(resources) ?: return null
        return when (kind) {
            HostPressureKind.CPU -> {
                val name = resources.hostName?.trim().orEmpty().ifEmpty { "컴퓨터" }
                val title = "$name${koreanSubjectParticle(name)} 바빠요"
                val reason = if (compact) {
                    null
                } else if (resources.waitingTasksCount > 0) {
                    "작업 ${resources.waitingTasksCount}개가 빈 CPU를 기다리고 있어요"
                } else {
                    "작업이 평소보다 느릴 수 있어요"
                }
                val metrics = listOfNotNull(
                    resources.cpuBusyRatio?.let { "CPU ${(it * 100.0).roundToInt()}%" },
                    resources.waitingTasksCount.takeIf { it > 0 }?.let { "대기 $it" },
                    if (resources.diskLow) formatDiskFree(resources).takeIf { it.isNotEmpty() } else null,
                ).joinToString(" · ")
                FormattedHostPressureAlert(kind, title, reason, metrics)
            }
            HostPressureKind.MEMORY -> {
                val title = "메모리가 거의 다 찼어요"
                val used = resources.memoryUsedBytes
                val total = resources.memoryTotalBytes
                val usage = if (used != null && total != null && total > 0L) {
                    "${formatOneDecimal(used.toDouble(), GIB)} / ${formatOneDecimal(total.toDouble(), GIB)} GB 사용 중"
                } else {
                    null
                }
                val metrics = listOfNotNull(
                    usage,
                    if (resources.diskLow) formatDiskFree(resources).takeIf { it.isNotEmpty() } else null,
                ).joinToString(" · ")
                FormattedHostPressureAlert(kind, title, null, metrics)
            }
            HostPressureKind.DISK -> {
                val title = "저장 공간이 부족해요"
                val free = formatDiskFree(resources).takeIf { it.isNotEmpty() }
                val parts = if (compact) {
                    listOfNotNull(free)
                } else {
                    listOfNotNull(free, "빌드가 멈출 수 있어요")
                }
                FormattedHostPressureAlert(kind, title, null, parts.joinToString(" · "))
            }
        }
    }

    fun sortAndFilterServers(
        servers: List<HostLocalServerDto>,
        currentProjectId: String? = null,
        mobileOnly: Boolean = true,
    ): List<HostLocalServerDto> {
        fun rank(server: HostLocalServerDto): Int {
            val source = HostServerSource.fromWire(server.source)
            if (source == HostServerSource.PROJECT &&
                !currentProjectId.isNullOrBlank() &&
                server.projectId == currentProjectId
            ) {
                return 0
            }
            return source.rank
        }
        return servers
            .filter { !mobileOnly || HostServerSource.fromWire(it.source) == HostServerSource.PROJECT }
            .sortedWith(compareBy<HostLocalServerDto>({ rank(it) }, { it.port }))
    }

    fun formatServerAddress(server: HostLocalServerDto): String = "${server.host}:${server.port}"

    fun formatServerSubtitle(server: HostLocalServerDto): String {
        val sourceLabel = HostServerSource.fromWire(server.source).labelKo
        val address = formatServerAddress(server)
        val label = server.label.trim().takeIf { it.isNotEmpty() && it != address }
        return listOfNotNull(sourceLabel, label).joinToString(" · ")
    }

    private fun formatDiskFree(resources: HostResourcesSnapshotDto): String {
        val freeBytes = resources.diskFreeBytes ?: return ""
        return "남은 공간 ${formatOneDecimal(freeBytes.toDouble(), GB)} GB"
    }

    private fun formatOneDecimal(value: Double, unit: Double): String {
        val rounded = kotlin.math.round((value / unit) * 10.0) / 10.0
        val formatter = NumberFormat.getNumberInstance(Locale.KOREA).apply {
            minimumFractionDigits = 0
            maximumFractionDigits = 1
        }
        return formatter.format(rounded)
    }

    private fun koreanSubjectParticle(text: String): String {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return "가"
        val lastCode = trimmed.last().code - 44032
        return if (lastCode in 0 until 11172 && lastCode % 28 != 0) "이" else "가"
    }
}
