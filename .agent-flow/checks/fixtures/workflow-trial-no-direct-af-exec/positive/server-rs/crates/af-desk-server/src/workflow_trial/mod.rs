use crate::direct_api::call_direct;
use crate::providers::run_model;

pub fn check_trial() {
    call_direct();
    run_model();
}
