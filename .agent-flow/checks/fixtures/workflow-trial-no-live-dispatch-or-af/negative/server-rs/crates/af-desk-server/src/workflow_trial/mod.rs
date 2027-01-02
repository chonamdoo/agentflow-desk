use crate::features::af_cli::cli::run_af;
use crate::send_execute::dispatch;
use af_desk_bots::af_exec::run;

pub fn leak_trial() {
    run_af();
    dispatch();
    run();
}
