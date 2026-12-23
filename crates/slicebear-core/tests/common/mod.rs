//! Builders shared by the integration tests.

use std::path::{Path, PathBuf};

use slicebear_core::paths;

/// Copy the shipped `configs/` directory into `parent/configs`. A test then
/// changes one key on the copy and keeps every other profile as it ships.
pub fn copy_configs(parent: &Path) -> PathBuf {
    let target = parent.join("configs");
    std::fs::create_dir_all(&target).unwrap();
    for entry in std::fs::read_dir(paths::config_dir()).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), target.join(entry.file_name())).unwrap();
        }
    }
    target
}

/// Replace `from` with `to` once in one file of a test config directory. The
/// pattern must exist, so a test cannot pass after the schema moves the key.
/// CRLF line endings are normalised first, so a Windows checkout still matches.
pub fn patch_config(config_dir: &Path, file: &str, from: &str, to: &str) {
    let path = config_dir.join(file);
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\r\n", "\n");
    let patched = text.replacen(from, to, 1);
    assert_ne!(patched, text, "the pattern {from:?} moved in {file}");
    std::fs::write(path, patched).unwrap();
}

/// Upsert a TOML key inside `section` of one file in a test config directory so tests
/// remain valid whether or not the shipped profile already declares that key.
pub fn upsert_config(config_dir: &Path, file: &str, section: &str, key: &str, value: &str) {
    let path = config_dir.join(file);
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\r\n", "\n");
    let patched = slicebear_core::config::upsert_toml_key(&text, section, key, value);
    std::fs::write(path, patched).unwrap();
}
