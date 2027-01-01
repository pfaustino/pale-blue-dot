use pale_blue_dot_rs::boinc::ensure_workload_bundle;
use pale_blue_dot_rs::project;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

pub fn pack_offline_bundle(data_dir: &Path) {
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_FIXTURE_DIR", repo_root().join("runner").join("fixtures"));
    std::env::remove_var("PBD_BOINC_SERVER_URL");
    ensure_workload_bundle(data_dir).expect("offline bundle");
    let project_json = data_dir.join("projects/pale-blue-dot/project.json");
    project::load_project_file(&project_json).unwrap();
}

pub fn temp_data() -> TempDir {
    pale_blue_dot_rs::power::reset_for_tests();
    tempfile::tempdir().unwrap()
}

#[allow(dead_code)]
pub fn node_available() -> bool {
    Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}
