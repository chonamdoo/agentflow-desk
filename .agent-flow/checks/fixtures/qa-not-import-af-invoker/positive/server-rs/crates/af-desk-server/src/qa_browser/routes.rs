use super::policy::allowed_hostname;

pub fn check_host(host: &str) -> bool {
    allowed_hostname(host)
}
