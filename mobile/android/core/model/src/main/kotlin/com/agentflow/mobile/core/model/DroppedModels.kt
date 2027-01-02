package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.lang.ref.WeakReference

@Immutable
data class DroppedModelEntry(
    val id: String = "",
    val provider: String? = null,
    val accountId: String? = null,
    val reason: String? = null,
)

@Immutable
data class DroppedModelsSummary(
    val count: Int = 0,
    val entries: List<DroppedModelEntry> = emptyList(),
    val byProvider: Map<String, Int> = emptyMap(),
    val fallbackReason: String? = null,
) {
    val isEmpty: Boolean
        get() = count <= 0

    val unattributedCount: Int
        get() = (count - byProvider.values.sum()).coerceAtLeast(0)

    fun countForProvider(providerKey: String?): Int {
        if (count <= 0) return 0
        val normalized = providerKey?.trim()?.lowercase().orEmpty()
        if (normalized.isEmpty()) return count
        return byProvider[normalized] ?: 0
    }

    fun reasonForProvider(providerKey: String?): String {
        val normalized = providerKey?.trim()?.lowercase().orEmpty()
        if (normalized.isNotEmpty()) {
            entries.firstOrNull { entry ->
                entry.provider?.trim()?.lowercase() == normalized && !entry.reason.isNullOrBlank()
            }?.reason?.trim()?.let { return it }
        }
        entries.firstOrNull { !it.reason.isNullOrBlank() }?.reason?.trim()?.let { return it }
        fallbackReason?.trim()?.takeIf { it.isNotEmpty() }?.let { return it }
        return MISSING_REASON_KO
    }

    fun noticeLineKo(providerKey: String? = null): String? {
        val dropped = countForProvider(providerKey)
        if (dropped <= 0) return null
        return "목록에서 빠진 모델 ${dropped}개 · ${reasonForProvider(providerKey)}"
    }

    fun unattributedReason(): String =
        entries.firstOrNull { entry ->
            entry.provider.isNullOrBlank() && !entry.reason.isNullOrBlank()
        }?.reason?.trim()
            ?: fallbackReason?.trim()?.takeIf { it.isNotEmpty() }
            ?: MISSING_REASON_KO

    fun unattributedNoticeLineKo(): String? {
        val unattributed = unattributedCount
        if (unattributed <= 0) return null
        return "제공자를 확인할 수 없는 모델 ${unattributed}개를 표시하지 못했어요 · ${unattributedReason()}"
    }

    fun pickerNoticeLineKo(providerKey: String? = null): String? {
        val normalized = providerKey?.trim()?.lowercase().orEmpty()
        if (normalized.isEmpty()) return noticeLineKo(null)
        val dropped = countForProvider(normalized)
        val unattributed = unattributedCount
        if (dropped > 0 && unattributed > 0) {
            val providerReason = reasonForProvider(normalized)
            val otherReason = unattributedReason()
            if (providerReason == otherReason) {
                return "목록에서 빠진 모델 ${dropped}개 · 제공자 미확인 ${unattributed}개 · $providerReason"
            }
            return "${noticeLineKo(normalized)}\n${unattributedNoticeLineKo()}"
        }
        return noticeLineKo(normalized) ?: unattributedNoticeLineKo()
    }

    fun allDroppedMessageKo(providerKey: String? = null): String? {
        val dropped = countForProvider(providerKey)
        if (dropped <= 0) return null
        return "서버가 보낸 모델 ${dropped}개를 표시하지 못했어요 · ${reasonForProvider(providerKey)}"
    }

    companion object {
        const val MISSING_REASON_KO = "사유를 받지 못했어요"
        const val UNREADABLE_REASON_KO = "응답 형식을 읽지 못했어요"
        val EMPTY = DroppedModelsSummary()
    }
}

object ChatModelDroppedRegistry {
    private data class Record(
        val listRef: WeakReference<List<ChatModelOption>>,
        val summary: DroppedModelsSummary,
    )

    private val lock = Any()
    private val records = ArrayDeque<Record>()

    fun record(models: List<ChatModelOption>, summary: DroppedModelsSummary) {
        val rec = Record(
            listRef = WeakReference(models),
            summary = summary,
        )
        synchronized(lock) {
            val iter = records.iterator()
            while (iter.hasNext()) {
                val existing = iter.next().listRef.get()
                if (existing == null || existing === models) {
                    iter.remove()
                }
            }
            if (records.size >= 32) {
                records.removeFirst()
            }
            records.addLast(rec)
        }
    }

    fun resolveFor(models: List<ChatModelOption>): DroppedModelsSummary {
        synchronized(lock) {
            var matchedByIdentity: DroppedModelsSummary? = null
            val iter = records.iterator()
            while (iter.hasNext()) {
                val entry = iter.next()
                val ref = entry.listRef.get()
                if (ref == null) {
                    iter.remove()
                } else if (ref === models) {
                    matchedByIdentity = entry.summary
                }
            }
            return matchedByIdentity ?: DroppedModelsSummary.EMPTY
        }
    }

    fun clear() {
        synchronized(lock) {
            records.clear()
        }
    }
}
