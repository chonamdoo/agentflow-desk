# PR #1425 AVD evidence (Refs #1047)

- Final head under test: 6aef15ffa314f012a1b2ea77bf8f3ab3dface889 (rebased on origin/main)
- Device / API / APK SHA256 / server: see env.txt
- Server: af-desk-server built from the same head (debug), isolated home
- real-adb: real MainActivity, real AppUpdateManager, adb install (installer=null)
- real-play: real MainActivity, real AppUpdateManager, pm install -i com.android.vending
- fake-play: real ViewModel/source/screens, FakeAppUpdateManager only at the Play boundary, pm install -i com.android.vending
