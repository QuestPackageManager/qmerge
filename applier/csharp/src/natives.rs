use il2cpp_types::MethodInfo;
use merge_loader::Native;
use tracing::error;

/// What QMergeCore.dll expects to be written in Rust. The methods of a feature
/// that is off stay without a body, and calling them fails.
pub fn natives() -> Vec<Native> {
    vec![
        #[cfg(feature = "hooking")]
        (
            ("QMerge.Hooking", "HookManager", "CreateHookNative"),
            create_hook as _,
        ),
        #[cfg(feature = "logging")]
        (
            ("QMerge.Logging", "Logger", "LogMessageNative"),
            logging::log_message as _,
        ),
        (("QMerge", "Diagnostics", "Crash"), crash as _),
    ]
}

#[cfg(feature = "hooking")]
unsafe extern "C" fn create_hook(
    original_obj: *const il2cpp_types::Il2CppReflectionMethod,
    prefix_obj: *const il2cpp_types::Il2CppReflectionMethod,
    postfix_obj: *const il2cpp_types::Il2CppReflectionMethod,
    _: *const MethodInfo,
) {
    unsafe { merge_hook::create_hook(original_obj, prefix_obj, postfix_obj).unwrap() }
}

unsafe extern "C" fn crash(_: *const MethodInfo) {
    unsafe {
        error!("forcing intentional crash");
        std::ptr::null_mut::<i32>().write(727);
    }
}

#[cfg(feature = "logging")]
mod logging {
    use il2cpp_types::{Il2CppString, MethodInfo};
    use ndk_sys::{__android_log_buf_write, log_id_LOG_ID_MAIN};
    use std::ffi::CString;

    unsafe fn read_string(str_obj: *const Il2CppString) -> String {
        unsafe {
            let str_obj = &*str_obj;
            let utf16_chars = str_obj.chars.as_slice(str_obj.length as usize);
            String::from_utf16_lossy(utf16_chars)
        }
    }

    pub unsafe extern "C" fn log_message(
        priority: i32,
        tag: *const Il2CppString,
        message: *const Il2CppString,
        _: *const MethodInfo,
    ) {
        unsafe {
            let tag = CString::new(read_string(tag)).unwrap();
            let message = CString::new(read_string(message)).unwrap();
            __android_log_buf_write(
                log_id_LOG_ID_MAIN as i32,
                priority,
                tag.as_ptr(),
                message.as_ptr(),
            );
        }
    }
}
