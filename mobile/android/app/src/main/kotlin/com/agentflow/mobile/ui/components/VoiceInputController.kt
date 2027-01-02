package com.agentflow.mobile.ui.components

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.RequiresApi
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.MutableLongState
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.agentflow.mobile.R
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyTypeScale
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowVoiceMetrics
import java.util.Locale
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.sin

internal sealed interface VoiceInputState {
    data class Idle(val notice: String? = null) : VoiceInputState
    data class Listening(val partialText: String = "") : VoiceInputState
    data class PermissionDenied(
        val canOpenSettings: Boolean,
        val isPermanentDenial: Boolean,
        val message: String,
    ) : VoiceInputState
    data class Unavailable(val message: String) : VoiceInputState
    data class Error(val message: String) : VoiceInputState
}

internal val VoiceInputState.isListening: Boolean
    get() = this is VoiceInputState.Listening

internal val VoiceInputState.bannerMessage: String?
    get() = when (this) {
        is VoiceInputState.Idle -> notice
        is VoiceInputState.Listening -> null
        is VoiceInputState.PermissionDenied -> message
        is VoiceInputState.Unavailable -> message
        is VoiceInputState.Error -> message
    }

internal val VoiceInputState.canOpenSettings: Boolean
    get() = (this as? VoiceInputState.PermissionDenied)?.canOpenSettings == true

internal val VoiceInputState.isErrorTone: Boolean
    get() = this is VoiceInputState.PermissionDenied || this is VoiceInputState.Error

internal enum class AndroidSpeechBackend {
    NETWORK_SERVICE,
    ON_DEVICE_SERVICE,
    INTENT_ACTIVITY,
    UNAVAILABLE,
}

internal fun mergeVoiceTranscript(prefix: String, spoken: String): String {
    val cleanSpoken = spoken.trim()
    if (cleanSpoken.isEmpty()) {
        return prefix
    }
    if (prefix.isBlank()) {
        return cleanSpoken
    }
    val trimmedPrefix = prefix.trimEnd { it == ' ' || it == '\t' }
    return if (trimmedPrefix.endsWith('\n')) {
        "$trimmedPrefix$cleanSpoken"
    } else {
        "$trimmedPrefix $cleanSpoken"
    }
}

internal fun resolveVoiceLanguageTag(locale: Locale = Locale.getDefault()): String {
    if (locale.language.equals("ko", ignoreCase = true)) {
        return "ko-KR"
    }
    val tag = locale.toLanguageTag().trim()
    return if (tag.isNotEmpty() && !tag.equals("und", ignoreCase = true)) tag else "ko-KR"
}

internal fun resolveSpeechBackend(
    sdkInt: Int,
    isRecognitionAvailable: Boolean,
    isOnDeviceAvailable: Boolean,
    hasRecognizeIntentActivity: Boolean,
): AndroidSpeechBackend {
    if (isRecognitionAvailable) {
        return AndroidSpeechBackend.NETWORK_SERVICE
    }
    if (sdkInt >= Build.VERSION_CODES.TIRAMISU && isOnDeviceAvailable) {
        return AndroidSpeechBackend.ON_DEVICE_SERVICE
    }
    if (hasRecognizeIntentActivity) {
        return AndroidSpeechBackend.INTENT_ACTIVITY
    }
    return AndroidSpeechBackend.UNAVAILABLE
}

internal fun resolvePermissionDeniedState(
    shouldShowRationaleBefore: Boolean,
    shouldShowRationaleAfter: Boolean,
    hadPriorDenial: Boolean,
): VoiceInputState.PermissionDenied {
    val permanent = !shouldShowRationaleAfter && (shouldShowRationaleBefore || hadPriorDenial)
    val message = if (permanent) {
        "마이크 권한이 꺼져 있어요. 설정에서 권한을 켜면 음성으로 입력할 수 있어요."
    } else {
        "마이크 권한이 필요해요. 다시 눌러 허용하거나 설정에서 권한을 켤 수 있어요."
    }
    return VoiceInputState.PermissionDenied(
        canOpenSettings = true,
        isPermanentDenial = permanent,
        message = message,
    )
}

internal fun mapSpeechRecognizerError(errorCode: Int): VoiceInputState = when (errorCode) {
    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> VoiceInputState.PermissionDenied(
        canOpenSettings = true,
        isPermanentDenial = false,
        message = "마이크 권한이 꺼져 있어요. 설정에서 권한을 확인해 주세요.",
    )
    SpeechRecognizer.ERROR_NO_MATCH,
    SpeechRecognizer.ERROR_SPEECH_TIMEOUT,
    -> VoiceInputState.Idle(notice = "음성이 들리지 않았어요. 다시 말씀해 주세요.")
    SpeechRecognizer.ERROR_AUDIO -> VoiceInputState.Error(
        message = "마이크에서 소리를 가져오지 못했어요. 다시 시도해 주세요.",
    )
    SpeechRecognizer.ERROR_NETWORK,
    SpeechRecognizer.ERROR_NETWORK_TIMEOUT,
    -> VoiceInputState.Error(
        message = "네트워크 연결을 확인한 뒤 다시 시도해 주세요.",
    )
    SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> VoiceInputState.Error(
        message = "음성 인식이 잠시 바빠요. 잠시 후 다시 시도해 주세요.",
    )
    SpeechRecognizer.ERROR_SERVER,
    SpeechRecognizer.ERROR_SERVER_DISCONNECTED,
    -> VoiceInputState.Error(
        message = "음성 인식 서비스에 연결하지 못했어요. 잠시 후 다시 시도해 주세요.",
    )
    SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED,
    SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE,
    -> VoiceInputState.Unavailable(
        message = "현재 언어의 음성 인식을 사용할 수 없어요.",
    )
    else -> VoiceInputState.Error(
        message = "음성 인식 중 문제가 생겼어요. 다시 시도해 주세요.",
    )
}

internal fun createSpeechRecognizerIntent(languageTag: String): Intent =
    Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
        .putExtra(RecognizerIntent.EXTRA_LANGUAGE, languageTag)
        .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
        .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)

internal fun formatKoreanSpeechSupportKo(backend: AndroidSpeechBackend): String = when (backend) {
    AndroidSpeechBackend.ON_DEVICE_SERVICE ->
        "한국어 음성 인식 지원: 이 기기에서 온디바이스 음성 인식을 사용할 수 있어요."
    AndroidSpeechBackend.NETWORK_SERVICE,
    AndroidSpeechBackend.INTENT_ACTIVITY,
    -> "한국어 음성 인식 지원: 이 기기에서 한국어 음성 인식을 사용할 수 있어요."
    AndroidSpeechBackend.UNAVAILABLE ->
        "한국어 음성 인식 지원: 이 기기에서 음성 인식 서비스를 찾지 못했어요."
}

internal fun resolveDeviceKoreanSpeechSupportKo(context: Context): String {
    val backend = runCatching {
        val isRecognitionAvailable = SpeechRecognizer.isRecognitionAvailable(context)
        val isOnDeviceAvailable = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            isOnDeviceSpeechAvailableApi33(context)
        val hasIntentActivity = createSpeechRecognizerIntent("ko-KR")
            .resolveActivity(context.packageManager) != null
        resolveSpeechBackend(
            sdkInt = Build.VERSION.SDK_INT,
            isRecognitionAvailable = isRecognitionAvailable,
            isOnDeviceAvailable = isOnDeviceAvailable,
            hasRecognizeIntentActivity = hasIntentActivity,
        )
    }.getOrDefault(AndroidSpeechBackend.UNAVAILABLE)
    return formatKoreanSpeechSupportKo(backend)
}

internal data class VoiceDestination(
    val hostId: String?,
    val baseUrl: String?,
    val pairedAt: Long?,
    val session: String,
    val target: String,
    val context: List<String?>,
    val reply: com.agentflow.mobile.core.model.RoomReplyTarget?,
)

@Stable
internal class VoiceInputController(
    private val context: Context?,
    private val readCurrentText: () -> String,
    private val emitText: (String) -> Unit,
    private val launchPermissionRequest: (String) -> Unit,
    private val launchSpeechIntent: (Intent) -> Unit,
    private val savedBaseText: MutableState<String> = mutableStateOf(""),
    private val savedPriorDenial: MutableState<Boolean> = mutableStateOf(false),
    private val savedPendingIntentToken: MutableLongState = mutableLongStateOf(0L),
    private val checkRecordPermission: () -> Boolean = {
        context != null && ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED
    },
    private val readShouldShowRationale: () -> Boolean = {
        context?.findActivity()?.let { activity ->
            ActivityCompat.shouldShowRequestPermissionRationale(activity, Manifest.permission.RECORD_AUDIO)
        } ?: false
    },
    private val createIntent: (String) -> Intent = ::createSpeechRecognizerIntent,
    private val resolveBackend: (Intent) -> AndroidSpeechBackend = { intent ->
        if (context == null) {
            AndroidSpeechBackend.UNAVAILABLE
        } else {
            val isRecognitionAvailable = SpeechRecognizer.isRecognitionAvailable(context)
            val isOnDeviceAvailable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                isOnDeviceSpeechAvailableApi33(context)
            } else {
                false
            }
            val hasRecognizeIntentActivity = intent.resolveActivity(context.packageManager) != null
            resolveSpeechBackend(
                sdkInt = Build.VERSION.SDK_INT,
                isRecognitionAvailable = isRecognitionAvailable,
                isOnDeviceAvailable = isOnDeviceAvailable,
                hasRecognizeIntentActivity = hasRecognizeIntentActivity,
            )
        }
    },
    private var locked: Boolean = false,
) {
    var state: VoiceInputState by mutableStateOf(VoiceInputState.Idle())
        private set

    var finishing by mutableStateOf(false)
        private set
    var pendingSend: String? by mutableStateOf(null)
        private set
    private var destination: VoiceDestination? = null
    private var sendWhenReady = false
    private var activeRecognizer: SpeechRecognizer? = null
    private var shouldShowRationaleBeforeRequest: Boolean = false
    private var intentTokenCounter: Long = 0L

    init {
        if (locked) savedPendingIntentToken.longValue = 0L
    }

    fun bindDestination(value: VoiceDestination) {
        if (destination != null && value != destination) stopListening()
        destination = value
    }

    fun setLocked(value: Boolean) {
        if (locked == value) return
        locked = value
        if (value) stopListening()
    }

    fun toggleListening() {
        if (state.isListening) {
            stopListening()
            return
        }
        if (locked) return
        if (!checkRecordPermission()) {
            shouldShowRationaleBeforeRequest = readShouldShowRationale()
            launchPermissionRequest(Manifest.permission.RECORD_AUDIO)
            return
        }
        startRecognitionSession()
    }

    fun onPermissionResult(granted: Boolean) {
        if (granted) {
            savedPriorDenial.value = false
            startRecognitionSession()
            return
        }
        val shouldShowRationaleAfter = readShouldShowRationale()
        val hadPriorDenial = savedPriorDenial.value
        savedPriorDenial.value = true
        state = resolvePermissionDeniedState(
            shouldShowRationaleBefore = shouldShowRationaleBeforeRequest,
            shouldShowRationaleAfter = shouldShowRationaleAfter,
            hadPriorDenial = hadPriorDenial,
        )
    }

    fun onSpeechIntentResult(resultCode: Int, data: Intent?) {
        val spoken = if (resultCode == Activity.RESULT_OK) {
            data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull().orEmpty()
        } else {
            ""
        }
        onSpeechIntentSpoken(resultCode = resultCode, spoken = spoken)
    }

    internal fun onSpeechIntentSpoken(resultCode: Int, spoken: String) {
        if (savedPendingIntentToken.longValue == 0L) {
            return
        }
        savedPendingIntentToken.longValue = 0L
        completeSpeech(if (resultCode == Activity.RESULT_OK) spoken else "")
    }

    fun finishDictation(send: Boolean) {
        if (locked || !state.isListening || finishing) return
        finishing = true
        sendWhenReady = send
        try {
            activeRecognizer?.stopListening()
        } catch (_: RuntimeException) {
            stopListening()
            state = VoiceInputState.Error("음성 입력을 마치지 못했어요. 다시 시도해 주세요.")
        }
    }

    fun expireFinish() {
        if (!finishing) return
        stopListening()
        state = VoiceInputState.Error("음성 변환 시간이 초과됐어요. 다시 시도해 주세요.")
    }

    private fun completeSpeech(spoken: String) {
        val send = sendWhenReady
        clearFinish()
        state = VoiceInputState.Idle()
        if (locked || readCurrentText() != savedBaseText.value) return
        if (spoken.isBlank()) {
            if (send) state = VoiceInputState.Idle("음성이 들리지 않았어요. 다시 말씀해 주세요.")
            return
        }
        val merged = mergeVoiceTranscript(savedBaseText.value, spoken)
        emitText(merged)
        if (send) pendingSend = merged
    }

    fun consumeSend(value: String, current: VoiceDestination): Boolean {
        if (destination != current || pendingSend != value) return false
        pendingSend = null
        return true
    }

    fun discardSend() {
        sendWhenReady = false
        pendingSend = null
    }

    private fun clearFinish() {
        finishing = false
        discardSend()
    }

    fun stopListening() {
        clearFinish()
        savedPendingIntentToken.longValue = 0L
        destroyRecognizer()
        if (state.isListening) {
            state = VoiceInputState.Idle()
        }
    }

    fun onLifecycleStop() {
        clearFinish()
        destroyRecognizer()
        if (state.isListening) {
            state = VoiceInputState.Idle()
        }
    }

    fun cancelForManualEdit() {
        stopListening()
    }

    fun dismissBanner() {
        if (!state.isListening) {
            state = VoiceInputState.Idle()
        }
    }

    fun openAppSettings() {
        val targetContext = context ?: return
        val intent = Intent(
            Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
            Uri.fromParts("package", targetContext.packageName, null),
        )
        if (targetContext !is Activity) {
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        try {
            targetContext.startActivity(intent)
        } catch (_: ActivityNotFoundException) {
            state = VoiceInputState.Error("설정 화면을 열지 못했어요. 기기 설정에서 직접 권한을 확인해 주세요.")
        }
    }

    fun release() {
        clearFinish()
        destroyRecognizer()
    }

    private fun startRecognitionSession() {
        if (locked) return
        clearFinish()
        destroyRecognizer()
        savedPendingIntentToken.longValue = 0L
        savedBaseText.value = readCurrentText()

        val languageTag = resolveVoiceLanguageTag()
        val intent = createIntent(languageTag)
        val backend = resolveBackend(intent)
        when (backend) {
            AndroidSpeechBackend.NETWORK_SERVICE -> {
                val targetContext = context
                if (targetContext == null) {
                    state = VoiceInputState.Unavailable("이 기기에서는 음성 인식을 사용할 수 없어요.")
                    return
                }
                startRecognizer(
                    recognizer = SpeechRecognizer.createSpeechRecognizer(targetContext),
                    intent = intent,
                )
            }
            AndroidSpeechBackend.ON_DEVICE_SERVICE -> {
                val targetContext = context
                if (targetContext != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    startRecognizer(
                        recognizer = createOnDeviceRecognizerApi33(targetContext),
                        intent = intent,
                    )
                } else {
                    state = VoiceInputState.Unavailable("이 기기에서는 음성 인식을 사용할 수 없어요.")
                }
            }
            AndroidSpeechBackend.INTENT_ACTIVITY -> {
                try {
                    intentTokenCounter += 1L
                    savedPendingIntentToken.longValue = intentTokenCounter
                    state = VoiceInputState.Listening()
                    launchSpeechIntent(intent)
                } catch (_: ActivityNotFoundException) {
                    savedPendingIntentToken.longValue = 0L
                    state = VoiceInputState.Unavailable("이 기기에서는 음성 인식을 사용할 수 없어요.")
                }
            }
            AndroidSpeechBackend.UNAVAILABLE -> {
                state = VoiceInputState.Unavailable("이 기기에서는 음성 인식을 사용할 수 없어요.")
            }
        }
    }

    private fun startRecognizer(recognizer: SpeechRecognizer, intent: Intent) {
        activeRecognizer = recognizer
        recognizer.setRecognitionListener(
            object : RecognitionListener {
                override fun onReadyForSpeech(params: Bundle?) {
                    if (activeRecognizer !== recognizer) {
                        return
                    }
                    state = VoiceInputState.Listening()
                }

                override fun onBeginningOfSpeech() = Unit

                override fun onRmsChanged(rmsdB: Float) = Unit

                override fun onBufferReceived(buffer: ByteArray?) = Unit

                override fun onEndOfSpeech() = Unit

                override fun onError(error: Int) {
                    if (activeRecognizer !== recognizer) {
                        return
                    }
                    destroyRecognizer(expected = recognizer)
                    clearFinish()
                    state = mapSpeechRecognizerError(error)
                }

                override fun onResults(results: Bundle?) {
                    if (activeRecognizer !== recognizer) {
                        return
                    }
                    val spoken = results
                        ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                        ?.firstOrNull()
                        .orEmpty()
                    destroyRecognizer(expected = recognizer)
                    completeSpeech(spoken)
                }

                override fun onPartialResults(partialResults: Bundle?) {
                    if (activeRecognizer !== recognizer) {
                        return
                    }
                    val spoken = partialResults
                        ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                        ?.firstOrNull()
                        .orEmpty()
                    if (spoken.isNotBlank()) {
                        state = VoiceInputState.Listening(partialText = spoken)
                    }
                }

                override fun onEvent(eventType: Int, params: Bundle?) = Unit
            },
        )
        try {
            state = VoiceInputState.Listening()
            recognizer.startListening(intent)
        } catch (_: SecurityException) {
            destroyRecognizer(expected = recognizer)
            state = VoiceInputState.PermissionDenied(
                canOpenSettings = true,
                isPermanentDenial = false,
                message = "마이크 권한이 꺼져 있어요. 설정에서 권한을 확인해 주세요.",
            )
        } catch (_: RuntimeException) {
            destroyRecognizer(expected = recognizer)
            state = VoiceInputState.Unavailable("지금은 음성 인식을 시작할 수 없어요. 잠시 후 다시 시도해 주세요.")
        }
    }

    private fun destroyRecognizer(expected: SpeechRecognizer? = null) {
        val recognizer = activeRecognizer ?: return
        if (expected != null && recognizer !== expected) {
            return
        }
        activeRecognizer = null
        runCatching { recognizer.stopListening() }
        runCatching { recognizer.cancel() }
        runCatching { recognizer.destroy() }
    }
}

@RequiresApi(Build.VERSION_CODES.TIRAMISU)
private fun isOnDeviceSpeechAvailableApi33(context: Context): Boolean =
    SpeechRecognizer.isOnDeviceRecognitionAvailable(context)

@RequiresApi(Build.VERSION_CODES.TIRAMISU)
private fun createOnDeviceRecognizerApi33(context: Context): SpeechRecognizer =
    SpeechRecognizer.createOnDeviceSpeechRecognizer(context)

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}

@Composable
internal fun rememberVoiceInputController(
    currentText: String,
    onEdit: (String) -> Unit,
    enabled: Boolean = true,
): VoiceInputController {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val latestText by rememberUpdatedState(currentText)
    val latestOnEdit by rememberUpdatedState(onEdit)
    val savedBaseText = rememberSaveable { mutableStateOf("") }
    val savedPriorDenial = rememberSaveable { mutableStateOf(false) }
    val savedPendingIntentToken = rememberSaveable { mutableLongStateOf(0L) }
    val controllerRef = remember { arrayOfNulls<VoiceInputController>(1) }

    val permissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        controllerRef[0]?.onPermissionResult(granted)
    }

    val speechIntentLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.StartActivityForResult(),
    ) { result ->
        controllerRef[0]?.onSpeechIntentResult(result.resultCode, result.data)
    }

    val controller = remember(context) {
        VoiceInputController(
            context = context,
            readCurrentText = { latestText },
            emitText = { latestOnEdit(it) },
            launchPermissionRequest = { permissionLauncher.launch(it) },
            launchSpeechIntent = { speechIntentLauncher.launch(it) },
            savedBaseText = savedBaseText,
            savedPriorDenial = savedPriorDenial,
            savedPendingIntentToken = savedPendingIntentToken,
            locked = !enabled,
        ).also { controllerRef[0] = it }
    }

    DisposableEffect(controller, lifecycleOwner) {
        controllerRef[0] = controller
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) {
                controller.onLifecycleStop()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            controllerRef[0] = null
            lifecycleOwner.lifecycle.removeObserver(observer)
            controller.release()
        }
    }

    return controller
}

@Composable
internal fun voiceInputAction(
    controller: VoiceInputController,
    destination: VoiceDestination,
    enabled: Boolean,
): () -> Unit {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val preferences = remember(context) {
        context.getSharedPreferences("voice_input", Context.MODE_PRIVATE)
    }
    val key = "processing_location_acknowledged_v1"
    val koreanSupport = remember(context) { resolveDeviceKoreanSpeechSupportKo(context) }
    var pending by remember(controller, destination, enabled) { mutableStateOf(false) }
    if (pending) {
        DisposableEffect(lifecycle, destination) {
            val observer = LifecycleEventObserver { _, event ->
                if (event == Lifecycle.Event.ON_STOP) pending = false
            }
            lifecycle.addObserver(observer)
            onDispose {
                lifecycle.removeObserver(observer)
                pending = false
            }
        }
        val spec = NaraAlertSpec(
            title = stringResource(R.string.voice_input_label),
            body = "${stringResource(R.string.voice_processing_location_android)}\n\n$koreanSupport",
            confirmLabel = stringResource(R.string.voice_start),
            cancelLabel = stringResource(android.R.string.cancel),
            onConfirm = {
                if (pending && enabled && lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
                    pending = false
                    preferences.edit().putBoolean(key, true).apply()
                    controller.toggleListening()
                }
            },
            onDismiss = { pending = false },
        )
        NaraAlert(spec = spec, onConfirm = spec.onConfirm, onDismiss = spec.onDismiss)
    }
    return {
        if (enabled && lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
            if (controller.state.isListening || preferences.getBoolean(key, false)) {
                controller.toggleListening()
            } else {
                pending = true
            }
        }
    }
}

@Composable
internal fun VoiceMicButton(
    isListening: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    tag: String = "composer-voice-mic",
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (enabled && pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "voice-mic-scale",
    )
    val buttonLabel = if (isListening) "음성 입력 중지" else "음성 입력 시작"
    val processingLocation = stringResource(R.string.voice_processing_location_android)
    val stateLabel = if (isListening) {
        stringResource(R.string.voice_state_listening)
    } else {
        "${stringResource(R.string.voice_state_idle)} · $processingLocation"
    }
    val fillColor = when {
        isListening -> tokens.ember
        else -> androidx.compose.ui.graphics.Color.Transparent
    }
    val iconColor = when {
        isListening -> tokens.emberInk
        enabled -> tokens.fg2
        else -> tokens.fg4
    }

    Box(
        modifier = modifier
            .size(AgentFlowComponentSize.controlMd)
            .testTag(tag)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .clip(CircleShape)
            .semantics {
                contentDescription = buttonLabel
                selected = isListening
                stateDescription = stateLabel
                if (!enabled) {
                    disabled()
                }
            }
            .clickable(
                enabled = enabled,
                interactionSource = interactionSource,
                indication = androidx.compose.foundation.LocalIndication.current,
                role = Role.Button,
                onClickLabel = buttonLabel,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        if (isListening) {
            Box(
                modifier = Modifier
                    .size(AgentFlowVoiceMetrics.activeHalo)
                    .clip(CircleShape)
                    .background(tokens.s3, CircleShape),
            )
        }
        Box(
            modifier = Modifier
                .size(AgentFlowComponentSize.pillMd)
                .clip(CircleShape)
                .background(fillColor, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = if (isListening) DsIcons.Stop else Icons.Outlined.Mic,
                contentDescription = null,
                tint = iconColor,
                modifier = Modifier.size(if (isListening) AgentFlowLegacySpacing.dp15 else AgentFlowComponentSize.iconMd),
            )
        }
    }
}

@Composable
internal fun RowScope.VoiceToolbar(
    finishing: Boolean,
    running: Boolean,
    stopping: Boolean,
    onCancel: () -> Unit,
    onFinish: (Boolean) -> Unit,
    onStop: (() -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors.voiceComposer
    val control = Modifier
        .size(AgentFlowComponentSize.composerButton)
        .clip(CircleShape)
    val controlFill = AgentFlowTokens.colors.liftControl
    val outline = control.background(controlFill, CircleShape)
    Box(
        modifier = outline
            .testTag("composer-voice-cancel")
            .clickable(role = Role.Button, onClick = onCancel),
        contentAlignment = Alignment.Center,
    ) {
        Icon(DsIcons.Close, contentDescription = "받아쓰기 취소", modifier = Modifier.size(AgentFlowLegacySpacing.dp21), tint = tokens.fg)
    }
    if (finishing) {
        Text(
            text = "글자로 바꾸는 중…",
            modifier = Modifier.weight(1f).testTag("composer-voice-finishing"),
            style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Normal, lineHeight = AgentFlowLegacyTypeScale.lh22),
            textAlign = TextAlign.Center,
            color = tokens.sub,
        )
    } else {
        val transition = rememberInfiniteTransition(label = "voice-wave")
        val phase by transition.animateFloat(
            initialValue = 0f,
            targetValue = 6.2831855f,
            animationSpec = infiniteRepeatable(animation = tween(1500), repeatMode = RepeatMode.Restart),
            label = "voice-wave-phase",
        )
        Box(
            modifier = Modifier
                .weight(1f)
                .padding(horizontal = AgentFlowSpacing.s3u)
                .heightIn(min = AgentFlowComponentSize.pillSm)
                .testTag("composer-voice-wave")
                .semantics { contentDescription = "음성 받아쓰기 중" },
        ) {
            Canvas(Modifier.matchParentSize()) {
                val step = AgentFlowVoiceMetrics.waveStep.toPx()
                repeat((size.width / step).toInt()) { i ->
                    val half = (0.5f + 10f * abs(sin(i * 0.45f + phase) * cos(i * 0.17f))).dp.toPx()
                    val x = i * step + AgentFlowVoiceMetrics.waveInset.toPx()
                    drawLine(
                        color = tokens.sub.copy(alpha = 0.82f * (minOf(x, size.width - x) / (size.width * 0.06f)).coerceIn(0f, 1f)),
                        start = Offset(x, center.y - half),
                        end = Offset(x, center.y + half),
                        strokeWidth = AgentFlowVoiceMetrics.waveStroke.toPx(),
                        cap = StrokeCap.Round,
                    )
                }
            }
        }
        Box(
            modifier = outline
                .testTag("composer-voice-stop")
                .semantics { contentDescription = "녹음 정지 후 초안에 넣기" }
                .clickable(role = Role.Button) { onFinish(false) },
            contentAlignment = Alignment.Center,
        ) {
            Icon(DsIcons.Stop, contentDescription = null, modifier = Modifier.size(AgentFlowLegacySpacing.dp21), tint = tokens.fg)
        }
    }
    if (running) {
        Box(
            modifier = Modifier
                .padding(start = AgentFlowSpacing.s0_5u)
                .widthIn(min = AgentFlowVoiceMetrics.taskStopMinWidth)
                .heightIn(min = AgentFlowComponentSize.composerButton)
                .clip(CircleShape)
                .background(controlFill, CircleShape)
                .testTag("composer-voice-task-stop")
                .semantics { contentDescription = "에이전트 작업 중지" }
                .clickable(enabled = !stopping && onStop != null, role = Role.Button) { onStop?.invoke() }
                .padding(horizontal = AgentFlowSpacing.s1_5u),
            contentAlignment = Alignment.Center,
        ) {
            Text("작업 중지", style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold), color = tokens.fg)
        }
    } else if (!finishing) {
        Box(
            modifier = control
                .testTag("composer-voice-send")
                .background(tokens.fg)
                .clickable(role = Role.Button) { onFinish(true) },
            contentAlignment = Alignment.Center,
        ) {
            Icon(DsIcons.ArrowUp, contentDescription = "받아쓴 내용과 초안 보내기", modifier = Modifier.size(AgentFlowLegacySpacing.dp21), tint = tokens.panel)
        }
    }
}

@Composable
internal fun VoiceStatusBanner(
    state: VoiceInputState,
    onOpenSettings: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val message = state.bannerMessage
    val tokens = AgentFlowTokens.colors
    AnimatedVisibility(
        visible = message != null,
        enter = expandVertically() + fadeIn(),
        exit = shrinkVertically() + fadeOut(),
        modifier = modifier.fillMaxWidth(),
    ) {
        if (message == null) {
            return@AnimatedVisibility
        }
        val cardShape = RoundedCornerShape(AgentFlowRadius.lg)
        val accentColor = if (state.isErrorTone) tokens.failed else tokens.fg3
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("composer-voice-banner")
                .clip(cardShape)
                .background(tokens.lift, cardShape)
                .padding(start = AgentFlowSpacing.s3u, end = AgentFlowSpacing.s1_5u, top = AgentFlowSpacing.s2u, bottom = AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Icons.Outlined.Mic,
                    contentDescription = null,
                    tint = accentColor,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                Text(
                    text = message,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg2,
                    modifier = Modifier.weight(1f),
                )
                Box(
                    modifier = Modifier
                        .size(AgentFlowComponentSize.composerButton)
                        .clip(CircleShape)
                        .clickable(role = Role.Button, onClickLabel = "안내 닫기", onClick = onDismiss),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = DsIcons.Close,
                        contentDescription = "안내 닫기",
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowSpacing.s3_5u),
                    )
                }
            }
            if (state.canOpenSettings) {
                val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                ) {
                    Box(
                        modifier = Modifier
                            .heightIn(min = AgentFlowComponentSize.composerButton)
                            .testTag("composer-voice-open-settings")
                            .clip(pillShape)
                            .clickable(
                                role = Role.Button,
                                onClickLabel = "설정 열기",
                                onClick = onOpenSettings,
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        Box(
                            modifier = Modifier
                                .clip(pillShape)
                                .background(tokens.ember, pillShape)
                                .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowLegacySpacing.dp7),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = "설정 열기",
                                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                                color = tokens.emberInk,
                            )
                        }
                    }
                }
            }
        }
    }
}
