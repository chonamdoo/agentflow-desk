package com.agentflow.mobile.update

import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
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
}
