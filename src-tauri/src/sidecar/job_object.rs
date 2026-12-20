use crate::error::AppError;

/// Cross-platform guard ensuring every spawned sidecar child process
/// (`llama-server.exe`, `piper.exe`, etc.) is terminated immediately by the OS
/// if FYBY exits, crashes, or is force-killed.
///
/// On Windows, this creates a Win32 Job Object configured with
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. When the parent process dies, the kernel
/// closes the job handle and terminates all attached child processes, immediately
/// freeing GPU VRAM.
pub struct JobGuard {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
    #[cfg(not(windows))]
    _marker: (),
}

// SAFETY: Win32 kernel HANDLEs for Job Objects are process-wide and safe to send/share
// across threads when protected by synchronization or read-only assignment.
unsafe impl Send for JobGuard {}
unsafe impl Sync for JobGuard {}

impl JobGuard {
    #[cfg(windows)]
    pub fn new() -> Result<Self, AppError> {
        use std::ffi::c_void;
        use std::mem::size_of;
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        unsafe {
            let handle = CreateJobObjectW(None, None).map_err(|e| {
                AppError::SidecarStartFailed(format!("CreateJobObjectW failed: {e}"))
            })?;

            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .map_err(|e| {
                let _ = windows::Win32::Foundation::CloseHandle(handle);
                AppError::SidecarStartFailed(format!("SetInformationJobObject failed: {e}"))
            })?;

            Ok(Self { handle })
        }
    }

    #[cfg(not(windows))]
    pub fn new() -> Result<Self, AppError> {
        Ok(Self { _marker: () })
    }

    /// Attaches a spawned `tokio::process::Child` to this Job Object.
    #[cfg(windows)]
    pub fn assign_child(&self, child: &tokio::process::Child) -> Result<(), AppError> {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;

        let raw = child.raw_handle().ok_or_else(|| {
            AppError::SidecarStartFailed("Child process exited before Job Object assignment".into())
        })?;
        unsafe {
            AssignProcessToJobObject(self.handle, HANDLE(raw)).map_err(|e| {
                AppError::SidecarStartFailed(format!("AssignProcessToJobObject failed: {e}"))
            })?;
        }
        Ok(())
    }

    #[cfg(not(windows))]
    pub fn assign_child(&self, _child: &tokio::process::Child) -> Result<(), AppError> {
        // On Unix, `kill_on_drop(true)` on `tokio::process::Command` enforces child cleanup.
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for JobGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

/// Applies Windows `CREATE_NO_WINDOW` flag so background sidecars never open a console window.
pub fn configure_hidden_command(cmd: &mut tokio::process::Command) {
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}
