use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

fn embedded_runtime(directory: &Path, manifest: &serde_json::Value, bytes: &[u8], arch: &str) {
    let files = manifest["files"]
        .as_object()
        .expect("Bundled SSH file hashes are missing");
    assert_eq!(manifest["schemaVersion"].as_u64(), Some(1));
    for name in ["ssh.exe", "scp.exe", "sftp.exe", "ssh-keygen.exe"] {
        assert!(files.contains_key(name), "Bundled SSH is missing {name}");
    }
    let manifest_path = directory.join("runtime.json");
    let marker = format!("TERMFARO_SINGLE_FILE_V1:{arch}:{:x}", Sha256::digest(bytes));
    let mut source = format!(
        "pub(super) const MARKER: &str = {marker:?};\npub(super) const MANIFEST: &[u8] = include_bytes!({:?});\npub(super) const FILES: &[(&str, &[u8])] = &[\n(\"runtime.json\", MANIFEST),\n",
        manifest_path.to_str().expect("SSH build paths must be UTF-8"),
    );
    let mut buffer = [0; 64 * 1024];
    for (name, expected) in files {
        assert!(
            !name.is_empty()
                && !matches!(name.as_str(), "." | ".." | "runtime.json")
                && !name.contains(['/', '\\', ':', '\0']),
            "Bundled SSH filename must be a single filename: {name}"
        );
        let path = directory.join(name);
        assert!(
            fs::symlink_metadata(&path)
                .expect("Bundled SSH file is unavailable")
                .file_type()
                .is_file(),
            "Bundled SSH component must be a regular file: {name}"
        );
        println!("cargo:rerun-if-changed={}", path.display());
        let mut input = fs::File::open(&path).expect("Cannot read bundled SSH component");
        let mut hash = Sha256::new();
        loop {
            let length = input
                .read(&mut buffer)
                .expect("Cannot hash bundled SSH component");
            if length == 0 {
                break;
            }
            hash.update(&buffer[..length]);
        }
        assert_eq!(
            Some(format!("{:x}", hash.finalize()).as_str()),
            expected.as_str(),
            "Bundled SSH component hash differs from its manifest: {name}"
        );
        source.push_str(&format!(
            "({name:?}, include_bytes!({:?})),\n",
            path.to_str().expect("SSH build paths must be UTF-8")
        ));
    }
    source.push_str("];\n");
    fs::write(
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("ssh_embedded.rs"),
        source,
    )
    .expect("Cannot generate embedded SSH resources");
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=TERMFARO_SSH_RUNTIME_DIR");
    let directory = match std::env::var_os("TERMFARO_SSH_RUNTIME_DIR") {
        Some(directory) => std::path::PathBuf::from(directory),
        None => std::path::PathBuf::from("resources/ssh"),
    };
    let manifest_path = directory.join("runtime.json");
    println!("cargo:rerun-if-changed={}", manifest_path.display());
    let bytes =
        std::fs::read(&manifest_path).expect("Run npm run prepare:ssh before building Termfaro");
    let manifest: serde_json::Value =
        serde_json::from_slice(&bytes).expect("Invalid bundled SSH runtime manifest");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let platform = match target_os.as_str() {
        "macos" => "darwin",
        "windows" => "win32",
        "linux" => "linux",
        _ => panic!("Unsupported Termfaro platform: {target_os}"),
    };
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let arch = match target_arch.as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => panic!("Unsupported Termfaro architecture: {target_arch}"),
    };
    assert_eq!(
        manifest["platform"].as_str(),
        Some(platform),
        "Bundled SSH platform differs from the Rust target; prepare SSH on the target platform"
    );
    assert_eq!(
        manifest["arch"].as_str(),
        Some(arch),
        "Bundled SSH architecture differs from the Rust target; prepare SSH for the target architecture"
    );
    if std::env::var_os("CARGO_FEATURE_SINGLE_FILE").is_some() {
        assert_eq!(
            target_os, "windows",
            "single-file requires a Windows target"
        );
        embedded_runtime(
            &std::fs::canonicalize(directory).unwrap(),
            &manifest,
            &bytes,
            arch,
        );
    }
    if target_os == "windows" && std::env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc" {
        // rfd imports TaskDialogIndirect before main, including in the library test harness.
        // Let the linker emit the Common Controls v6 manifest for every executable target.
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'");
        let attributes = tauri_build::Attributes::new()
            .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
        tauri_build::try_build(attributes).expect("Cannot build Windows application resources");
    } else {
        tauri_build::build()
    }
}
