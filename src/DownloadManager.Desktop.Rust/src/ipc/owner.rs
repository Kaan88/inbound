use std::{io, os::windows::io::AsRawHandle, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, LocalFree},
    Security::{
        Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT},
        *,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

// GetTokenInformation returns a header containing a pointer into this same buffer.
// Allocate pointer-aligned storage and keep both buffers alive through EqualSid.
unsafe fn info(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<usize>> {
    let mut n = 0;
    unsafe { GetTokenInformation(token, class, null_mut(), 0, &mut n) };
    if n < size_of::<usize>() as u32 {
        return Err(io::Error::last_os_error());
    }
    let mut words = vec![0usize; (n as usize).div_ceil(size_of::<usize>())];
    if unsafe { GetTokenInformation(token, class, words.as_mut_ptr().cast(), n, &mut n) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(words)
}

pub(super) fn verify(pipe: &impl AsRawHandle) -> io::Result<()> {
    let mut owner = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: the connected pipe stays open for the call. Windows allocates
    // descriptor, which owns the returned SID until LocalFree below.
    unsafe {
        let status = GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        );
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let mut token = null_mut();
        let result = if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            Err(io::Error::last_os_error())
        } else {
            let allowed = (|| {
                let user = info(token, TokenUser)?;
                let default = info(token, TokenOwner)?;
                let user = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
                let default = (*default.as_ptr().cast::<TOKEN_OWNER>()).Owner;
                if !owner.is_null() && (EqualSid(owner, user) != 0 || EqualSid(owner, default) != 0)
                {
                    Ok(())
                } else {
                    Err(io::ErrorKind::PermissionDenied.into())
                }
            })();
            CloseHandle(token);
            allowed
        };
        LocalFree(descriptor);
        result
    }
}
