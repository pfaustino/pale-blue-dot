use std::env;
use std::path::{Path, PathBuf};

pub fn resolve_data_dir() -> PathBuf {
    if let Ok(dir) = env::var("PBD_DATA_DIR") {
        return PathBuf::from(dir);
    }
    if env::var("PBD_INSTALLED").ok().as_deref() == Some("1") {
        if cfg!(windows) {
            if let Ok(base) = env::var("LOCALAPPDATA") {
                return PathBuf::from(base).join("PaleBlueDot").join("data");
            }
            if let Some(home) = env::var_os("USERPROFILE") {
                return PathBuf::from(home)
                    .join("AppData")
                    .join("Local")
                    .join("PaleBlueDot")
                    .join("data");
            }
        }
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("PaleBlueDot")
                .join("data");
        }
    }
    PathBuf::from("data")
}

pub fn repo_root() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(cwd) = env::current_dir() {
        candidates.push(cwd.clone());
        if let Some(parent) = cwd.parent() {
            candidates.push(parent.to_path_buf());
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.to_path_buf());
            if let Some(parent) = dir.parent() {
                candidates.push(parent.to_path_buf());
                if let Some(grand) = parent.parent() {
                    candidates.push(grand.to_path_buf());
                }
            }
        }
    }
    for candidate in candidates {
        if candidate.join("boinc-server").join("pack.js").is_file() {
            return Some(candidate);
        }
        if candidate.join("runner-rs").is_dir() && candidate.join("boinc-server").is_dir() {
            return Some(candidate);
        }
    }
    None
}

pub fn fixture_root() -> Option<PathBuf> {
    if let Ok(dir) = env::var("PBD_FIXTURE_DIR") {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            return Some(path);
        }
    }
    repo_root().map(|root| root.join("runner").join("fixtures")).filter(|p| p.is_dir())
}

pub fn dashboard_dir() -> Option<PathBuf> {
    if let Ok(dir) = env::var("PBD_DASHBOARD_DIR") {
        let path = PathBuf::from(dir);
        if path.join("index.html").is_file() {
            return Some(path);
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let installed = dir.join("public");
            if installed.join("index.html").is_file() {
                return Some(installed);
            }
        }
    }
    let crate_public = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("public");
    if crate_public.join("index.html").is_file() {
        return Some(crate_public);
    }
    repo_root()
        .map(|root| root.join("runner-rs").join("public"))
        .filter(|p| p.join("index.html").is_file())
        .or_else(|| {
            repo_root()
                .map(|root| root.join("runner").join("src").join("public"))
                .filter(|p| p.join("index.html").is_file())
        })
}

pub fn offline() -> bool {
    env::var("PBD_OFFLINE").ok().as_deref() == Some("1")
}

pub fn installed() -> bool {
    env::var("PBD_INSTALLED").ok().as_deref() == Some("1")
}

pub fn fixture_path(cause: &str, name: &str) -> Option<PathBuf> {
    fixture_root().map(|root| root.join(cause).join(name)).filter(|p| p.is_file())
}

pub fn ensure_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)
}
