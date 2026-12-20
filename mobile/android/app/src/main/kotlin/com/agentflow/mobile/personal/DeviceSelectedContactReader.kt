package com.agentflow.mobile.personal

import android.content.Context
import android.net.Uri
import android.provider.ContactsContract
import com.agentflow.mobile.core.model.DevicePermissionStatus
import com.agentflow.mobile.core.model.PersonalAccessPolicy
import com.agentflow.mobile.core.model.PersonalContactField
import com.agentflow.mobile.core.model.SelectedContactShare
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton

sealed interface SelectedContactReadResult {
    data class Success(val contact: SelectedContactShare) : SelectedContactReadResult
    data class Unavailable(val status: DevicePermissionStatus) : SelectedContactReadResult
}

interface DeviceSelectedContactReader {
    fun readSelectedContact(
        contactUri: Uri?,
        allowedFields: List<PersonalContactField>,
    ): SelectedContactReadResult
}

@Singleton
class AndroidDeviceSelectedContactReader @Inject constructor(
    @ApplicationContext private val context: Context,
) : DeviceSelectedContactReader {

    override fun readSelectedContact(
        contactUri: Uri?,
        allowedFields: List<PersonalContactField>,
    ): SelectedContactReadResult {
        if (contactUri == null) {
            return SelectedContactReadResult.Unavailable(DevicePermissionStatus.EMPTY_NO_TARGET)
        }
        val allowedSet = allowedFields.toSet()
        if (allowedSet.isEmpty()) {
            return SelectedContactReadResult.Unavailable(DevicePermissionStatus.EMPTY_NO_TARGET)
        }
        val collected = linkedMapOf<PersonalContactField, String>()
        var restrictedDataAccess = false
        try {
            if (PersonalContactField.DISPLAY_NAME in allowedSet) {
                context.contentResolver.query(
                    contactUri,
                    arrayOf(ContactsContract.Contacts.DISPLAY_NAME_PRIMARY),
                    null,
                    null,
                    null,
                )?.use { cursor ->
                    if (cursor.moveToFirst()) {
                        val idx = cursor.getColumnIndex(ContactsContract.Contacts.DISPLAY_NAME_PRIMARY)
                        if (idx >= 0) {
                            cursor.getString(idx)?.trim()?.takeIf { it.isNotEmpty() }?.let {
                                collected[PersonalContactField.DISPLAY_NAME] = it
                            }
                        }
                    }
                }
            }
            val needsDetailFields = allowedSet.any { it != PersonalContactField.DISPLAY_NAME }
            if (needsDetailFields) {
                val dataUri = Uri.withAppendedPath(
                    contactUri,
                    ContactsContract.Contacts.Data.CONTENT_DIRECTORY,
                )
                try {
                    context.contentResolver.query(
                        dataUri,
                        arrayOf(
                            ContactsContract.Data.MIMETYPE,
                            ContactsContract.Data.DATA1,
                        ),
                        null,
                        null,
                        null,
                    )?.use { cursor ->
                        val mimeIdx = cursor.getColumnIndex(ContactsContract.Data.MIMETYPE)
                        val data1Idx = cursor.getColumnIndex(ContactsContract.Data.DATA1)
                        while (cursor.moveToNext()) {
                            if (mimeIdx < 0 || data1Idx < 0) continue
                            val mime = cursor.getString(mimeIdx).orEmpty()
                            val value = cursor.getString(data1Idx)?.trim().orEmpty()
                            if (value.isEmpty()) continue
                            when (mime) {
                                ContactsContract.CommonDataKinds.Phone.CONTENT_ITEM_TYPE ->
                                    if (PersonalContactField.PHONE in allowedSet &&
                                        PersonalContactField.PHONE !in collected
                                    ) {
                                        collected[PersonalContactField.PHONE] = value
                                    }
                                ContactsContract.CommonDataKinds.Email.CONTENT_ITEM_TYPE ->
                                    if (PersonalContactField.EMAIL in allowedSet &&
                                        PersonalContactField.EMAIL !in collected
                                    ) {
                                        collected[PersonalContactField.EMAIL] = value
                                    }
                                ContactsContract.CommonDataKinds.Organization.CONTENT_ITEM_TYPE ->
                                    if (PersonalContactField.ORGANIZATION in allowedSet &&
                                        PersonalContactField.ORGANIZATION !in collected
                                    ) {
                                        collected[PersonalContactField.ORGANIZATION] = value
                                    }
                            }
                        }
                    }
                } catch (_: SecurityException) {
                    restrictedDataAccess = true
                }
            }
        } catch (_: SecurityException) {
            return SelectedContactReadResult.Unavailable(DevicePermissionStatus.RESTRICTED_LIMITED)
        }
        val filtered = PersonalAccessPolicy.filterSelectedContactFields(
            rawFields = collected,
            allowedFields = allowedFields,
        )
        return when {
            !filtered.isEmpty -> SelectedContactReadResult.Success(filtered)
            restrictedDataAccess -> SelectedContactReadResult.Unavailable(DevicePermissionStatus.RESTRICTED_LIMITED)
            else -> SelectedContactReadResult.Unavailable(DevicePermissionStatus.EMPTY_NO_TARGET)
        }
    }
}
