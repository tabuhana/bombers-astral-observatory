/// On Windows, what `cup` starts would also hold on to where `cup` prints, and a
/// program waiting for the end of that would wait for as long as `cup` is on.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn nothing() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};

    for ours in [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ] {
        // SAFETY: it only changes a flag, and says no to a handle that isn't one.
        unsafe { SetHandleInformation(ours, HANDLE_FLAG_INHERIT, 0) };
    }
}

#[cfg(unix)]
pub fn nothing() {}
