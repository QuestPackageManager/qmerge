//! Messages in logcat, or on the terminal in tests.

fn write(priority: i32, message: &str) {
    #[cfg(target_os = "android")]
    {
        use std::ffi::{CString, c_char, c_int};
        #[link(name = "log")]
        unsafe extern "C" {
            fn __android_log_write(p: c_int, tag: *const c_char, text: *const c_char) -> c_int;
        }
        // logcat cuts messages, but not lines
        for line in message.lines() {
            let line = CString::new(line.replace('\0', "\\0")).unwrap_or_default();
            unsafe { __android_log_write(priority, c"QMerge".as_ptr(), line.as_ptr()) };
        }
    }
    #[cfg(not(target_os = "android"))]
    eprintln!("QMerge ({priority}): {message}");
}

pub fn info(message: &str) {
    write(4, message);
}

pub fn error(message: &str) {
    write(6, message);
}
