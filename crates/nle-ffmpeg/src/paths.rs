//! Filesystem paths as ffmpeg/ffprobe arguments.
//!
//! `--` stops option parsing, but it does not stop the URL parser: a relative
//! `a:b.mp4` names protocol `a` and fails with "Protocol not found". A leading
//! `./` makes the path unambiguously local and leaves its location unchanged.

use std::ffi::OsString;
use std::path::{Component, Path};

/// Prefixes that are ffmpeg protocol escapes, not part of a local name:
/// `file:out.mp4` writes `out.mp4` and `pipe:1` is a stream. The user wrote
/// the protocol deliberately, so keep it.
const PROTOCOL_ESCAPES: [&str; 2] = ["file:", "pipe:"];

/// A real URL scheme (`https://…`, `rtmp://…`) is a protocol the user asked
/// for, not a local name that happens to contain a colon. `Path` splits it as
/// `https:` + `/` + …, so check the whole spelling before the first `://`.
fn is_real_protocol(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.split_once("://").is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// A relative first component with a colon is a local file, not a protocol.
fn is_local_colon_name(path: &Path) -> bool {
    if is_real_protocol(path) {
        return false;
    }
    matches!(
        path.components().next(),
        Some(Component::Normal(first))
            if {
                let first = first.to_string_lossy();
                first.contains(':') && !PROTOCOL_ESCAPES.iter().any(|p| first.starts_with(p))
            }
    )
}

/// Render `path` so ffmpeg reads it as a file, not a URL protocol.
///
/// Only the *first* component matters — `/abs/a:b.mp4` and `sub/a:b.mp4`
/// already parse as paths and are returned unchanged. An explicit `file:` or
/// `pipe:` prefix is likewise left alone, as is a real `<scheme>://` URL: nile
/// output names are local unless the user asks for a protocol.
pub fn local_path_arg(path: &Path) -> String {
    if is_local_colon_name(path) {
        format!("./{}", path.display())
    } else {
        path.display().to_string()
    }
}

/// [`local_path_arg`] as an `OsString`, preserving non-UTF-8 path bytes.
///
/// Use this where the argv is already an `OsString` (`Command::arg`): the
/// `String` helper is lossy via `Path::display`, so a non-UTF-8 asset would be
/// renamed on the way to ffmpeg.
pub fn local_path_arg_os(path: &Path) -> OsString {
    if is_local_colon_name(path) {
        let mut arg = OsString::from("./");
        arg.push(path.as_os_str());
        arg
    } else {
        path.as_os_str().to_os_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_protocol_like_path_is_rendered_as_a_local_file() {
        // `--` guards option injection, not ffmpeg's URL parser: a first
        // component with `:` needs `./` to stay a file. Nested and absolute
        // paths already parse as paths and must not move.
        assert_eq!(local_path_arg(Path::new("out.mp4")), "out.mp4");
        assert_eq!(local_path_arg(Path::new("a:b.mp4")), "./a:b.mp4");
        assert_eq!(local_path_arg(Path::new("sub/a:b.mp4")), "sub/a:b.mp4");
        assert_eq!(local_path_arg(Path::new("/abs/a:b.mp4")), "/abs/a:b.mp4");
        assert_eq!(local_path_arg(Path::new("./a:b.mp4")), "./a:b.mp4");
        assert_eq!(local_path_arg(Path::new("../a:b.mp4")), "../a:b.mp4");
    }

    #[test]
    fn an_explicit_protocol_escape_is_left_alone() {
        // `file:`/`pipe:` are the user's own escape: rewriting them would
        // turn `file:out.mp4` into a literal file named `file:out.mp4`.
        assert_eq!(local_path_arg(Path::new("file:out.mp4")), "file:out.mp4");
        assert_eq!(local_path_arg(Path::new("pipe:1")), "pipe:1");
        // Every other colon is still a local name.
        assert_eq!(
            local_path_arg(Path::new("files:out.mp4")),
            "./files:out.mp4"
        );
    }

    #[test]
    fn a_real_protocol_is_left_alone() {
        // A hand-authored remote asset keeps its scheme: prefixing `./`
        // would turn `https://host/a.mp4` into a local name.
        for url in [
            "https://example.com/a.mp4",
            "rtmp://host/live",
            "rtsp://cam/1",
            "srt://host:9000",
        ] {
            assert_eq!(local_path_arg(Path::new(url)), url);
            assert_eq!(local_path_arg_os(Path::new(url)), OsString::from(url));
        }
        // A nested local name that merely contains `://` is not a scheme.
        assert_eq!(
            local_path_arg(Path::new("sub/https://x.mp4")),
            "sub/https://x.mp4"
        );
        // …while a relative colon name still gets the `./` guard.
        assert_eq!(local_path_arg(Path::new("a:b.mp4")), "./a:b.mp4");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_path_bytes_survive_the_os_helper() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let raw = OsString::from_vec(b"a\xff:b.mp4".to_vec());
        let arg = local_path_arg_os(Path::new(&raw));
        assert_eq!(arg.as_bytes(), b"./a\xff:b.mp4");
        // The `String` helper is lossy by design; a `Command::arg` caller
        // has no reason to take that loss.
        assert_ne!(local_path_arg(Path::new(&raw)).as_bytes(), arg.as_bytes());
    }
}
