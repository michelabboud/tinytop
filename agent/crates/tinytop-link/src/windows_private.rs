//! Owner-only credential files, including at creation in a shared directory.
//!
//! Uses documented Win32 APIs directly to avoid a new client dependency. The
//! protected DACL grants full access only to the object's owner (OWNER RIGHTS).
//! Administrators can still take ownership, as they can with a Unix root account.
//! Sources: Microsoft Learn, CreateFileW, SetSecurityInfo, SID Strings and
//! ConvertStringSecurityDescriptorToSecurityDescriptorW (checked 2026-12-26).

use std::{
    ffi::c_void,
    fs::File,
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    ptr::null_mut,
};

type Handle = *mut c_void;
const PRIVATE_DACL: &str = "D:P(A;;FA;;;OW)";
const SDDL_REVISION: u32 = 1;
const FILE_OBJECT: i32 = 1;
const DACL_SECURITY_INFORMATION: u32 = 4;
const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
const GENERIC_READ_WRITE: u32 = 0xc000_0000;
const READ_CONTROL_WRITE_DAC: u32 = 0x0006_0000;
const SHARE_READ_WRITE_DELETE: u32 = 7;
const CREATE_NEW: u32 = 1;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[repr(C)]
struct SecurityAttributes {
    length: u32,
    descriptor: Handle,
    inherit_handle: i32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        attributes: *const SecurityAttributes,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn LocalFree(memory: Handle) -> Handle;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        revision: u32,
        descriptor: *mut Handle,
        size: *mut u32,
    ) -> i32;
    fn GetSecurityDescriptorDacl(
        descriptor: Handle,
        present: *mut i32,
        dacl: *mut Handle,
        defaulted: *mut i32,
    ) -> i32;
    fn SetSecurityInfo(
        object: Handle,
        kind: i32,
        information: u32,
        owner: Handle,
        group: Handle,
        dacl: Handle,
        sacl: Handle,
    ) -> u32;
    fn GetSecurityInfo(
        object: Handle,
        kind: i32,
        information: u32,
        owner: *mut Handle,
        group: *mut Handle,
        dacl: *mut Handle,
        sacl: *mut Handle,
        descriptor: *mut Handle,
    ) -> u32;
    fn ConvertSecurityDescriptorToStringSecurityDescriptorW(
        descriptor: Handle,
        revision: u32,
        information: u32,
        text: *mut *mut u16,
        length: *mut u32,
    ) -> i32;
}

/// A successful LocalAlloc-family result, freed exactly once.
struct Local(Handle);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: every Local is constructed only from a successful Win32 API
        // whose documentation transfers a LocalFree allocation to the caller.
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn descriptor() -> io::Result<Local> {
    let text: Vec<u16> = PRIVATE_DACL.encode_utf16().chain(Some(0)).collect();
    let mut descriptor = null_mut();
    // SAFETY: input is terminated, outputs are writable, and the allocation is
    // wrapped immediately on success. All pointers live through the call.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(Local(descriptor))
}

fn dacl_text(file: &File) -> io::Result<String> {
    let mut descriptor = null_mut();
    // SAFETY: the file handle remains open; optional outputs are null, and the
    // descriptor output is writable and becomes an owned Local allocation.
    let result = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    let descriptor = Local(descriptor);
    let mut text = null_mut();
    let mut length = 0;
    // SAFETY: descriptor is a live Win32 security descriptor; both output
    // pointers are writable, and text is wrapped before reading its length.
    if unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor.0,
            SDDL_REVISION,
            DACL_SECURITY_INFORMATION,
            &mut text,
            &mut length,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let allocation = Local(text.cast());
    let length = usize::try_from(length).map_err(io::Error::other)?;
    // SAFETY: the API returns length UTF-16 units, including the terminator, in
    // the allocation above. Drop removes it only after the slice is decoded.
    let units = unsafe { std::slice::from_raw_parts(allocation.0.cast::<u16>(), length) };
    let units = units.strip_suffix(&[0]).unwrap_or(units);
    String::from_utf16(units).map_err(io::Error::other)
}

fn open(path: &Path, disposition: u32) -> io::Result<File> {
    let path: Vec<u16> = path.as_os_str().encode_wide().collect();
    if path.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "credential path contains NUL",
        ));
    }
    let path: Vec<u16> = path.into_iter().chain(Some(0)).collect();
    let descriptor = descriptor()?;
    let attributes = SecurityAttributes {
        length: u32::try_from(std::mem::size_of::<SecurityAttributes>())
            .map_err(io::Error::other)?,
        descriptor: descriptor.0,
        inherit_handle: 0,
    };
    // SAFETY: the path is terminated, attributes have the Win32 C layout, the
    // descriptor lives through creation, and the resulting handle is owned once.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ_WRITE | READ_CONTROL_WRITE_DAC,
            SHARE_READ_WRITE_DELETE,
            &attributes,
            disposition,
            FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if handle == -1_isize as Handle {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateFileW succeeded and transferred this unique owned handle.
    let file = unsafe { File::from_raw_handle(handle) };
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "credential is not a regular file",
        ));
    }
    let (mut present, mut defaulted, mut dacl) = (0, 0, null_mut());
    // SAFETY: all outputs are writable and the descriptor outlives its borrowed
    // DACL pointer, including the SetSecurityInfo call below.
    if unsafe { GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    if present == 0 || dacl.is_null() {
        return Err(io::Error::other("owner-only access list was not created"));
    }
    // SAFETY: this is the same open regular file, its handle grants WRITE_DAC,
    // and dacl points into the live descriptor. Owner and group are unchanged.
    let result = unsafe {
        SetSecurityInfo(
            file.as_raw_handle(),
            FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            dacl,
            null_mut(),
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    // FAT and other filesystems can ignore the descriptor at creation. Verify
    // the actual protected ACL before any credential bytes are read or written.
    if dacl_text(&file)? != PRIVATE_DACL {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the filesystem cannot enforce owner-only credential access",
        ));
    }
    Ok(file)
}

pub fn create(path: &Path) -> io::Result<File> {
    open(path, CREATE_NEW)
}
pub fn read(path: &Path) -> io::Result<File> {
    open(path, OPEN_EXISTING)
}
pub(crate) fn lock(path: &Path) -> io::Result<File> {
    open(path, OPEN_ALWAYS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn created_and_existing_files_have_a_protected_owner_only_acl() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("credential");
        let mut created = create(&path).expect("private creation");
        assert_eq!(dacl_text(&created).expect("ACL"), PRIVATE_DACL);
        created.write_all(b"secret").expect("write");
        drop(created);
        let mut opened = read(&path).expect("protected existing file");
        let mut value = String::new();
        opened.read_to_string(&mut value).expect("read");
        assert_eq!(value, "secret");
        assert_eq!(dacl_text(&opened).expect("ACL"), PRIVATE_DACL);
        assert_eq!(
            create(&path).expect_err("never replaces").kind(),
            io::ErrorKind::AlreadyExists
        );
        drop(opened);
        let inherited = folder.path().join("old-credential");
        std::fs::write(&inherited, "kept-secret").expect("legacy file");
        let mut tightened = read(&inherited).expect("tighten an inherited ACL");
        assert_eq!(dacl_text(&tightened).expect("tightened ACL"), PRIVATE_DACL);
        let mut value = String::new();
        tightened
            .read_to_string(&mut value)
            .expect("unchanged contents");
        assert_eq!(value, "kept-secret");
    }
}
