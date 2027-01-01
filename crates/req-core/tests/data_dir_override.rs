//! `REQ_STUDIO_DATA_DIR` moves everything the app trusts, so only a plain folder of a local drive is taken.

use req_core::data_root::DATA_DIR_VARIABLE;
use std::path::Path;

#[test]
fn only_a_full_path_on_a_drive_is_taken() {
    let checked_data_dir = |dir| req_core::data_root::checked_data_dir(dir, DATA_DIR_VARIABLE);
    assert_eq!(checked_data_dir(r"C:\temp\profile".into()).unwrap(), Path::new(r"C:\temp\profile"));
    assert!(checked_data_dir("C:/temp/profile".into()).is_ok());
    for bad in [r"\\server\share\x", "//server/share/x", r"\\?\C:\x", r"\\.\C:\x", r"\\?\UNC\server\share", "relative", r"C:relative", r"\rooted", "", r"C:\a\..\..\b"] {
        let error = checked_data_dir(bad.into()).unwrap_err().to_string();
        assert!(error.contains("REQ_STUDIO_DATA_DIR"), "{bad}: {error}");
    }
}
