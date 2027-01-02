use crate::af_exec::run_helper;
use af_desk_core::af_exec::run;

pub fn leak_exec() {
    run_helper();
    run();
}
