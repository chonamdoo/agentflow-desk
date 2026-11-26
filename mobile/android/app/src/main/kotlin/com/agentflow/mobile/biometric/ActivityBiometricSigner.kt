package com.agentflow.mobile.biometric

import android.security.keystore.KeyPermanentlyInvalidatedException
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import com.agentflow.mobile.core.model.BiometricSigning
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext

/** Signs the host's challenge with the hardware key through a BIOMETRIC_STRONG prompt. The activity is attached by MainActivity. */
@Singleton
class ActivityBiometricSigner @Inject constructor(
    private val keys: AndroidBiometricKeys,
) : BiometricSigner {

    @Volatile
    var activity: FragmentActivity? = null

    override suspend fun sign(request: BiometricSignRequest): Result<String> = withContext(Dispatchers.Main) {
        val host = activity ?: return@withContext Result.failure(IllegalStateException("화면이 열려 있지 않아 지문 인증을 열 수 없습니다"))
        val authenticators = BiometricManager.Authenticators.BIOMETRIC_STRONG
        if (BiometricManager.from(host).canAuthenticate(authenticators) != BiometricManager.BIOMETRIC_SUCCESS) {
            return@withContext Result.failure(IllegalStateException("이 기기에 지문이 등록돼 있지 않습니다"))
        }
        if (!keys.hasKey()) {
            return@withContext Result.failure(IllegalStateException("이 기기 키가 없습니다 (설정에서 지문 인증을 등록하세요)"))
        }
        val signature = try {
            keys.newSignature()
        } catch (e: KeyPermanentlyInvalidatedException) {
            keys.delete()
            return@withContext Result.failure(IllegalStateException("지문이 바뀌어 기기 키가 무효화됐습니다. 데스크톱에서 다시 페어링하세요"))
        } catch (e: Exception) {
            return@withContext Result.failure(IllegalStateException("기기 키를 열지 못했습니다"))
        }
        suspendCancellableCoroutine { cont ->
            val prompt = BiometricPrompt(
                host,
                ContextCompat.getMainExecutor(host),
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        val outcome = runCatching {
                            val signing = requireNotNull(result.cryptoObject?.signature) { "서명 객체가 없습니다" }
                            signing.update(BiometricSigning.signingBytes(request.payload))
                            BiometricSigning.encodeSignature(signing.sign())
                        }.fold({ Result.success(it) }, { Result.failure(IllegalStateException("서명하지 못했습니다")) })
                        if (cont.isActive) cont.resume(outcome)
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        if (cont.isActive) cont.resume(Result.failure(IllegalStateException("지문 인증을 마치지 못했습니다")))
                    }

                    override fun onAuthenticationFailed() = Unit
                },
            )
            val info = BiometricPrompt.PromptInfo.Builder()
                .setTitle(request.title)
                .setSubtitle(request.subtitle)
                .setAllowedAuthenticators(authenticators)
                .setNegativeButtonText("취소")
                .build()
            cont.invokeOnCancellation { prompt.cancelAuthentication() }
            prompt.authenticate(info, BiometricPrompt.CryptoObject(signature))
        }
    }
}

@Module
@InstallIn(SingletonComponent::class)
abstract class BiometricModule {
    @Binds
    @Singleton
    abstract fun bindSigner(impl: ActivityBiometricSigner): BiometricSigner

    @Binds
    @Singleton
    abstract fun bindKeys(impl: AndroidBiometricKeys): com.agentflow.mobile.domain.repository.BiometricKeyProvider
}
