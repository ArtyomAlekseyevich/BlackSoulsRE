//! Records crashes in native code, such as a graphics driver, on Windows.
//!
//! These end the process without a Rust panic, so the panic hook never sees
//! them and the window just closes. `log_to` adds a few lines to the crash
//! log first: what went wrong and in which library.

use std::path::Path;

/// From now on, a native crash is written to `path` before the process
/// ends. Does nothing except on Windows.
pub fn log_to(path: &Path) {
    #[cfg(windows)]
    imp::install(path);
    #[cfg(not(windows))]
    let _ = path;
}

#[cfg(windows)]
mod imp {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };

    static LOG: OnceLock<PathBuf> = OnceLock::new();
    static SEEN: AtomicBool = AtomicBool::new(false);
    /// Carry on to Windows's own handling, which ends the process.
    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

    pub fn install(path: &Path) {
        let _ = LOG.set(path.to_path_buf());
        // SAFETY: `on_crash` has the signature Windows asks for and lives
        // as long as the process.
        unsafe { SetUnhandledExceptionFilter(Some(on_crash)) };
    }

    unsafe extern "system" fn on_crash(info: *const EXCEPTION_POINTERS) -> i32 {
        // A second crash, in here or on another thread, is left alone.
        if SEEN.swap(true, Ordering::SeqCst) || info.is_null() || (*info).ExceptionRecord.is_null() {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let record = &*(*info).ExceptionRecord;
        let code = record.ExceptionCode as u32;
        let (module, base) = module_at(record.ExceptionAddress);
        let offset = (record.ExceptionAddress as usize).wrapping_sub(base);
        let text = format!(
            "[{}] native crash:\n{} (0x{code:08X}) in {module} + 0x{offset:X}\n\n",
            crate::time::now_timestamp(),
            name(code)
        );
        if let Some(path) = LOG.get() {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = f.write_all(text.as_bytes());
            }
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    /// The library holding `address`, and where it is loaded.
    unsafe fn module_at(address: *const core::ffi::c_void) -> (String, usize) {
        let mut module = std::ptr::null_mut();
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(flags, address as *const u16, &mut module) == 0 {
            return ("unknown code".into(), 0);
        }
        let mut name = [0u16; 512];
        let len = GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize;
        (String::from_utf16_lossy(&name[..len.min(name.len())]), module as usize)
    }

    fn name(code: u32) -> &'static str {
        match code {
            0xC0000005 => "access violation",
            0xC000001D => "illegal instruction",
            0xC0000094 => "division by zero",
            0xC00000FD => "stack overflow",
            0xC0000409 => "stack buffer overrun",
            _ => "exception",
        }
    }
}
