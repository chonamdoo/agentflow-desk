use uuid::Uuid;

pub const AF_DELEGATION_REQUEST_ID_NAMESPACE: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

const REQUEST_ID_NAMESPACE: Uuid = match Uuid::try_parse(AF_DELEGATION_REQUEST_ID_NAMESPACE) {
    Ok(ns) => ns,
    Err(_) => panic!("AF_DELEGATION_REQUEST_ID_NAMESPACE must be a UUID"),
};

pub fn af_delegation_request_id(run_id: &str, step_id: &str) -> String {
    Uuid::new_v5(
        &REQUEST_ID_NAMESPACE,
        format!("{run_id}:{step_id}").as_bytes(),
    )
    .to_string()
}
