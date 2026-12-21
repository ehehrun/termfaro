use serde::{Deserialize, Serialize};

pub const MAX_OS_RELEASE_BYTES: usize = 16 * 1024;
pub const MAX_RPI_ISSUE_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum HostIcon {
    Ubuntu,
    Debian,
    Centos,
    CentosStream,
    RaspberryPi,
    #[serde(rename = "opensuse")]
    OpenSuse,
    Suse,
    Fedora,
    RockyLinux,
    #[serde(rename = "almalinux")]
    AlmaLinux,
    ArchLinux,
    AlpineLinux,
    #[serde(rename = "redhat")]
    RedHat,
    Linux,
    Windows,
    Macos,
    Freebsd,
}

// os-release permits quoting and escaping, but never variable expansion or execution.
fn release_value(value: &str) -> Result<String, String> {
    let mut chars = value.chars();
    let quote = match chars.clone().next() {
        Some('"' | '\'') => chars.next(),
        _ => None,
    };
    let mut decoded = String::with_capacity(value.len());
    while let Some(character) = chars.next() {
        if Some(character) == quote {
            return if chars.next().is_none() {
                Ok(decoded)
            } else {
                Err("系统标识字段包含不支持的引号拼接。".into())
            };
        }
        if character == '\\' && quote != Some('\'') {
            let escaped = chars.next().ok_or("系统标识字段包含未完成的转义。")?;
            if quote == Some('"') && !"\\\"$`".contains(escaped) {
                decoded.push('\\');
            }
            decoded.push(escaped);
        } else {
            if quote.is_none() && (character.is_whitespace() || "\"'${};`".contains(character)) {
                return Err("系统标识字段中的特殊字符需要引号或转义。".into());
            }
            if quote == Some('"') && "$`".contains(character) {
                return Err("系统标识字段不支持变量或命令展开。".into());
            }
            decoded.push(character);
        }
    }
    if quote.is_some() {
        return Err("系统标识字段的引号未闭合。".into());
    }
    Ok(decoded)
}

pub fn parse_os_release(bytes: &[u8]) -> Result<Option<HostIcon>, String> {
    if bytes.len() > MAX_OS_RELEASE_BYTES {
        return Err("系统标识文件超过 16 KiB。".into());
    }
    let source = std::str::from_utf8(bytes).map_err(|_| "系统标识文件不是 UTF-8 文本。")?;
    if source
        .chars()
        .any(|character| character.is_control() && !"\r\n\t".contains(character))
    {
        return Err("系统标识文件包含控制字符。".into());
    }
    let mut id = String::new();
    let mut name = String::new();
    let mut variant_id = String::new();
    let mut variant = String::new();
    let mut pretty_name = String::new();
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=').ok_or("系统标识文件包含无效赋值。")?;
        let field = match key {
            "ID" => &mut id,
            "NAME" => &mut name,
            "VARIANT_ID" => &mut variant_id,
            "VARIANT" => &mut variant,
            "PRETTY_NAME" => &mut pretty_name,
            _ => continue,
        };
        *field = release_value(value)?;
    }
    Ok(match id.as_str() {
        "ubuntu" => Some(HostIcon::Ubuntu),
        "debian" => Some(HostIcon::Debian),
        "centos" => Some(
            if variant_id == "stream"
                || variant == "Stream"
                || name == "CentOS Stream"
                || pretty_name.starts_with("CentOS Stream ")
            {
                HostIcon::CentosStream
            } else {
                HostIcon::Centos
            },
        ),
        "raspbian" | "raspios" => Some(HostIcon::RaspberryPi),
        "opensuse" | "opensuse-leap" | "opensuse-tumbleweed" | "opensuse-microos" => {
            Some(HostIcon::OpenSuse)
        }
        "suse" | "sles" | "sled" | "sles_sap" | "sle-micro" | "sl-micro" => Some(HostIcon::Suse),
        "fedora" => Some(HostIcon::Fedora),
        "rocky" => Some(HostIcon::RockyLinux),
        "almalinux" => Some(HostIcon::AlmaLinux),
        "arch" => Some(HostIcon::ArchLinux),
        "alpine" => Some(HostIcon::AlpineLinux),
        "rhel" => Some(HostIcon::RedHat),
        "linux" => Some(HostIcon::Linux),
        _ => None,
    })
}

pub fn parse_system_files(
    os_release: &[u8],
    rpi_issue: Option<&[u8]>,
) -> Result<Option<HostIcon>, String> {
    let icon = parse_os_release(os_release)?;
    let Some(issue) = rpi_issue else {
        return Ok(icon);
    };
    if issue.len() > MAX_RPI_ISSUE_BYTES {
        return Err("Raspberry Pi 系统标识文件超过 1 KiB。".into());
    }
    let issue =
        std::str::from_utf8(issue).map_err(|_| "Raspberry Pi 系统标识文件不是 UTF-8 文本。")?;
    if issue
        .chars()
        .any(|character| character.is_control() && !"\r\n\t".contains(character))
    {
        return Err("Raspberry Pi 系统标识文件包含控制字符。".into());
    }
    // Official 64-bit Raspberry Pi OS uses Debian's os-release; pi-gen writes this vendor file.
    let official = issue.lines().next().is_some_and(|line| {
        line == "Raspberry Pi reference" || line.starts_with("Raspberry Pi reference ")
    });
    if official && matches!(icon, None | Some(HostIcon::Debian | HostIcon::RaspberryPi)) {
        Ok(Some(HostIcon::RaspberryPi))
    } else {
        Ok(icon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_ids_identify_distributions_without_branding_their_derivatives_as_parents() {
        for (source, expected) in [
            ("ID=ubuntu\nID_LIKE=debian\n", HostIcon::Ubuntu),
            ("ID='debian'\nNAME=\"Debian GNU/Linux\"\n", HostIcon::Debian),
            (
                "ID=raspbian\nNAME=\"Raspbian GNU/Linux\"\n",
                HostIcon::RaspberryPi,
            ),
            (
                "ID=opensuse-leap\nID_LIKE=\"suse opensuse\"\n",
                HostIcon::OpenSuse,
            ),
            ("ID=opensuse-tumbleweed\n", HostIcon::OpenSuse),
            (
                "ID=\"sles\"\nNAME=\"SLES\"\nID_LIKE=\"suse opensuse\"\n",
                HostIcon::Suse,
            ),
            ("ID=fedora\nVARIANT_ID=workstation\n", HostIcon::Fedora),
            (
                "ID=rocky\nID_LIKE=\"rhel centos fedora\"\n",
                HostIcon::RockyLinux,
            ),
            (
                "ID=almalinux\nID_LIKE=\"rhel centos fedora\"\n",
                HostIcon::AlmaLinux,
            ),
            ("ID=arch\n", HostIcon::ArchLinux),
            ("ID=alpine\n", HostIcon::AlpineLinux),
            ("ID=rhel\nID_LIKE=fedora\n", HostIcon::RedHat),
        ] {
            assert_eq!(parse_os_release(source.as_bytes()).unwrap(), Some(expected));
        }
        for source in [
            "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\nNAME=Ubuntu\n",
            "ID=custom\nID_LIKE=rhel\n",
            "NAME=\"Ubuntu Linux\"\n",
            "",
        ] {
            assert_eq!(parse_os_release(source.as_bytes()).unwrap(), None);
        }
    }

    #[test]
    fn centos_stream_uses_its_own_vendor_identity_not_a_substring_in_arbitrary_text() {
        for source in [
            "NAME=\"CentOS Stream\"\nVERSION=\"9\"\nID=centos\nID_LIKE=\"rhel fedora\"\n",
            "ID=centos\nNAME=CentOS\nVARIANT_ID=stream\n",
            "ID=centos\nPRETTY_NAME=\"CentOS Stream 10 (Coughlan)\"\n",
        ] {
            assert_eq!(
                parse_os_release(source.as_bytes()).unwrap(),
                Some(HostIcon::CentosStream)
            );
        }
        for source in [
            "NAME=\"CentOS Linux\"\nID=centos\nVERSION_ID=7\n",
            "ID=centos\nSUPPORT_URL=\"https://example.test/CentOS Stream\"\n",
        ] {
            assert_eq!(
                parse_os_release(source.as_bytes()).unwrap(),
                Some(HostIcon::Centos)
            );
        }
    }

    #[test]
    fn os_release_quoting_escaping_and_duplicate_fields_follow_the_data_format() {
        assert_eq!(
            parse_os_release(b"# vendor data\r\nID=debian\r\nID=\"ubuntu\"\r\nNAME=\"Ubuntu \\\"Desktop\\\" \\$not_expanded\"\r\n").unwrap(),
            Some(HostIcon::Ubuntu)
        );
        assert_eq!(
            release_value("'literal $value `command`'").unwrap(),
            "literal $value `command`"
        );
        assert_eq!(
            release_value(r#""literal \\ and \$value""#).unwrap(),
            r"literal \ and $value"
        );
        assert_eq!(release_value(r#""literal \q""#).unwrap(), r"literal \q");
        assert_eq!(
            parse_os_release(b"ID=ubuntu\nFUTURE_VENDOR_FIELD=arbitrary quoted format\n").unwrap(),
            Some(HostIcon::Ubuntu)
        );
    }

    #[test]
    fn malformed_untrusted_reports_are_rejected_and_never_executed() {
        for source in [
            "ID=\"ubuntu\n",
            "ID='ubuntu\n",
            "ID='ubu'\"ntu\"\n",
            "ID=ubuntu;echo dangerous\n",
            "ID=$(echo ubuntu)\n",
            "ID=\"$distro\"\n",
            "ID=\"`uname`\"\n",
            "ID=ubuntu\\\n",
            "ID=ubuntu\0\n",
            "ID=ubuntu\u{001b}[2J\n",
            "ID=ubuntu\u{0085}\n",
            "not os-release\n",
        ] {
            assert!(parse_os_release(source.as_bytes()).is_err(), "{source:?}");
        }
        assert!(parse_os_release(&[0xff]).is_err());
        assert!(parse_os_release(&vec![b'#'; MAX_OS_RELEASE_BYTES + 1]).is_err());
        assert_eq!(
            parse_os_release(&vec![b'#'; MAX_OS_RELEASE_BYTES]).unwrap(),
            None
        );
        assert!(parse_os_release(b"ID=\"$(echo ubuntu)\"\n").is_err());
    }

    #[test]
    fn raspberry_pi_vendor_file_identifies_64_bit_debian_without_using_host_or_hardware_names() {
        let debian =
            b"PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nID=debian\n";
        let issue = b"Raspberry Pi reference 2025-12-04\nGenerated using pi-gen, https://github.com/RPi-Distro/pi-gen, 4997bf4e4e49bc3305eb182a4a08bd023529da04, stage2\n";
        assert_eq!(
            parse_system_files(debian, Some(issue)).unwrap(),
            Some(HostIcon::RaspberryPi)
        );
        assert_eq!(
            parse_system_files(b"", Some(issue)).unwrap(),
            Some(HostIcon::RaspberryPi)
        );
        assert_eq!(
            parse_system_files(debian, None).unwrap(),
            Some(HostIcon::Debian)
        );
        assert_eq!(
            parse_system_files(b"ID=raspbian\n", Some(issue)).unwrap(),
            Some(HostIcon::RaspberryPi)
        );
        assert_eq!(
            parse_system_files(b"ID=ubuntu\n", Some(issue)).unwrap(),
            Some(HostIcon::Ubuntu)
        );
        assert_eq!(
            parse_system_files(debian, Some(b"Raspberry Pi reference 2025-12-04\r\n")).unwrap(),
            Some(HostIcon::RaspberryPi)
        );
    }

    #[test]
    fn untrusted_raspberry_pi_records_are_bounded_and_require_the_official_first_line() {
        for issue in [
            "",
            "Generated on raspberrypi\n",
            "Raspberry Pi 5 Model B Rev 1.0\n",
            "prefix Raspberry Pi reference 2025-12-04\n",
            "Raspberry Pi references something\n",
            "Other image\nRaspberry Pi reference 2025-12-04\n",
        ] {
            assert_eq!(
                parse_system_files(b"ID=debian\n", Some(issue.as_bytes())).unwrap(),
                Some(HostIcon::Debian)
            );
            assert_eq!(
                parse_system_files(b"", Some(issue.as_bytes())).unwrap(),
                None
            );
        }
        for issue in [
            "Raspberry Pi reference 2025-12-04\0\n",
            "Raspberry Pi reference 2025-12-04\u{001b}[2J\n",
            "Raspberry Pi reference 2025-12-04\u{0085}\n",
        ] {
            assert!(parse_system_files(b"ID=debian\n", Some(issue.as_bytes())).is_err());
        }
        assert!(parse_system_files(b"ID=debian\n", Some(&[0xff])).is_err());
        assert!(
            parse_system_files(b"ID=debian\n", Some(&vec![b'x'; MAX_RPI_ISSUE_BYTES + 1])).is_err()
        );
        assert!(parse_system_files(
            &vec![b'x'; MAX_OS_RELEASE_BYTES + 1],
            Some(b"Raspberry Pi reference\n")
        )
        .is_err());
    }

    #[test]
    fn host_icon_ids_are_a_closed_serialization_contract() {
        for (icon, id) in [
            (HostIcon::Ubuntu, "ubuntu"),
            (HostIcon::Debian, "debian"),
            (HostIcon::Centos, "centos"),
            (HostIcon::CentosStream, "centos-stream"),
            (HostIcon::RaspberryPi, "raspberry-pi"),
            (HostIcon::OpenSuse, "opensuse"),
            (HostIcon::Suse, "suse"),
            (HostIcon::Fedora, "fedora"),
            (HostIcon::RockyLinux, "rocky-linux"),
            (HostIcon::AlmaLinux, "almalinux"),
            (HostIcon::ArchLinux, "arch-linux"),
            (HostIcon::AlpineLinux, "alpine-linux"),
            (HostIcon::RedHat, "redhat"),
            (HostIcon::Linux, "linux"),
            (HostIcon::Windows, "windows"),
            (HostIcon::Macos, "macos"),
            (HostIcon::Freebsd, "freebsd"),
        ] {
            assert_eq!(serde_json::to_string(&icon).unwrap(), format!("\"{id}\""));
            assert_eq!(
                serde_json::from_str::<HostIcon>(&format!("\"{id}\"")).unwrap(),
                icon
            );
        }
        for unknown in [
            "CentOS",
            "unknown",
            "../../ubuntu",
            "https://example.test/logo.svg",
            "",
        ] {
            assert!(serde_json::from_str::<HostIcon>(&format!("\"{unknown}\"")).is_err());
        }
    }
}
