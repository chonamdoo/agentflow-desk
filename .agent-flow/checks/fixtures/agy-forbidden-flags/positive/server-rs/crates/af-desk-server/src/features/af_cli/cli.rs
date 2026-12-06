pub fn exec_args(mode: Mode, provider: SupportedProvider) -> &'static [&'static str] {
    match (mode, provider) {
        (Self::FullBypass, SupportedProvider::Claude) => &["--dangerously-skip-permissions"],
        (_, SupportedProvider::Agy) => &[],
    }
}
