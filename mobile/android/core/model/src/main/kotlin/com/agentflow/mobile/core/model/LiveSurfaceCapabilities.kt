package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

@Immutable
sealed interface LiveCapabilityState {
    data object Available : LiveCapabilityState
    data class Unavailable(val reason: String?) : LiveCapabilityState
    data object Missing : LiveCapabilityState
}

val LIVE_SURFACE_OPENABLE_KINDS: List<LiveSurfaceKind> = listOf(
    LiveSurfaceKind.ANDROID,
    LiveSurfaceKind.IOS,
    LiveSurfaceKind.CHROME,
)

@Immutable
data class LiveSurfaceCapabilities(
    val surface: LiveCapabilityState = LiveCapabilityState.Missing,
    val android: LiveCapabilityState = LiveCapabilityState.Missing,
    val ios: LiveCapabilityState = LiveCapabilityState.Missing,
    val chrome: LiveCapabilityState = LiveCapabilityState.Missing,
    val remoteControl: LiveCapabilityState = LiveCapabilityState.Missing,
) {
    val surfaceAvailable: Boolean
        get() = surface == LiveCapabilityState.Available

    val remoteControlAvailable: Boolean
        get() = surfaceAvailable && remoteControl == LiveCapabilityState.Available

    val isReported: Boolean
        get() = surface != LiveCapabilityState.Missing

    fun forKind(kind: LiveSurfaceKind): LiveCapabilityState {
        if (!surfaceAvailable) return surface
        return when (kind) {
            LiveSurfaceKind.ANDROID -> android
            LiveSurfaceKind.IOS -> ios
            LiveSurfaceKind.CHROME -> chrome
            LiveSurfaceKind.UNKNOWN -> LiveCapabilityState.Missing
        }
    }
}

@Immutable
data class LiveSurfaceTarget(
    val id: String,
    val name: String,
    val isStopped: Boolean = false,
    val canBoot: Boolean? = null,
    val bootBlockedReason: String? = null,
) {
    val isBootBlocked: Boolean
        get() = isStopped && canBoot == false
}

fun liveSurfaceKindLabel(kind: LiveSurfaceKind): String = when (kind) {
    LiveSurfaceKind.ANDROID -> "Android 에뮬레이터"
    LiveSurfaceKind.IOS -> "iOS 시뮬레이터"
    LiveSurfaceKind.CHROME -> "Chrome"
    LiveSurfaceKind.UNKNOWN -> "실행 화면"
}

fun liveCapabilityReasonText(kind: LiveSurfaceKind, state: LiveCapabilityState): String? = when (state) {
    LiveCapabilityState.Available -> null
    LiveCapabilityState.Missing -> "컴퓨터가 이 기능을 알려 주지 않았어요."
    is LiveCapabilityState.Unavailable -> liveCapabilityReasonText(kind, state.reason)
}

fun liveCapabilityReasonText(kind: LiveSurfaceKind, reason: String?): String = when (reason) {
    "missing_dependency" -> when (kind) {
        LiveSurfaceKind.ANDROID -> "컴퓨터에 Android 개발 도구(adb)가 없어요."
        LiveSurfaceKind.IOS -> "컴퓨터에 iOS 시뮬레이터 도구가 없어요."
        LiveSurfaceKind.CHROME -> "컴퓨터에 Chrome이 없어요."
        LiveSurfaceKind.UNKNOWN -> "컴퓨터에 필요한 도구가 없어요."
    }
    "unsupported_platform" -> "이 컴퓨터에서는 쓸 수 없어요."
    "disabled" -> "컴퓨터 설정에서 꺼져 있어요."
    "not_built" -> "이 서버 판에는 아직 없어요."
    else -> "지금은 컴퓨터에서 쓸 수 없어요."
}

fun liveSurfaceOpenErrorText(
    kind: LiveSurfaceKind,
    statusCode: Int,
    code: String?,
    reason: String?,
    isReadOnly: Boolean = true,
): String {
    val label = liveSurfaceKindLabel(kind)
    return when {
        code == "in_use" -> "$label 화면을 다른 작업에서 쓰고 있어요. 그 화면을 닫은 뒤 다시 눌러 주세요."
        code == "ambiguous_device" -> "같은 이름의 Android 에뮬레이터가 여러 대 켜져 있어요. 컴퓨터에서 확인해 주세요."
        code == "device_shutting_down" -> "기기를 끄는 중이에요. 완전히 꺼진 뒤 다시 선택해 주세요."
        code == "capability_unavailable" -> liveCapabilityReasonText(kind, reason)
        code == "device_not_found" -> "선택한 Android 가상 기기를 찾지 못했어요. 목록을 새로고침한 뒤 다시 눌러 주세요."
        code == "invalid_target_id" -> "Android 가상 기기 이름이 올바르지 않아요. 목록을 새로고침한 뒤 다시 눌러 주세요."
        code == "invalid_input" && kind == LiveSurfaceKind.ANDROID ->
            "Android 가상 기기 요청 형식이 올바르지 않아요. 목록을 새로고침한 뒤 다시 눌러 주세요."
        code == "boot_timeout" -> "Android 가상 기기가 제시간에 켜지지 않았어요. 다시 시도하거나 컴퓨터에서 확인해 주세요."
        code == "boot_failed" -> "Android 가상 기기를 켜지 못했어요. 컴퓨터에서 에뮬레이터 상태를 확인한 뒤 다시 눌러 주세요."
        code == "session_archived" || code == "project_archived" -> "보관한 대화에서는 화면을 열 수 없어요."
        code == "live_surface_limit_exceeded" -> "열린 화면이 너무 많아요. 하나를 닫은 뒤 다시 눌러 주세요."
        statusCode == 401 -> "컴퓨터와 다시 연결해 주세요."
        code == "mobile_readonly" -> "이 휴대폰은 보기만 할 수 있어요. 화면은 허용한 컴퓨터에서 열어 주세요."
        statusCode == 403 && !isReadOnly && kind == LiveSurfaceKind.IOS ->
            "프로젝트로 범위가 제한된 휴대폰은 켜진 iOS 시뮬레이터를 직접 골라야 해요. 목록을 새로고침한 뒤 다시 선택해 주세요."
        statusCode == 403 && !isReadOnly ->
            "프로젝트로 범위가 제한된 휴대폰은 새 기기를 켤 수 없어요. 이미 켜진 허용 기기만 선택하거나 허용된 컴퓨터에서 켜 주세요."
        statusCode == 403 -> "이 휴대폰은 보기만 할 수 있어요. 화면은 허용한 컴퓨터에서 열어 주세요."
        statusCode == 404 -> "대화를 찾을 수 없어요. 새로고침한 뒤 다시 눌러 주세요."
        statusCode == 400 && kind == LiveSurfaceKind.IOS ->
            "켜진 iOS 시뮬레이터가 없어요. 컴퓨터에서 시뮬레이터를 켠 뒤 다시 눌러 주세요."
        statusCode == 400 && kind == LiveSurfaceKind.ANDROID ->
            "Android 에뮬레이터를 찾지 못했어요. 컴퓨터에서 에뮬레이터를 켠 뒤 다시 눌러 주세요."
        else -> "$label 화면을 열지 못했어요. 잠시 뒤 다시 눌러 주세요."
    }
}

fun liveSurfaceStateErrorText(reasonCode: String?, message: String?): String? = when (reasonCode?.trim()?.lowercase()) {
    "boot_timeout" -> "Android 가상 기기가 제시간에 켜지지 않았어요. 다시 시도하거나 컴퓨터에서 확인해 주세요."
    "boot_failed" -> "Android 가상 기기를 켜지 못했어요. 컴퓨터에서 에뮬레이터 상태를 확인한 뒤 다시 눌러 주세요."
    "device_booting" -> "기기를 켜는 중이에요. 다 켜진 뒤 조작해 주세요."
    "device_not_found" -> "선택한 Android 가상 기기를 찾지 못했어요. 목록을 새로고침한 뒤 다시 눌러 주세요."
    "invalid_target_id" -> "Android 가상 기기 이름이 올바르지 않아요. 목록을 새로고침한 뒤 다시 눌러 주세요."
    "in_use" -> "다른 작업에서 쓰고 있는 기기예요. 그 화면을 닫은 뒤 다시 눌러 주세요."
    "ambiguous_device" -> "같은 이름의 Android 에뮬레이터가 여러 대 켜져 있어요. 컴퓨터에서 확인해 주세요."
    "device_shutting_down" -> "기기를 끄는 중이에요. 완전히 꺼진 뒤 다시 선택해 주세요."
    else -> message?.takeIf { it.isNotBlank() }
}

fun liveSurfaceBootBlockedText(reason: String?): String = when {
    reason?.contains("project-scoped", ignoreCase = true) == true ->
        "프로젝트로 범위가 제한된 휴대폰은 새 기기를 켤 수 없어요. 이미 켜진 허용 기기만 선택하거나 허용된 컴퓨터에서 켜 주세요."
    reason.isNullOrBlank() ->
        "이 휴대폰에서는 꺼진 가상 기기를 켤 수 없어요. 이미 켜진 허용 기기만 선택해 주세요."
    else -> "이 휴대폰에서는 꺼진 가상 기기를 켤 수 없어요. 이미 켜진 허용 기기만 선택하거나 허용된 컴퓨터에서 켜 주세요."
}

fun liveSurfaceShutdownErrorText(statusCode: Int, code: String?): String = when {
    statusCode == 403 || code?.trim()?.lowercase() == "forbidden" ->
        "이 휴대폰은 공유 기기 전원을 끌 수 없어요. 허용된 컴퓨터에서 종료해 주세요."
    statusCode == 401 -> "컴퓨터와 다시 연결해 주세요."
    statusCode == 400 -> "이 대상은 전원 종료를 지원하지 않아요."
    else -> "기기 전원을 끄지 못했어요. 잠시 뒤 다시 시도해 주세요."
}
