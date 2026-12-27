use std::fs;
use std::path::PathBuf;

fn shader_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("boinc-server")
        .join("shaders")
}

fn validate_wgsl(name: &str, source: &str) {
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|err| panic!("{name} failed to parse: {err}"));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .unwrap_or_else(|err| panic!("{name} failed Naga validation: {err}"));
}

#[test]
fn all_repo_wgsl_shaders_parse_and_validate_with_naga() {
    let dir = shader_dir();
    let mut shaders: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("wgsl"))
        .collect();
    shaders.sort();
    assert!(
        shaders.len() >= 8,
        "expected the BOINC shader set in {}",
        dir.display()
    );
    for path in shaders {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let source = fs::read_to_string(&path).unwrap();
        validate_wgsl(&name, &source);
    }
}

#[test]
fn alzheimers_spectral_dynamic_goertzel_index_is_naga_safe() {
    let path = shader_dir().join("alzheimers-spectral.wgsl");
    let source = fs::read_to_string(&path).unwrap();
    assert!(
        source.contains("var table = GOERTZEL_Q13;"),
        "alzheimers-spectral.wgsl must copy the const Goertzel table before dynamic indexing"
    );
    validate_wgsl("alzheimers-spectral.wgsl", &source);
}
