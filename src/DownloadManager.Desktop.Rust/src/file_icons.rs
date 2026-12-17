//! Shell associations, never file contents. The UI asks for a synthetic type
//! name and keeps drawing a fallback until the shell worker replies.
use mdshared_ui::gfx::Painter;
#[cfg(windows)]
use mdshared_ui::gfx::Rect;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::start;

#[cfg(any(test, windows))]
fn association(name: &str, folder: bool) -> String {
    if folder {
        return "folder".into();
    }
    let leaf = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let ext = leaf.rsplit_once('.').map_or("", |(_, ext)| ext);
    if ext.is_empty()
        || ext.len() > 24
        || !ext
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'_' | b'-'))
    {
        return "file".into();
    }
    format!("file.{}", ext.to_ascii_lowercase())
}

pub(crate) fn draw(p: &mut Painter<'_>, name: &str, folder: bool, x: f32, y: f32) -> bool {
    #[cfg(windows)]
    {
        let dst = Rect::new(x - 8., y - 8., 16., 16.);
        windows::paint(p, dst, name, folder)
    }
    #[cfg(not(windows))]
    {
        let _ = (p, name, folder, x, y);
        false
    }
}

#[test]
fn only_a_bounded_type_reaches_the_shell() {
    assert_eq!(association(r"\\server\private\clip.MKV", false), "file.mkv");
    assert_eq!(association("home/a.b/README", false), "file");
    assert_eq!(association("archive.tar.GZ", false), "file.gz");
    assert_eq!(association("notes.zip", true), "folder");
    for name in [
        "foo.pdf:stream",
        "a.exe\0.txt?query",
        "a.abcdefghijklmnopqrstuvwxyz",
        "a.",
        "foo.jpg?auth=abc",
    ] {
        assert_eq!(association(name, false), "file");
    }
}
