//! Local clock shared by the dev tools and reader adapters.

#[cfg(unix)]
pub fn clock() -> Option<(u8, u8, u8)> {
    let mut result = std::mem::MaybeUninit::uninit();
    // SAFETY: time accepts a null output. localtime_r initializes the supplied
    // tm on success and does not retain either pointer.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        if now == -1 || libc::localtime_r(&now, result.as_mut_ptr()).is_null() {
            return None;
        }
        let tm = result.assume_init();
        Some((tm.tm_hour as u8, tm.tm_min as u8, tm.tm_sec as u8))
    }
}
#[cfg(not(unix))]
pub fn clock() -> Option<(u8, u8, u8)> {
    None
}
