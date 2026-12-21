use super::{cleanup_result, FileKind, Plan, PlannedEntry};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

type DirectoryIdentity = (u64, u128);

pub(super) async fn check(plan: Plan, cancel: CancellationToken) -> Result<Option<Plan>, String> {
    tokio::task::spawn_blocking(move || {
        let mut probes = Probes::default();
        let result = probes.check(&plan.entries, &cancel);
        cleanup_result(result, probes.close()).map(|ready| ready.then_some(plan))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Default)]
struct Probes {
    directories: HashMap<PathBuf, PathBuf>,
    existing: HashMap<DirectoryIdentity, PathBuf>,
    roots: Vec<tempfile::TempDir>,
}

impl Probes {
    fn parent(&mut self, path: &Path) -> Result<PathBuf, String> {
        if let Some(probe) = self.directories.get(path) {
            return Ok(probe.clone());
        }
        let mut metadata = None;
        for ancestor in path.ancestors() {
            let found = fs::symlink_metadata(ancestor)
                .map_err(|error| format!("{}: {error}", ancestor.display()))?;
            if !found.is_dir() || found.file_type().is_symlink() {
                return Err(format!(
                    "Symbolic-link or non-directory traversal is not allowed: {}",
                    ancestor.display()
                ));
            }
            if metadata.is_none() {
                metadata = Some(found);
            }
        }
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            let metadata = metadata.unwrap();
            (metadata.dev(), metadata.ino() as u128)
        };
        #[cfg(windows)]
        let (identity, flags) = windows::directory_info(path)?;
        let probe = if let Some(probe) = self.existing.get(&identity) {
            probe.clone()
        } else {
            // Let the actual destination filesystem compare untouched names. OS-wide
            // case folding cannot model APFS normalization or per-directory rules.
            let root = tempfile::Builder::new()
                .prefix(".termfaro-names-")
                .tempdir_in(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let probe = root.path().to_path_buf();
            self.roots.push(root);
            #[cfg(windows)]
            windows::copy_case_flags(&probe, flags)?;
            self.existing.insert(identity, probe.clone());
            probe
        };
        self.directories.insert(path.to_path_buf(), probe.clone());
        Ok(probe)
    }

    fn check(
        &mut self,
        entries: &[PlannedEntry],
        cancel: &CancellationToken,
    ) -> Result<bool, String> {
        for entry in entries {
            if cancel.is_cancelled() {
                return Ok(false);
            }
            let target = Path::new(&entry.target);
            let parent = target.parent().ok_or("Local destination has no parent")?;
            let name = target
                .file_name()
                .ok_or("Filesystem root cannot be selected for transfer")?;
            let marker = self.parent(parent)?.join(name);
            let created = if entry.kind == FileKind::Directory {
                fs::create_dir(&marker)
            } else {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&marker)
                    .map(drop)
            };
            if let Err(error) = created {
                return Err(if error.kind() == std::io::ErrorKind::AlreadyExists {
                    format!(
                        "Selected sources map to the same local destination: {}",
                        entry.target
                    )
                } else {
                    format!("{}: {error}", entry.target)
                });
            }
            if entry.kind == FileKind::Directory {
                match fs::symlink_metadata(target) {
                    Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
                    Ok(_) => {
                        return Err(format!("Directory destination changed: {}", entry.target))
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        self.directories.insert(target.to_path_buf(), marker);
                    }
                    Err(error) => return Err(format!("{}: {error}", entry.target)),
                }
            }
        }
        Ok(!cancel.is_cancelled())
    }

    fn close(self) -> Result<(), String> {
        let errors: Vec<_> = self
            .roots
            .into_iter()
            .rev()
            .filter_map(|root| root.close().err())
            .map(|error| format!("Could not remove local filename probe: {error}"))
            .collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::{ffi::c_void, fs, io, os::windows::io::AsRawHandle, path::Path};

    const FILE_ID_INFO: i32 = 18;
    const FILE_CASE_SENSITIVE_INFO: i32 = 23;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    #[repr(C)]
    #[derive(Default)]
    struct FileIdInformation {
        volume: u64,
        id: [u8; 16],
    }

    #[repr(C)]
    #[derive(Default)]
    struct FileInformation {
        attributes: u32,
        created: [u32; 2],
        accessed: [u32; 2],
        modified: [u32; 2],
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(
            handle: *mut c_void,
            information: *mut FileInformation,
        ) -> i32;
        fn GetFileInformationByHandleEx(
            handle: *mut c_void,
            class: i32,
            information: *mut c_void,
            size: u32,
        ) -> i32;
        fn SetFileInformationByHandle(
            handle: *mut c_void,
            class: i32,
            information: *const c_void,
            size: u32,
        ) -> i32;
        fn GetVolumeInformationByHandleW(
            handle: *mut c_void,
            volume_name: *mut u16,
            volume_name_size: u32,
            serial: *mut u32,
            maximum_component_length: *mut u32,
            flags: *mut u32,
            filesystem_name: *mut u16,
            filesystem_name_size: u32,
        ) -> i32;
    }

    fn open(path: &Path, access: u32) -> Result<fs::File, String> {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .access_mode(access)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|error| format!("{}: {error}", path.display()))
    }

    fn case_flags(file: &fs::File) -> Result<Option<u32>, String> {
        let mut flags = 0u32;
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FILE_CASE_SENSITIVE_INFO,
                (&mut flags as *mut u32).cast(),
                std::mem::size_of_val(&flags) as u32,
            )
        } != 0
        {
            return Ok(Some(flags));
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            // Drivers without per-directory case flags still perform the actual
            // name comparisons inside both the destination and its sibling probe.
            Some(1 | 50 | 87) => Ok(None),
            _ => Err(error.to_string()),
        }
    }

    pub(super) fn directory_info(
        path: &Path,
    ) -> Result<(super::DirectoryIdentity, Option<u32>), String> {
        let file = open(path, FILE_READ_ATTRIBUTES)?;
        let identity = identity(&file).map_err(|error| format!("{}: {error}", path.display()))?;
        case_flags(&file).map(|flags| (identity, flags))
    }

    fn identity(file: &fs::File) -> Result<super::DirectoryIdentity, String> {
        let mut extended = FileIdInformation::default();
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FILE_ID_INFO,
                (&mut extended as *mut FileIdInformation).cast(),
                std::mem::size_of_val(&extended) as u32,
            )
        } != 0
        {
            let id = u128::from_le_bytes(extended.id);
            if id == 0 {
                return Err("The filesystem did not provide a usable directory file ID".into());
            }
            return Ok((extended.volume, id));
        }
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(1 | 50 | 87)) {
            return Err(error.to_string());
        }
        // Older drivers may expose only BY_HANDLE_FILE_INFORMATION. ReFS is
        // excluded: its 64-bit file index is explicitly not guaranteed unique.
        let mut filesystem = [0u16; 32];
        if unsafe {
            GetVolumeInformationByHandleW(
                file.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                filesystem.as_mut_ptr(),
                filesystem.len() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().to_string());
        }
        let length = filesystem.iter().position(|unit| *unit == 0).unwrap();
        let filesystem =
            String::from_utf16(&filesystem[..length]).map_err(|error| error.to_string())?;
        if filesystem.eq_ignore_ascii_case("ReFS") {
            return Err("ReFS directory identity requires the unsupported FileIdInfo API".into());
        }
        let mut information = FileInformation::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) } == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        let index = ((information.index_high as u64) << 32) | information.index_low as u64;
        if index == 0 {
            return Err("The filesystem did not provide a usable directory file index".into());
        }
        Ok((information.volume as u64, index as u128))
    }

    pub(super) fn copy_case_flags(path: &Path, expected: Option<u32>) -> Result<(), String> {
        let file = open(path, FILE_READ_ATTRIBUTES)?;
        let actual = case_flags(&file)?;
        match (expected, actual) {
            (None, None) => Ok(()),
            (Some(expected), Some(actual)) if expected == actual => Ok(()),
            (Some(expected), Some(_)) => {
                drop(file);
                let file = open(path, FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)?;
                if unsafe {
                    SetFileInformationByHandle(
                        file.as_raw_handle(),
                        FILE_CASE_SENSITIVE_INFO,
                        (&expected as *const u32).cast(),
                        std::mem::size_of_val(&expected) as u32,
                    )
                } == 0
                {
                    return Err(format!(
                        "{}: {}",
                        path.display(),
                        io::Error::last_os_error()
                    ));
                }
                if case_flags(&file)? != Some(expected) {
                    return Err("Local filename probe has different directory case flags".into());
                }
                Ok(())
            }
            _ => Err("Local filename probe has different directory case capabilities".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(root: &Path, name: &str, kind: FileKind) -> PlannedEntry {
        PlannedEntry {
            source: format!("/server/{name}"),
            target: fs::canonicalize(root)
                .unwrap()
                .join(name)
                .to_str()
                .unwrap()
                .into(),
            kind,
            size: (kind == FileKind::File).then_some(1),
        }
    }

    fn plan(entries: Vec<PlannedEntry>) -> Plan {
        Plan { entries, total: 1 }
    }

    #[tokio::test]
    async fn successful_probe_preserves_paths_and_creates_no_destination_entries() {
        let root = tempfile::tempdir().unwrap();
        let original = plan(vec![
            entry(root.path(), "目录", FileKind::Directory),
            entry(root.path(), "目录/报告 ' [brackets];$.bin", FileKind::File),
        ]);
        let expected: Vec<_> = original
            .entries
            .iter()
            .map(|entry| (entry.source.clone(), entry.target.clone()))
            .collect();
        let checked = check(original, CancellationToken::new())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            checked
                .entries
                .iter()
                .map(|entry| (entry.source.clone(), entry.target.clone()))
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn cancellation_removes_probes_without_destination_writes() {
        let root = tempfile::tempdir().unwrap();
        let cancel = CancellationToken::new();
        let mut probes = Probes::default();
        assert!(probes
            .check(&[entry(root.path(), "first", FileKind::File)], &cancel)
            .unwrap());
        cancel.cancel();
        assert!(!probes
            .check(&[entry(root.path(), "second", FileKind::File)], &cancel)
            .unwrap());
        probes.close().unwrap();
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn apfs_case_and_unicode_aliases_fail_before_overwriting_original_files() {
        use std::os::unix::fs::MetadataExt;

        for (first, second) in [
            ("Report.txt", "report.txt"),
            ("café.txt", "cafe\u{301}.txt"),
        ] {
            let root = tempfile::tempdir().unwrap();
            fs::write(root.path().join(first), b"original").unwrap();
            assert_eq!(
                fs::metadata(root.path().join(first)).unwrap().ino(),
                fs::metadata(root.path().join(second)).unwrap().ino()
            );
            let result = check(
                plan(vec![
                    entry(root.path(), first, FileKind::File),
                    entry(root.path(), second, FileKind::File),
                ]),
                CancellationToken::new(),
            )
            .await;
            assert!(result.err().unwrap().contains("same local destination"));
            assert_eq!(fs::read(root.path().join(first)).unwrap(), b"original");
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        }
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn aliased_existing_parents_share_a_probe_and_missing_subtrees_are_not_written() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("Existing")).unwrap();
        for entries in [
            vec![
                entry(root.path(), "Existing/name", FileKind::File),
                entry(root.path(), "existing/name", FileKind::File),
            ],
            vec![
                entry(root.path(), "New", FileKind::Directory),
                entry(root.path(), "New/A", FileKind::Directory),
                entry(root.path(), "New/a", FileKind::Directory),
            ],
        ] {
            let error = check(plan(entries), CancellationToken::new())
                .await
                .err()
                .unwrap();
            assert!(error.contains("same local destination"));
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
            assert_eq!(
                fs::read_dir(root.path().join("Existing")).unwrap().count(),
                0
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn case_sensitive_local_filesystems_keep_distinct_posix_names() {
        let root = tempfile::tempdir().unwrap();
        let checked = check(
            plan(vec![
                entry(root.path(), "Report.txt", FileKind::File),
                entry(root.path(), "report.txt", FileKind::File),
                entry(root.path(), "café.txt", FileKind::File),
                entry(root.path(), "cafe\u{301}.txt", FileKind::File),
            ]),
            CancellationToken::new(),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(checked.entries.len(), 4);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symbolic_link_parents_are_rejected_without_touching_their_target() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
        let error = check(
            plan(vec![entry(root.path(), "link/name", FileKind::File)]),
            CancellationToken::new(),
        )
        .await
        .err()
        .unwrap();
        assert!(error.contains("Symbolic-link"));
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_cleanup_permission_failure_is_reported_with_the_original_error() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let mut probes = Probes::default();
        probes
            .check(
                &[entry(root.path(), "name", FileKind::File)],
                &CancellationToken::new(),
            )
            .unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o500)).unwrap();
        let result = cleanup_result::<()>(Err("original transfer failure".into()), probes.close());
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let error = result.unwrap_err();
        assert!(error.starts_with("original transfer failure; "));
        assert!(error.contains("Could not remove local filename probe"));
        assert!(error.contains("Permission denied"));
    }
}
