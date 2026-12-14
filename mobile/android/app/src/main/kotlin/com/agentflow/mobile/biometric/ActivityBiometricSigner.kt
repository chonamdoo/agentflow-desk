package com.agentflow.mobile.biometric

import android.security.keystore.KeyPermanentlyInvalidatedException
import androidx.biometric.BiometricPrompt
import com.agentflow.mobile.core.model.BiometricSigning
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import java.util.concurrent.atomic.AtomicBoolean
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext

@Singleton
class ActivityBiometricSigner @Inject constructor(
    private val keys: AndroidBiometricKeys,
    private val coordinator: ActivityBiometricCoordinator,
) : BiometricSigner {

    override suspend fun sign(request: BiometricSignRequest): Result<String> = withContext(Dispatchers.Main) {
        if (!coordinator.hasAttachedHost()) {
            return@withContext Result.failure(IllegalStateException("화면이 열려 있지 않아 지문 인증을 열 수 없습니다"))
        }
        if (!coordinator.isStrongAvailable()) {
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
            val settled = AtomicBoolean(false)
            val attemptToken = coordinator.requestHardwareSign(
                title = request.title,
                subtitle = request.subtitle,
                cryptoObject = BiometricPrompt.CryptoObject(signature),
            ) { authOutcome ->
                val signed = authOutcome.fold(
                    onSuccess = { authResult ->
                        runCatching {
                            val signing = requireNotNull(authResult?.cryptoObject?.signature) { "서명 객체가 없습니다" }
                            signing.update(BiometricSigning.signingBytes(request.payload))
                            BiometricSigning.encodeSignature(signing.sign())
                        }.fold(
                            { Result.success(it) },
                            { Result.failure(IllegalStateException("서명하지 못했습니다")) },
                        )
                    },
                    onFailure = { err -> Result.failure(err) },
                )
                if (settled.compareAndSet(false, true) && cont.isActive) {
                    cont.resume(signed)
                }
            }
            if (attemptToken != null) {
                cont.invokeOnCancellation {
                    settled.set(true)
                    coordinator.cancelAttemptByToken(attemptToken)
                }
            }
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
