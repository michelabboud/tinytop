//! Owner-only credential files, including at creation in a shared directory.
//!
//! Uses documented Win32 APIs directly to avoid a new client dependency. The
//! protected DACL grants full access only to the object's owner (OWNER RIGHTS).
//! Administrators can still take ownership, as they can with a Unix root account.
//! Sources: Microsoft Learn, CreateFileW, SetSecurityInfo, GetSecurityInfo,
//! SECURITY_DESCRIPTOR_CONTROL, ACCESS_ALLOWED_ACE and SID Strings.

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
const SE_DACL_PROTECTED: u16 = 0x1000;
const ACL_SIZE_INFORMATION_CLASS: i32 = 2;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const FILE_ALL_ACCESS: u32 = 0x001f_01ff;
// Binary SID S-1-3-4 (OWNER RIGHTS), with one subauthority.
const OWNER_RIGHTS_SID: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 3, 4, 0, 0, 0];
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

#[repr(C)]
#[derive(Default)]
struct AclSizeInformation {
    ace_count: u32,
    bytes_in_use: u32,
    bytes_free: u32,
}

#[repr(C)]
struct AceHeader {
    kind: u8,
    flags: u8,
    size: u16,
}

// ACCESS_ALLOWED_ACE with its variable-length SID specialized to OWNER RIGHTS.
#[repr(C)]
struct OwnerRightsAce {
    header: AceHeader,
    mask: u32,
    sid: [u8; OWNER_RIGHTS_SID.len()],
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
    fn GetSecurityDescriptorControl(
        descriptor: Handle,
        control: *mut u16,
        revision: *mut u32,
    ) -> i32;
    fn IsValidAcl(dacl: Handle) -> i32;
    fn GetAclInformation(dacl: Handle, information: Handle, length: u32, class: i32) -> i32;
    fn GetAce(dacl: Handle, index: u32, ace: *mut Handle) -> i32;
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

impl Local {
    fn dacl(&self) -> io::Result<Handle> {
        let (mut present, mut defaulted, mut dacl) = (0, 0, null_mut());
        // SAFETY: all outputs are writable and self owns the live descriptor.
        if unsafe { GetSecurityDescriptorDacl(self.0, &mut present, &mut dacl, &mut defaulted) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(if present != 0 { dacl } else { null_mut() })
    }
}

fn descriptor(text: &str) -> io::Result<Local> {
    let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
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

fn has_private_dacl(file: &File) -> io::Result<bool> {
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
    is_private_descriptor(&Local(descriptor))
}

fn is_private_descriptor(descriptor: &Local) -> io::Result<bool> {
    let (mut control, mut revision) = (0, 0);
    // SAFETY: the descriptor is live and both outputs are writable.
    if unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Other descriptor bits (such as auto-inheritance metadata) can vary.
    if control & SE_DACL_PROTECTED == 0 {
        return Ok(false);
    }
    let dacl = descriptor.dacl()?;
    // SAFETY: a non-null DACL is borrowed from the live descriptor.
    if dacl.is_null() || unsafe { IsValidAcl(dacl) } == 0 {
        return Ok(false);
    }

    let mut information = AclSizeInformation::default();
    // SAFETY: the DACL is valid and the output type and size match the class.
    if unsafe {
        GetAclInformation(
            dacl,
            (&mut information as *mut AclSizeInformation).cast(),
            size_of::<AclSizeInformation>() as u32,
            ACL_SIZE_INFORMATION_CLASS,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if information.ace_count != 1 {
        return Ok(false);
    }

    let mut ace = null_mut();
    // SAFETY: index zero is the only ACE in the valid DACL, and ace is writable.
    if unsafe { GetAce(dacl, 0, &mut ace) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetAce returned an aligned ACE in the live DACL. Every ACE has
    // this header. Check its type and size before reading the rest.
    let header = unsafe { &*ace.cast::<AceHeader>() };
    if header.kind != ACCESS_ALLOWED_ACE_TYPE
        || header.flags != 0
        || usize::from(header.size) != size_of::<OwnerRightsAce>()
    {
        return Ok(false);
    }
    // SAFETY: the validated allow ACE has the exact size of this structure,
    // including the full one-subauthority SID.
    let ace = unsafe { &*ace.cast::<OwnerRightsAce>() };
    Ok(ace.mask == FILE_ALL_ACCESS && ace.sid == OWNER_RIGHTS_SID)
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
    let descriptor = descriptor(PRIVATE_DACL)?;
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
    let dacl = descriptor.dacl()?;
    if dacl.is_null() {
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
    if !has_private_dacl(&file)? {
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
    fn accepts_an_equivalent_descriptor_with_auto_inheritance_metadata() {
        let descriptor = descriptor("D:PAI(A;;0x001f01ff;;;S-1-3-4)").expect("descriptor");
        assert!(is_private_descriptor(&descriptor).expect("validate DACL"));
    }

    #[test]
    fn refuses_descriptors_without_exact_owner_only_access() {
        for text in [
            "O:SY",                        // No DACL.
            "D:PNO_ACCESS_CONTROL",        // Protected null DACL.
            "D:P",                         // Empty DACL.
            "D:(A;;FA;;;OW)",              // Unprotected DACL.
            "D:P(A;ID;FA;;;OW)",           // Inherited ACE.
            "D:P(A;OIIO;FA;;;OW)",         // Inherit-only ACE.
            "D:P(D;;FA;;;OW)",             // Deny ACE.
            "D:P(A;;FR;;;OW)",             // Partial access.
            "D:P(A;;0x011f01ff;;;OW)",     // Extra access bit.
            "D:P(A;;FA;;;WD)",             // Wrong SID.
            "D:P(A;;FA;;;OW)(A;;FR;;;WD)", // Extra ACE.
        ] {
            let descriptor = descriptor(text).unwrap_or_else(|err| panic!("parse {text}: {err}"));
            assert!(
                !is_private_descriptor(&descriptor).expect("validate DACL"),
                "accepted {text}"
            );
        }
    }

    #[test]
    fn created_and_existing_files_have_a_protected_owner_only_acl() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("credential");
        let mut created = create(&path).expect("private creation");
        assert!(has_private_dacl(&created).expect("ACL"));
        created.write_all(b"secret").expect("write");
        drop(created);
        let mut opened = read(&path).expect("protected existing file");
        let mut value = String::new();
        opened.read_to_string(&mut value).expect("read");
        assert_eq!(value, "secret");
        assert!(has_private_dacl(&opened).expect("ACL"));
        assert_eq!(
            create(&path).expect_err("never replaces").kind(),
            io::ErrorKind::AlreadyExists
        );
        drop(opened);
        let inherited = folder.path().join("old-credential");
        std::fs::write(&inherited, "kept-secret").expect("legacy file");
        let mut tightened = read(&inherited).expect("tighten an inherited ACL");
        assert!(has_private_dacl(&tightened).expect("tightened ACL"));
        let mut value = String::new();
        tightened
            .read_to_string(&mut value)
            .expect("unchanged contents");
        assert_eq!(value, "kept-secret");
    }
}
