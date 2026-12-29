//! Owner-only credential files and PackWatch health paths, private at creation.
//!
//! Uses documented Win32 APIs directly to avoid a new client dependency. The
//! protected DACL grants full access only to the object's owner (OWNER RIGHTS).
//! Administrators can still take ownership, as they can with a Unix root account.
//! Sources: Microsoft Learn, CreateFileW, SetSecurityInfo, GetSecurityInfo,
//! SECURITY_DESCRIPTOR_CONTROL, ACCESS_ALLOWED_ACE and SID Strings.
//! Directory creation and inheritance follow:
//! <https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createdirectoryw>
//! <https://learn.microsoft.com/en-us/windows/win32/secauthz/ace-inheritance-rules>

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
// SQLite creates its own journal, WAL and shared-memory files. Their access
// must already be private at creation, before any post-open check can run.
const PRIVATE_DIRECTORY_DACL: &str = "D:P(A;OICI;FA;;;OW)";
const SDDL_REVISION: u32 = 1;
const FILE_OBJECT: i32 = 1;
const DACL_SECURITY_INFORMATION: u32 = 4;
const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
const SE_DACL_PROTECTED: u16 = 0x1000;
const ACL_SIZE_INFORMATION_CLASS: i32 = 2;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const OBJECT_CONTAINER_INHERIT_ACE: u8 = 0x03;
const INHERITED_ACE: u8 = 0x10;
const FILE_ALL_ACCESS: u32 = 0x001f_01ff;
// Binary SID S-1-3-4 (OWNER RIGHTS), with one subauthority.
const OWNER_RIGHTS_SID: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 3, 4, 0, 0, 0];
const GENERIC_READ_WRITE: u32 = 0xc000_0000;
const READ_CONTROL_WRITE_DAC: u32 = 0x0006_0000;
const SHARE_READ_WRITE_DELETE: u32 = 7;
const CREATE_NEW: u32 = 1;
const OPEN_EXISTING: u32 = 3;
#[cfg(feature = "client")]
const OPEN_ALWAYS: u32 = 4;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const READ_CONTROL_FILE_ATTRIBUTES: u32 = 0x0002_0080;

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
    fn CreateDirectoryW(path: *const u16, attributes: *const SecurityAttributes) -> i32;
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

fn file_descriptor(file: &File) -> io::Result<Local> {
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
    Ok(Local(descriptor))
}

#[derive(Clone, Copy)]
enum DaclPolicy {
    Credential,
    Directory,
    HealthFile,
}

fn has_private_dacl(file: &File) -> io::Result<bool> {
    is_private_descriptor(&file_descriptor(file)?)
}

fn is_private_descriptor(descriptor: &Local) -> io::Result<bool> {
    matches_private_descriptor(descriptor, DaclPolicy::Credential)
}

fn matches_private_descriptor(descriptor: &Local, policy: DaclPolicy) -> io::Result<bool> {
    let (mut control, mut revision) = (0, 0);
    // SAFETY: the descriptor is live and both outputs are writable.
    if unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Other descriptor bits (such as auto-inheritance metadata) can vary.
    let protected = control & SE_DACL_PROTECTED != 0;
    if !protected && !matches!(policy, DaclPolicy::HealthFile) {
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
    let expected_flags = match policy {
        DaclPolicy::Directory => OBJECT_CONTAINER_INHERIT_ACE,
        DaclPolicy::HealthFile if !protected => INHERITED_ACE,
        DaclPolicy::Credential | DaclPolicy::HealthFile => 0,
    };
    if header.kind != ACCESS_ALLOWED_ACE_TYPE
        || header.flags != expected_flags
        || usize::from(header.size) != size_of::<OwnerRightsAce>()
    {
        return Ok(false);
    }
    // SAFETY: the validated allow ACE has the exact size of this structure,
    // including the full one-subauthority SID.
    let ace = unsafe { &*ace.cast::<OwnerRightsAce>() };
    Ok(ace.mask == FILE_ALL_ACCESS && ace.sid == OWNER_RIGHTS_SID)
}

fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let path: Vec<u16> = path.as_os_str().encode_wide().collect();
    if path.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "private path contains NUL",
        ));
    }
    Ok(path.into_iter().chain(Some(0)).collect())
}

fn inspect(path: &Path, directory: bool) -> io::Result<File> {
    let path = wide_path(path)?;
    // SAFETY: the terminated path lives through the call. The handle requests
    // only inspection rights and opens a reparse point itself, never its target.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            READ_CONTROL_FILE_ATTRIBUTES,
            SHARE_READ_WRITE_DELETE,
            null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            null_mut(),
        )
    };
    if handle == -1_isize as Handle {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateFileW transferred this unique owned handle on success.
    let file = unsafe { File::from_raw_handle(handle) };
    let metadata = file.metadata()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (directory && !metadata.is_dir())
        || (!directory && !metadata.is_file())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "private path must be a real directory or regular file, not a reparse point",
        ));
    }
    Ok(file)
}

fn require_private(file: &File, policy: DaclPolicy) -> io::Result<()> {
    if !matches_private_descriptor(&file_descriptor(file)?, policy)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "PackWatch requires an owner-only access list; existing permissions were preserved",
        ));
    }
    Ok(())
}

/// Verify a protected owner-only directory whose children inherit private access.
/// Existing access lists are inspected, never tightened or otherwise changed.
pub fn verify_directory(path: &Path) -> io::Result<()> {
    fn inspect_components(path: &Path) -> io::Result<File> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            inspect_components(parent)?;
        }
        inspect(path, true)
    }
    require_private(&inspect_components(path)?, DaclPolicy::Directory)
}

/// Verify an owner-only health file without changing its access list or bytes.
/// An inherited file ACL is accepted only beneath a verified private directory.
pub fn verify_file(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    verify_directory(parent)?;
    require_private(&inspect(path, false)?, DaclPolicy::HealthFile)
}

fn create_directory(path: &Path) -> io::Result<()> {
    let path = wide_path(path)?;
    let descriptor = descriptor(PRIVATE_DIRECTORY_DACL)?;
    let attributes = SecurityAttributes {
        length: u32::try_from(size_of::<SecurityAttributes>()).map_err(io::Error::other)?,
        descriptor: descriptor.0,
        inherit_handle: 0,
    };
    // SAFETY: the descriptor and terminated path live through the call, and
    // SECURITY_ATTRIBUTES has the Win32 C layout. Creation never replaces a path.
    if unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn ensure_directory(path: &Path, private: bool) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        // Inspect every existing component, including ancestors of an existing
        // destination; final-component OPEN_REPARSE_POINT alone is insufficient.
        ensure_directory(parent, false)?;
    }
    match inspect(path, true) {
        Ok(file) => {
            if private {
                require_private(&file, DaclPolicy::Directory)?;
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match create_directory(path) {
                Ok(()) => verify_directory(path)?,
                // A racing creator has no authority to change our policy.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let file = inspect(path, true)?;
                    if private {
                        require_private(&file, DaclPolicy::Directory)?;
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Create missing components with private ACLs atomically; preserve existing ACLs.
/// The final directory must already be private if it exists. Existing ancestors
/// need only be real directories, allowing the normal shared profile hierarchy.
pub fn create_directory_all(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty private directory path",
        ));
    }
    wide_path(path)?;
    ensure_directory(path, true)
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
#[cfg(feature = "client")]
pub(crate) fn lock(path: &Path) -> io::Result<File> {
    open(path, OPEN_ALWAYS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn acl_bytes(file: &File) -> Vec<u8> {
        let descriptor = file_descriptor(file).expect("descriptor");
        let dacl = descriptor.dacl().expect("DACL");
        assert!(!dacl.is_null());
        let mut information = AclSizeInformation::default();
        // SAFETY: the live descriptor owns a non-null DACL and the output has
        // the Win32 layout and size required for this information class.
        assert_ne!(
            unsafe {
                GetAclInformation(
                    dacl,
                    (&mut information as *mut AclSizeInformation).cast(),
                    size_of::<AclSizeInformation>() as u32,
                    ACL_SIZE_INFORMATION_CLASS,
                )
            },
            0
        );
        // SAFETY: GetAclInformation reports the bytes in the live DACL. Copy
        // them while the security descriptor allocation is still owned here.
        unsafe { std::slice::from_raw_parts(dacl.cast(), information.bytes_in_use as usize) }
            .to_vec()
    }

    #[test]
    fn health_acl_policy_requires_private_inheritance_without_other_principals() {
        for text in ["D:P(A;;FA;;;OW)", "D:(A;ID;FA;;;OW)"] {
            let descriptor = descriptor(text).expect("descriptor");
            assert!(matches_private_descriptor(&descriptor, DaclPolicy::HealthFile).unwrap());
        }
        let directory = descriptor(PRIVATE_DIRECTORY_DACL).expect("directory descriptor");
        assert!(matches_private_descriptor(&directory, DaclPolicy::Directory).unwrap());
        for text in [
            "D:P(A;;FA;;;OW)",
            "D:P(A;OI;FA;;;OW)",
            "D:P(A;CI;FA;;;OW)",
            "D:(A;OICI;FA;;;OW)",
            "D:P(A;OICIIO;FA;;;OW)",
            "D:P(A;OICI;FA;;;WD)",
            "D:P(A;OICI;FA;;;OW)(A;;FR;;;WD)",
            "D:PNO_ACCESS_CONTROL",
        ] {
            let descriptor = descriptor(text).expect("descriptor");
            assert!(
                !matches_private_descriptor(&descriptor, DaclPolicy::Directory).unwrap(),
                "accepted directory descriptor {text}"
            );
        }
        for text in [
            "D:(A;;FA;;;OW)",
            "D:(A;ID;FA;;;WD)",
            "D:(A;ID;FA;;;OW)(A;;FR;;;WD)",
            "D:(A;IDIO;FA;;;OW)",
            "D:(D;ID;FA;;;OW)",
            "D:(A;ID;FR;;;OW)",
        ] {
            let descriptor = descriptor(text).expect("descriptor");
            assert!(
                !matches_private_descriptor(&descriptor, DaclPolicy::HealthFile).unwrap(),
                "accepted health file descriptor {text}"
            );
        }
    }

    #[test]
    fn health_directory_and_sqlite_style_sidecars_are_private_at_creation() {
        let folder = tempfile::tempdir().expect("folder");
        let parent_acl = acl_bytes(&inspect(folder.path(), true).expect("parent"));
        let directory = folder.path().join("state").join("packwatch");
        create_directory_all(&directory).expect("private directory tree");
        verify_directory(&directory).expect("private directory");
        create(&directory.join("packwatch.sqlite")).expect("private main database");
        verify_file(&directory.join("packwatch.sqlite")).expect("private database");
        for suffix in ["-wal", "-shm", "-journal"] {
            let sidecar = directory.join(format!("packwatch.sqlite{suffix}"));
            // SQLite uses ordinary file creation; this must inherit private
            // access before any application ACL check or repair could run.
            std::fs::write(&sidecar, b"private health evidence").expect("SQLite-style sidecar");
            verify_file(&sidecar).expect("private inherited sidecar");
            assert_eq!(std::fs::read(sidecar).unwrap(), b"private health evidence");
        }
        create_directory_all(&directory).expect("verify existing private directory");
        assert_eq!(
            acl_bytes(&inspect(folder.path(), true).unwrap()),
            parent_acl
        );
        assert!(verify_file(&directory).is_err());
        assert!(verify_directory(&directory.join("packwatch.sqlite")).is_err());
    }

    #[test]
    fn refuses_shared_existing_health_paths_without_changing_their_acls_or_bytes() {
        let folder = tempfile::tempdir().expect("folder");
        let directory = folder.path().join("shared-health");
        let broad = descriptor("D:P(A;OICI;FA;;;WD)").expect("shared descriptor");
        let attributes = SecurityAttributes {
            length: size_of::<SecurityAttributes>() as u32,
            descriptor: broad.0,
            inherit_handle: 0,
        };
        let wide = wide_path(&directory).expect("path");
        // SAFETY: the fixture path and descriptor live through this call and
        // all SECURITY_ATTRIBUTES fields match the native layout.
        assert_ne!(unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) }, 0);
        let file = directory.join("packwatch.sqlite");
        std::fs::write(&file, b"preserved health evidence").unwrap();
        let directory_acl = acl_bytes(&inspect(&directory, true).unwrap());
        let file_acl = acl_bytes(&inspect(&file, false).unwrap());
        assert_eq!(
            create_directory_all(&directory)
                .expect_err("refuse broad directory")
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            verify_file(&file).expect_err("refuse broad file").kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            acl_bytes(&inspect(&directory, true).unwrap()),
            directory_acl
        );
        assert_eq!(acl_bytes(&inspect(&file, false).unwrap()), file_acl);
        assert_eq!(std::fs::read(file).unwrap(), b"preserved health evidence");
    }

    #[test]
    fn rejects_shared_database_and_sidecars_inside_a_private_directory_without_repair() {
        let folder = tempfile::tempdir().expect("folder");
        let directory = folder.path().join("private-health");
        create_directory_all(&directory).expect("private directory");
        let broad = descriptor("D:P(A;;FA;;;WD)").expect("shared file descriptor");
        let attributes = SecurityAttributes {
            length: size_of::<SecurityAttributes>() as u32,
            descriptor: broad.0,
            inherit_handle: 0,
        };
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let path = directory.join(format!("packwatch.sqlite{suffix}"));
            let wide = wide_path(&path).expect("path");
            // SAFETY: this creates only a fresh disposable fixture; the path
            // and descriptor live through the call and the handle is owned once.
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ_WRITE | READ_CONTROL_WRITE_DAC,
                    SHARE_READ_WRITE_DELETE,
                    &attributes,
                    CREATE_NEW,
                    FILE_FLAG_OPEN_REPARSE_POINT,
                    null_mut(),
                )
            };
            assert_ne!(handle, -1_isize as Handle);
            // SAFETY: CreateFileW succeeded and transferred this fixture handle.
            let mut file = unsafe { File::from_raw_handle(handle) };
            file.write_all(b"preserved health evidence").unwrap();
            let before = acl_bytes(&file);
            assert_eq!(
                verify_file(&path).expect_err("refuse broad file").kind(),
                io::ErrorKind::PermissionDenied,
                "accepted shared SQLite file {suffix}"
            );
            assert_eq!(acl_bytes(&file), before);
            drop(file);
            assert_eq!(std::fs::read(path).unwrap(), b"preserved health evidence");
        }
        verify_directory(&directory).expect("unchanged private directory");
    }

    #[test]
    fn health_paths_refuse_reparse_points_when_symlinks_are_available() {
        let folder = tempfile::tempdir().expect("folder");
        let target = folder.path().join("target");
        create_directory_all(&target).expect("private target");
        let alias = folder.path().join("alias");
        match std::os::windows::fs::symlink_dir(&target, &alias) {
            Ok(()) => {}
            // Creating symlinks needs Developer Mode or the symlink privilege.
            Err(error) if matches!(error.raw_os_error(), Some(5 | 1314)) => return,
            Err(error) => panic!("create symlink fixture: {error}"),
        }
        assert_eq!(
            create_directory_all(&alias)
                .expect_err("refuse symlink")
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert!(create_directory_all(&alias.join("nested")).is_err());
        assert!(!target.join("nested").exists());
        verify_directory(&target).expect("unchanged real target");
    }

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
