//! Logging for mods, with [paper](https://github.com/Fernthedev/paperlog): it
//! writes to logcat, and to files in `/sdcard/ModData/<game>/logs2`. Everywhere
//! else, messages go to the standard error.
//!
//! Log with the macros of [`tracing`], after [`init`].

use std::backtrace::Backtrace;

/// The levels of paper, which has one more than [`tracing`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
    Critical,
}

/// Log what this library logs under `tag`, which also gets a file of its own,
/// and its panics. Does nothing the second time.
pub fn init(tag: &'static str) {
    if output::init(tag) {
        std::panic::set_hook(Box::new(|panic| {
            tracing::error!("{panic}\n{}", Backtrace::force_capture());
            flush();
        }));
    }
}

/// Log a message under any tag.
pub fn write(level: Level, tag: &str, message: &str) {
    output::write(level, tag, message);
}

/// Wait until everything is written, but not for long. Paper writes from a
/// thread of its own: without this, the last messages before a crash are lost.
pub fn flush() {
    output::flush();
}

#[cfg(target_os = "android")]
mod output {
    use super::Level;
    use paper2_ffi::*;
    use std::ffi::CString;
    use std::ptr::null;

    pub fn init(tag: &'static str) -> bool {
        if paper2_tracing::init_paper_tracing(Some(tag.to_owned())).is_err() {
            return false;
        }
        if let Ok(tag) = CString::new(tag) {
            unsafe { paper2_register_context_id(tag.as_ptr()) };
        }
        true
    }

    pub fn write(level: Level, tag: &str, message: &str) {
        let level = match level {
            Level::Debug => paper2_LogLevel_Debug,
            Level::Info => paper2_LogLevel_Info,
            Level::Warn => paper2_LogLevel_Warn,
            Level::Error => paper2_LogLevel_Error,
            Level::Critical => paper2_LogLevel_Crit,
        };
        // Copies the tag and the message, but keeps the name of the file
        let file: &'static str = "";
        unsafe {
            paper2_queue_log_bytes_ffi(
                level,
                tag.as_ptr(),
                tag.len(),
                message.as_ptr(),
                message.len(),
                file.as_ptr(),
                file.len(),
                0,
                0,
                null(),
                0,
            )
        };
    }

    pub fn flush() {
        unsafe { paper2_wait_flush_timeout(1000) };
    }
}

#[cfg(not(target_os = "android"))]
mod output {
    use super::Level;

    pub fn init(_: &'static str) -> bool {
        let subscriber = tracing_subscriber::fmt().with_writer(std::io::stderr);
        subscriber.try_init().is_ok()
    }

    pub fn write(level: Level, tag: &str, message: &str) {
        eprintln!("{level:?} {tag}: {message}");
    }

    pub fn flush() {}
}
