use std::path::Path;

pub use af_desk_db_base::doctor_probe::{
    DbProbeReport, DoctorMetadataSnapshot, DoctorObservedTableCounts, DoctorStorageStats,
    DoctorTableCounts,
};

pub fn probe_readonly(db_path: &Path, migrations_dir: Option<&Path>) -> DbProbeReport {
    af_desk_db_base::doctor_probe::probe_readonly_with(
        db_path,
        migrations_dir,
        crate::migrate::find_migrations_dir,
        crate::migrate::unknown_migrations,
    )
}
