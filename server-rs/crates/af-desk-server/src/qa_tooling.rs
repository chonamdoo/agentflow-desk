use std::env;
use std::ffi::OsStr;
use std::path::PathBuf;

pub fn device_tooling_present() -> bool {
    ["adb", "xcrun"]
        .into_iter()
        .any(|program| tool_path(program).is_file())
}

pub fn ios_input_tooling_present() -> bool {
    cfg!(target_os = "macos") && tool_path("axe").is_file()
}

pub fn tool_path(program: &str) -> PathBuf {
    let on_path = env::var_os("PATH").and_then(|path| {
        env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(program))
            .find(|path| path.is_file())
    });
    if program == "axe" {
        return on_path
            .or_else(|| {
                let disable_host =
                    env::var_os("AFDESK_DISABLE_HOST_AXE").as_deref() == Some(OsStr::new("1"));
                if !cfg!(target_os = "macos") || disable_host {
                    return None;
                }
                ["/opt/homebrew/bin/axe", "/usr/local/bin/axe"]
                    .into_iter()
                    .map(PathBuf::from)
                    .find(|path| path.is_file())
            })
            .unwrap_or_else(|| PathBuf::from(program));
    }
    let sdk_tool = match program {
        "adb" => "platform-tools/adb",
        "emulator" => "emulator/emulator",
        _ => return on_path.unwrap_or_else(|| PathBuf::from(program)),
    };
    on_path
        .or_else(|| {
            let configured = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
                .into_iter()
                .filter_map(env::var_os)
                .map(PathBuf::from);
            let defaults = env::home_dir()
                .into_iter()
                .flat_map(|home| [home.join("Library/Android/sdk"), home.join("Android/Sdk")]);
            configured
                .chain(defaults)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(sdk_tool))
                .find(|path| path.is_file())
        })
        .unwrap_or_else(|| PathBuf::from(program))
}
