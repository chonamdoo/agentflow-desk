use http::StatusCode;

pub use af_protocol::capabilities::{
    CAPABILITY_UNAVAILABLE_CODE, CapabilityId as Capability, CapabilityUnavailableReason as Reason,
};

pub fn reason_status(reason: Reason) -> StatusCode {
    match reason {
        Reason::NotBuilt | Reason::UnsupportedPlatform => StatusCode::NOT_IMPLEMENTED,
        Reason::MissingDependency | Reason::Disabled => StatusCode::SERVICE_UNAVAILABLE,
    }
}
