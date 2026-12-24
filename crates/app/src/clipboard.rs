//! What is on the system's clipboard, for pasting into the command console.
//!
//! No crate for one key: Windows is asked itself, and macOS and Linux have a
//! program that prints it.

/// The clipboard's text, or `None` when there is none or it cannot be read.
#[cfg(windows)]
pub fn text() -> Option<String> {
    use std::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(memory: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(memory: *mut c_void) -> i32;
        fn GlobalSize(memory: *mut c_void) -> usize;
    }
    /// `CF_UNICODETEXT`: UTF-16, ended by a zero.
    const UNICODE_TEXT: u32 = 13;

    // SAFETY: the memory belongs to the clipboard and stays valid while this
    // thread has the clipboard open. It is read only while it is locked, and no
    // further than its size, whether or not a zero ends it.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let memory = GetClipboardData(UNICODE_TEXT);
        let mut text = None;
        if !memory.is_null() {
            let start = GlobalLock(memory).cast::<u16>();
            if !start.is_null() {
                let units = std::slice::from_raw_parts(start, GlobalSize(memory) / 2);
                let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
                text = Some(String::from_utf16_lossy(&units[..end]));
                GlobalUnlock(memory);
            }
        }
        CloseClipboard();
        text
    }
}

/// The clipboard's text, or `None` when there is none or it cannot be read.
#[cfg(not(windows))]
pub fn text() -> Option<String> {
    const PROGRAMS: &[&[&str]] = if cfg!(target_os = "macos") {
        &[&["pbpaste"]]
    } else {
        &[
            &["wl-paste", "--no-newline"],
            &["xclip", "-selection", "clipboard", "-out"],
        ]
    };
    PROGRAMS.iter().find_map(|program| {
        let out = std::process::Command::new(program[0])
            .args(&program[1..])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        (out.status.success() && !text.is_empty()).then_some(text)
    })
}
