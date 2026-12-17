//! `cleanup_staging` removes every staging directory in the process, so this
//! test runs in its own binary.

use whisker_credentials::{MaterializedDir, cleanup_staging};

#[test]
fn explicit_cleanup_removes_live_staging_without_affecting_other_temp_dirs() {
    let unrelated = tempfile::tempdir().unwrap();
    let unrelated_file = unrelated.path().join("keep");
    std::fs::write(&unrelated_file, b"keep").unwrap();
    let staged = MaterializedDir::new().unwrap();
    let path = staged.write("secret.p8", b"secret").unwrap();
    cleanup_staging().unwrap();
    assert!(!path.exists());
    assert!(!staged.dir_path().exists());
    assert!(unrelated_file.exists());
    assert!(staged.write("secret.p8", b"secret").is_err());
}
