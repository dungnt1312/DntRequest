//! Named mutexes of Windows, in the two ways the app uses them between its processes: taking turns (`ProcessTurn`), and
//! being there (`Presence`: the name exists as long as its owner lives, however that ends).

use anyhow::{Context, Result};
use std::time::Duration;

/// Held until it is dropped, by the thread that waited for it.
pub struct ProcessTurn {
    _owned: imp::Owned,
}

impl ProcessTurn {
    pub fn wait(name: &str, longest: Duration) -> Result<Self> {
        let _owned = imp::Owned::wait(name, longest)?.with_context(|| format!("another process has held it for {} seconds", longest.as_secs()))?;
        Ok(Self { _owned })
    }
}

pub struct Presence {
    _handle: imp::Handle,
}

impl Presence {
    /// The only one of this name in the Windows session. `None`: somebody else is there.
    pub fn take(name: &str) -> Result<Option<Self>> {
        Ok(imp::create_new(name)?.map(|_handle| Self { _handle }))
    }

    /// Beside others of the same name.
    pub fn join(name: &str) -> Result<Self> {
        Ok(Self { _handle: imp::create(name)? })
    }
}

pub fn exists(name: &str) -> bool {
    imp::exists(name)
}

#[cfg(windows)]
mod imp {
    use anyhow::{Context, Result};
    use std::ffi::c_void;
    use std::marker::PhantomData;
    use std::time::Duration;

    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_ALREADY_EXISTS: i32 = 183;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_ABANDONED: u32 = 0x80;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(attributes: *const c_void, owned: i32, name: *const u16) -> *mut c_void;
        fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
        fn ReleaseMutex(handle: *mut c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    pub struct Handle(*mut c_void);

    // SAFETY: a handle belongs to the process; only owning a mutex belongs to a thread (`Owned`, which is not `Send`).
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: open since `create_with`, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub struct Owned(Handle, PhantomData<*const ()>);

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: this thread owns the mutex, since `Owned` cannot leave it.
            unsafe { ReleaseMutex(self.0.0) };
        }
    }

    fn wide(name: &str) -> Vec<u16> {
        name.encode_utf16().chain([0]).collect()
    }

    /// The handle, and whether the mutex was there before. No handle: it is there and belongs to a process with more rights.
    fn create_with(name: &str) -> Result<(Option<Handle>, bool)> {
        let name = wide(name);
        // SAFETY: the name ends with a zero and lives through the call.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        let error = std::io::Error::last_os_error();
        match (handle.is_null(), error.raw_os_error()) {
            (false, code) => Ok((Some(Handle(handle)), code == Some(ERROR_ALREADY_EXISTS))),
            (true, Some(ERROR_ACCESS_DENIED)) => Ok((None, true)),
            (true, _) => Err(error).context("couldn't create a lock"),
        }
    }

    pub fn create(name: &str) -> Result<Handle> {
        create_with(name)?.0.context("the lock belongs to a program with more rights")
    }

    pub fn create_new(name: &str) -> Result<Option<Handle>> {
        Ok(match create_with(name)? {
            (handle, false) => handle,
            _ => None,
        })
    }

    pub fn exists(name: &str) -> bool {
        let name = wide(name);
        // SAFETY: as in `create_with`; the handle is closed by `Handle`.
        let handle = unsafe { OpenMutexW(SYNCHRONIZE, 0, name.as_ptr()) };
        if handle.is_null() {
            return std::io::Error::last_os_error().raw_os_error() != Some(ERROR_FILE_NOT_FOUND);
        }
        drop(Handle(handle));
        true
    }

    impl Owned {
        pub fn wait(name: &str, longest: Duration) -> Result<Option<Self>> {
            let handle = create(name)?;
            // SAFETY: the handle is open.
            let answer = unsafe { WaitForSingleObject(handle.0, u32::try_from(longest.as_millis()).unwrap_or(u32::MAX - 1)) };
            // Abandoned: the owner died. What it wrote was written in one step, so nothing is half done.
            Ok(matches!(answer, WAIT_OBJECT_0 | WAIT_ABANDONED).then(|| Self(handle, PhantomData)))
        }
    }
}

/// The app ships for Windows only; elsewhere nothing keeps two processes apart.
#[cfg(not(windows))]
mod imp {
    use anyhow::Result;

    pub struct Handle;
    pub struct Owned;

    pub fn create(_: &str) -> Result<Handle> {
        Ok(Handle)
    }

    pub fn create_new(_: &str) -> Result<Option<Handle>> {
        Ok(Some(Handle))
    }

    pub fn exists(_: &str) -> bool {
        false
    }

    impl Owned {
        pub fn wait(_: &str, _: std::time::Duration) -> Result<Option<Self>> {
            Ok(Some(Self))
        }
    }
}
