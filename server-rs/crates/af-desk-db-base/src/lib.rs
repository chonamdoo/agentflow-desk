#![forbid(unsafe_code)]

use std::ops::Deref;

use af_desk_db_core::DbHandle;

pub struct BaseDb<'a>(pub &'a DbHandle);

impl Deref for BaseDb<'_> {
    type Target = DbHandle;

    fn deref(&self) -> &DbHandle {
        self.0
    }
}

pub mod doctor_probe;
pub mod mobile_push;
pub mod project_brief_read;
pub mod project_config;
pub mod projection;
pub mod projection_writer;
pub mod read;
pub mod settings;
pub mod settings_contract;
pub mod settings_names;
pub mod storage_maintenance;
pub mod write;
pub mod write_realtime;

#[cfg(test)]
mod project_config_tests;
