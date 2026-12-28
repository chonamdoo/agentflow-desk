package com.agentflow.mobile

import android.app.Application
import coil3.ImageLoader
import coil3.PlatformContext
import coil3.SingletonImageLoader
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import coil3.svg.SvgDecoder
import com.agentflow.mobile.fileviewer.FileViewerTempStore
import com.agentflow.mobile.notification.ApprovalNotifier
import dagger.hilt.android.HiltAndroidApp
import javax.inject.Inject
import okhttp3.OkHttpClient

@HiltAndroidApp
class AgentFlowApplication : Application(), SingletonImageLoader.Factory {

    @Inject
    lateinit var okHttpClient: OkHttpClient

    @Inject
    lateinit var approvalNotifier: ApprovalNotifier

    override fun onCreate() {
        super.onCreate()
        approvalNotifier.ensureChannels()
        FileViewerTempStore(cacheDir).sweepStale(onStartup = true)
    }

    override fun newImageLoader(context: PlatformContext): ImageLoader =
        ImageLoader.Builder(context)
            .components {
                add(OkHttpNetworkFetcherFactory(callFactory = { okHttpClient }))
                add(SvgDecoder.Factory())
            }
            .build()
}
