package com.agentflow.mobile.personal

import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Singleton

@Module
@InstallIn(SingletonComponent::class)
abstract class PersonalDeviceModule {

    @Binds
    @Singleton
    abstract fun bindDeviceCalendarBusyProvider(
        impl: AndroidDeviceCalendarBusyProvider,
    ): DeviceCalendarBusyProvider

    @Binds
    @Singleton
    abstract fun bindDeviceSelectedContactReader(
        impl: AndroidDeviceSelectedContactReader,
    ): DeviceSelectedContactReader
}
