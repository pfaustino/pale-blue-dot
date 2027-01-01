mod common;

use pale_blue_dot_rs::catalog::slice_at;
use pale_blue_dot_rs::jobs::run_cpu_job;
use serde_json::json;
use std::path::PathBuf;

fn ensure_vina_path() {
    if std::env::var("PBD_VINA_PATH").ok().filter(|v| !v.is_empty()).is_some() {
        return;
    }
    let local = PathBuf::from("/tmp/vina-prep/vina_1.2.5_linux_x86_64");
    if local.is_file() {
        std::env::set_var("PBD_VINA_PATH", local);
    }
}

#[test]
fn vina_docking_unit_is_reproducible_for_quorum() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    ensure_vina_path();
    let unit = json!({
        "unitId": "wu-vina",
        "researchCause": "neglected-diseases",
        "slice": slice_at("neglected-diseases", 0).unwrap(),
        "unitIndex": 1,
        "seed": 1701
    });
    let a = run_cpu_job("neglected-diseases", &unit, dir.path()).expect("first vina run");
    let b = run_cpu_job("neglected-diseases", &unit, dir.path()).expect("second vina run");
    assert_eq!(a["researchCause"], "neglected-diseases");
    assert_eq!(a["engine"]["name"], "AutoDock Vina");
    assert_eq!(a["engine"]["cpu"], 1);
    assert_eq!(a["sha256"], b["sha256"]);
    assert_eq!(a["ligands"][0]["affinityMilli"], b["ligands"][0]["affinityMilli"]);
    assert!(a["sha256"].as_str().unwrap().len() == 64);
}
