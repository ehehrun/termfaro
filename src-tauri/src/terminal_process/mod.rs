#[cfg(any(target_os = "macos", target_os = "linux"))]
mod unix;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) use unix::terminate;
#[cfg(target_os = "windows")]
pub(crate) use windows::terminate;
