//! Check write permission on the reserved file without requesting a writer handle.

use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::core::BOOL;
use windows::Win32::Foundation::{
    LocalFree, ERROR_ACCESS_DENIED, ERROR_NO_TOKEN, ERROR_SUCCESS, HANDLE, HLOCAL,
};
use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
use windows::Win32::Security::{
    AccessCheck, DuplicateToken, SecurityIdentification, DACL_SECURITY_INFORMATION,
    GENERIC_MAPPING, GROUP_SECURITY_INFORMATION, LABEL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PRIVILEGE_SET, PSECURITY_DESCRIPTOR, TOKEN_DUPLICATE, TOKEN_QUERY,
};
use windows::Win32::Storage::FileSystem::{
    GetVolumeInformationByHandleW, FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE,
};
use windows::Win32::System::SystemServices::{FILE_PERSISTENT_ACLS, FILE_READ_ONLY_VOLUME};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken,
};

struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

fn permission_check_error(error: windows::core::Error) -> io::Error {
    if error.code() == ERROR_ACCESS_DENIED.to_hresult() {
        io::Error::from_raw_os_error(ERROR_ACCESS_DENIED.0 as i32)
    } else {
        io::Error::other(error)
    }
}

impl Drop for SecurityDescriptor {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // GetSecurityInfo allocated this descriptor with the local allocator.
        unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
    }
}

#[allow(unsafe_code)]
fn security_descriptor(file: HANDLE) -> io::Result<SecurityDescriptor> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // The file stays open and the descriptor output is valid for this call.
    let result = unsafe {
        GetSecurityInfo(
            file,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION
                | GROUP_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | LABEL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    };
    if result != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(result.0 as i32));
    }
    Ok(SecurityDescriptor(descriptor))
}

#[allow(unsafe_code)]
fn effective_token() -> io::Result<OwnedHandle> {
    let mut token = HANDLE::default();
    // The returned token handles are owned allocations. The current thread and
    // process handles are pseudo-handles and need no close.
    unsafe {
        match OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token) {
            Ok(()) => return Ok(OwnedHandle::from_raw_handle(token.0)),
            Err(error) if error.code() == ERROR_NO_TOKEN.to_hresult() => {}
            Err(error) => return Err(permission_check_error(error)),
        }
        OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE, &mut token)
            .map_err(permission_check_error)?;
        let process_token = OwnedHandle::from_raw_handle(token.0);
        DuplicateToken(
            HANDLE(process_token.as_raw_handle()),
            SecurityIdentification,
            &mut token,
        )
        .map_err(permission_check_error)?;
        Ok(OwnedHandle::from_raw_handle(token.0))
    }
}

#[allow(unsafe_code)]
pub(super) fn check_write_permission(file: &File) -> io::Result<()> {
    let file = HANDLE(file.as_raw_handle());
    let mut filesystem_flags = 0;
    // Only the filesystem flags are requested. The caller owns the live file.
    unsafe {
        GetVolumeInformationByHandleW(file, None, None, None, Some(&mut filesystem_flags), None)
    }
    .map_err(permission_check_error)?;
    if filesystem_flags & FILE_READ_ONLY_VOLUME != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "The ADF is on a read-only volume",
        ));
    }
    if filesystem_flags & FILE_PERSISTENT_ACLS == 0 {
        return Ok(());
    }

    let descriptor = security_descriptor(file)?;
    let token = effective_token()?;
    let mapping = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ.0,
        GenericWrite: FILE_GENERIC_WRITE.0,
        GenericExecute: FILE_GENERIC_EXECUTE.0,
        GenericAll: FILE_ALL_ACCESS.0,
    };
    let mut privileges = PRIVILEGE_SET::default();
    let mut privilege_size = std::mem::size_of::<PRIVILEGE_SET>() as u32;
    let mut granted_access = 0;
    let mut allowed = BOOL(0);
    // The descriptor and token remain live. Each output points to storage of
    // the documented type and the privilege buffer's size is supplied in bytes.
    unsafe {
        AccessCheck(
            descriptor.0,
            HANDLE(token.as_raw_handle()),
            FILE_GENERIC_WRITE.0,
            &mapping,
            Some(&mut privileges),
            &mut privilege_size,
            &mut granted_access,
            &mut allowed,
        )
    }
    .map_err(permission_check_error)?;
    if !allowed.as_bool() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "The ADF file permissions do not allow writing",
        ));
    }
    Ok(())
}
