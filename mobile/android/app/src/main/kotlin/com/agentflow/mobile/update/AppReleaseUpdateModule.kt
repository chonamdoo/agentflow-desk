package com.agentflow.mobile.update

import android.content.Context
import com.google.android.play.core.appupdate.AppUpdateManager
import com.google.android.play.core.appupdate.AppUpdateManagerFactory
import dagger.Binds
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.android.qualifiers.ApplicationContext
import dagger.hilt.components.SingletonComponent
import javax.inject.Singleton

@Module
@InstallIn(SingletonComponent::class)
abstract class AppReleaseUpdateModule {

    @Binds
    @Singleton
    abstract fun bindAppReleaseUpdateSource(
        impl: GooglePlayAppReleaseUpdateSource,
    ): AppReleaseUpdateSource

    companion object {
        @Provides
        @Singleton
        fun provideAppUpdateManager(
            @ApplicationContext context: Context,
        ): AppUpdateManager = AppUpdateManagerFactory.create(context)
    }
}
