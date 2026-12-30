use pale_blue_dot_rs::remote::{
    compute_lane_for_preference, machine_hostname, register_payload, runner_commit, DeviceIdentity,
};

#[test]
fn register_payload_includes_hostname_commit_and_lane() {
    std::env::set_var("COMPUTERNAME", "MSI-LABTOP");
    let identity = DeviceIdentity {
        device_id: "pbd-test".into(),
        contributor_id: "contrib-test".into(),
    };
    let payload = register_payload(
        &identity,
        "epilepsy",
        false,
        Some("wgpu"),
        Some("NVIDIA GeForce RTX 4060 Laptop GPU"),
    );
    assert_eq!(payload["hostname"], "MSI-LABTOP");
    assert_eq!(payload["lane"], "wgpu");
    assert_eq!(payload["compute_lane"], "wgpu");
    assert_eq!(payload["gpu_name"], "NVIDIA GeForce RTX 4060 Laptop GPU");
    assert_eq!(payload["commit"], runner_commit());
    assert_eq!(payload["version"], runner_commit());
    assert_eq!(payload["capabilities"]["hostname"], "MSI-LABTOP");
    assert_eq!(payload["capabilities"]["lane"], "wgpu");
    assert!(payload["device_id"] == "pbd-test");
}

#[test]
fn cpu_preference_reports_local_cpu_lane() {
    let (lane, gpu) = compute_lane_for_preference("cpu");
    assert_eq!(lane, "local-cpu");
    assert!(gpu.is_none());
}

#[test]
fn hostname_falls_back_when_computername_is_set() {
    std::env::set_var("COMPUTERNAME", "VERIFY-BOX");
    assert_eq!(machine_hostname(), "VERIFY-BOX");
}
