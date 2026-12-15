# PR #1425 AVD evidence (Refs #1047)

- Commit under test: ad17228412f3a79a0cf63d0868991fb01dc34f0e
- Device: Android emulator Medium_Phone (emulator-5554), Play Store present
- Server: af-desk-server built from the same commit (debug), isolated home, current=0.7.14
- App: com.agentflow.mobile 0.7.12 (25)
- real-adb: real MainActivity, real AppUpdateManager, adb install (installer=null)
- real-play: real MainActivity, real AppUpdateManager, pm install -i com.android.vending
- fake-play: real ViewModel/source/screens, FakeAppUpdateManager at the Play boundary, pm install -i com.android.vending
