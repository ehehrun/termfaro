use std::path::Path;

pub(super) fn local_entry(path: &str) -> Result<(), String> {
    let entry = super::check_local_operation_path(path)?;
    if entry.file_name().is_none() {
        return Err("Select an item inside a directory".into());
    }
    #[cfg(target_os = "windows")]
    let shell_path = windows_path(path)?;

    // Inspect the directory entry itself so a symlink can be selected by its own name.
    std::fs::symlink_metadata(entry).map_err(|error| format!("{}: {error}", entry.display()))?;

    #[cfg(target_os = "windows")]
    return show_in_explorer(&shell_path);
    #[cfg(not(target_os = "windows"))]
    show_in_file_manager(entry)
}

#[cfg(target_os = "macos")]
fn show_in_file_manager(path: &Path) -> Result<(), String> {
    let result = std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .output()
        .map_err(|error| error.to_string())?;
    if !result.status.success() {
        let message = String::from_utf8_lossy(&result.stderr);
        return Err(format!(
            "Finder reveal failed ({}): {}",
            result.status,
            message.trim()
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn show_in_file_manager(path: &Path) -> Result<(), String> {
    use gio::{glib::variant::ToVariant, BusType, Cancellable, DBusCallFlags};

    let uri = url::Url::from_file_path(path).map_err(|_| "Cannot create a local file URI")?;
    let bus = gio::bus_get_sync(BusType::Session, Cancellable::NONE)
        .map_err(|error| error.to_string())?;
    bus.call_sync(
        Some("org.freedesktop.FileManager1"),
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1",
        "ShowItems",
        Some(&(vec![uri.as_str()], "").to_variant()),
        None,
        DBusCallFlags::NONE,
        5_000,
        Cancellable::NONE,
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn windows_path(path: &str) -> Result<String, String> {
    use std::path::{Component, Prefix};

    let mut components = Path::new(path).components();
    // File I/O returns verbatim paths; the Shell parses DOS or UNC display names.
    let shell_path = match components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(_) => path[4..].into(),
            Prefix::VerbatimUNC(_, _) => format!(r"\\{}", &path[8..]),
            Prefix::Disk(_) | Prefix::UNC(_, _) => path.replace('/', "\\"),
            _ => return Err("File Explorer does not support this path namespace".into()),
        },
        _ => return Err("File Explorer requires an absolute filesystem path".into()),
    };
    for name in components.filter_map(|component| match component {
        Component::Normal(name) => Some(name.to_str().expect("path was UTF-8")),
        _ => None,
    }) {
        super::validate_windows_name(name)?;
    }
    Ok(shell_path)
}

#[cfg(target_os = "windows")]
fn show_in_explorer(path: &str) -> Result<(), String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        System::Com::{
            CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
            COINIT_DISABLE_OLE1DDE,
        },
        UI::Shell::{
            SHGetPathFromIDListEx, SHOpenFolderAndSelectItems, SHParseDisplayName, GPFIDL_DEFAULT,
        },
    };

    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut parsed_path = vec![0; path.len()];
    // Both Shell calls and COM cleanup run on this same blocking thread.
    unsafe {
        let init = CoInitializeEx(
            null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        if init < 0 {
            return Err(format!("Could not initialize File Explorer (0x{init:08X})"));
        }
        let mut item = null_mut();
        let parsed = SHParseDisplayName(path.as_ptr(), null_mut(), &mut item, 0, null_mut());
        let result = if parsed < 0 {
            Err(format!(
                "File Explorer could not resolve the item (0x{parsed:08X})"
            ))
        } else {
            // Shell parsing can rewrite a filesystem path. Verify its exact spelling
            // before selecting anything, including in case-sensitive directories.
            let resolved = SHGetPathFromIDListEx(
                item,
                parsed_path.as_mut_ptr(),
                parsed_path.len() as u32,
                GPFIDL_DEFAULT,
            );
            if resolved == 0 || parsed_path != path {
                Err("File Explorer could not resolve the exact item path".into())
            } else {
                let selected = SHOpenFolderAndSelectItems(item, 0, null(), 0);
                if selected < 0 {
                    Err(format!("File Explorer selection failed (0x{selected:08X})"))
                } else {
                    Ok(())
                }
            }
        };
        CoTaskMemFree(item.cast());
        CoUninitialize();
        result
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn show_in_file_manager(_path: &Path) -> Result<(), String> {
    Err("Revealing an item in the system file manager is unavailable on this platform".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_non_items_and_entries_that_no_longer_exist() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing report #1.csv");
        for path in ["", "relative/item", "file:///item", "bad\0path", "."] {
            assert!(super::local_entry(path).is_err(), "{path:?}");
        }
        let missing = missing.to_str().unwrap();
        assert!(super::local_entry(missing).unwrap_err().contains(missing));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn explorer_uses_dos_and_unc_names_without_rewriting_components() {
        for (original, expected) in [
            (r"\\?\C:\folder\报告 #1.csv", r"C:\folder\报告 #1.csv"),
            (
                r"\\?\UNC\server\share\new folder",
                r"\\server\share\new folder",
            ),
            (r"\\server\share\entry", r"\\server\share\entry"),
        ] {
            assert_eq!(super::windows_path(original).unwrap(), expected);
        }
        for path in [
            r"\\.\HarddiskVolume1\file",
            r"\\?\C:\folder.\item",
            r"\\?\C:\NUL.csv",
        ] {
            assert!(super::windows_path(path).is_err(), "{path}");
        }
    }
}
