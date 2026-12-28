//! The `\\?\` prefix that `canonicalize` puts on Windows paths.

use std::path::{Path, PathBuf};

/// `path` in a form other programs read: `cl.exe` opens no path that starts
/// with `\\?\`, and `link.exe` no long one.
#[doc(hidden)]
pub fn without_verbatim_prefix(path: &Path) -> PathBuf {
    let Some(rest) = path.to_str().and_then(|path| path.strip_prefix(r"\\?\")) else {
        return path.to_path_buf();
    };
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return format!(r"\\{share}").into();
    }
    match rest.as_bytes() {
        [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic() => rest.into(),
        // `\\?\Volume{…}\` and other device paths have no other form.
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_the_prefix_only_where_the_path_has_another_form() {
        let long = format!(r"C:\{}\Cargo.toml", "directory\\".repeat(40));
        for (path, expected) in [
            (r"\\?\C:\app\Cargo.toml", r"C:\app\Cargo.toml"),
            (r"\\?\c:\", r"c:\"),
            (&format!(r"\\?\{long}"), &long),
            (r"\\?\UNC\server\share\app", r"\\server\share\app"),
            (r"\\?\Volume{0b1c}\app", r"\\?\Volume{0b1c}\app"),
            (r"C:\app", r"C:\app"),
            (r"\\server\share\app", r"\\server\share\app"),
            ("/home/app", "/home/app"),
            ("app/src", "app/src"),
        ] {
            assert_eq!(
                without_verbatim_prefix(Path::new(path)).to_str(),
                Some(expected),
                "{path}"
            );
        }
    }
}
