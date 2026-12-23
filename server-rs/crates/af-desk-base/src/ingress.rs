#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum IngressMode {
    #[default]
    Local,
    SshAttach {
        attach_port: u16,
    },
    TailscaleServe {
        host: String,
    },
}
