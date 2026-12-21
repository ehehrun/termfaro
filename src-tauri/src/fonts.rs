use fontdb::{Database, Family, Query};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};
use tauri::Manager;

const MAX_FONT_BYTES: usize = 64 * 1024 * 1024;
const CJK_SAMPLE: &str = "中汉漢文日本語あいうえおアイウエオ，。！？「」ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum FontSelection {
    System { family: String },
    Imported { id: String },
}

impl FontSelection {
    pub(crate) fn validate(&self) -> Result<(), String> {
        match self {
            Self::System { family } => {
                if family.trim().is_empty()
                    || family.len() > 256
                    || family.chars().any(char::is_control)
                {
                    return Err("字体名称不能为空、超过 256 字节或包含控制字符。".into());
                }
                Ok(())
            }
            Self::Imported { id } => validate_id(id),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SystemFont {
    family: String,
    monospace: bool,
    cjk: bool,
}

#[derive(Debug, Serialize)]
pub struct ImportedFont {
    id: String,
    family: String,
    monospace: bool,
    cjk: bool,
    path: String,
}

fn font_characteristics(data: &[u8], index: u32) -> Result<(bool, bool), String> {
    // Bitmap-only fonts may use bhed instead of head; coverage needs the Unicode cmap.
    let face = ttf_parser::RawFace::parse(data, index)
        .map_err(|error| format!("无法解析字体：{error:?}"))?;
    let Some(cmap) = face.table(ttf_parser::Tag::from_bytes(b"cmap")) else {
        return Ok((false, false));
    };
    let cmap = ttf_parser::cmap::Table::parse(cmap).ok_or("字体字符映射表损坏。")?;
    let glyph = |character: char| {
        cmap.subtables.into_iter().find_map(|subtable| {
            if subtable.is_unicode() {
                subtable
                    .glyph_index(character as u32)
                    .filter(|glyph| glyph.0 != 0)
            } else {
                None
            }
        })
    };
    let cjk = CJK_SAMPLE
        .chars()
        .all(|character| glyph(character).is_some());
    let monospace = match (
        face.table(ttf_parser::Tag::from_bytes(b"hhea")),
        face.table(ttf_parser::Tag::from_bytes(b"maxp")),
        face.table(ttf_parser::Tag::from_bytes(b"hmtx")),
    ) {
        (Some(hhea), Some(maxp), Some(hmtx)) => {
            let hhea = ttf_parser::hhea::Table::parse(hhea).ok_or("字体水平头表损坏。")?;
            let maxp = ttf_parser::maxp::Table::parse(maxp).ok_or("字体字形数量表损坏。")?;
            let metrics =
                ttf_parser::hmtx::Table::parse(hhea.number_of_metrics, maxp.number_of_glyphs, hmtx)
                    .ok_or("字体水平度量表损坏。")?;
            let advance = |character| {
                glyph(character)
                    .filter(|glyph| glyph.0 < maxp.number_of_glyphs.get())
                    .and_then(|glyph| metrics.advance(glyph))
            };
            match advance(' ') {
                Some(width) if width > 0 => {
                    (' '..='~').all(|character| advance(character) == Some(width))
                }
                _ => false,
            }
        }
        _ => false,
    };
    Ok((cjk, monospace))
}

#[cfg(test)]
fn supports_cjk(data: &[u8], index: u32) -> Result<bool, String> {
    font_characteristics(data, index).map(|(cjk, _)| cjk)
}

fn system_fonts() -> Result<Vec<SystemFont>, String> {
    let mut database = Database::new();
    database.load_system_fonts();
    system_font_families(&database)
}

fn system_font_families(database: &Database) -> Result<Vec<SystemFont>, String> {
    // fontdb places the preferred English family first, followed by localized aliases.
    let families: BTreeSet<_> = database
        .faces()
        .map(|face| face.families[0].0.as_str())
        .collect();
    let mut fonts = Vec::with_capacity(families.len());
    for family in families {
        // Match the normal/400 face used by CSS instead of merging unrelated style flags.
        let id = database
            .query(&Query {
                families: &[Family::Name(family)],
                ..Query::default()
            })
            .ok_or("字体家族缺少可用样式。")?;
        let face = database.face(id).ok_or("字体元数据缺失。")?;
        let (cjk, monospace) = database
            .with_face_data(face.id, font_characteristics)
            .ok_or("读取系统字体时文件已不可用，请重新载入字体列表。")??;
        fonts.push(SystemFont {
            family: family.to_owned(),
            monospace,
            cjk,
        });
    }
    Ok(fonts)
}

fn validate_id(id: &str) -> Result<(), String> {
    let parsed = uuid::Uuid::parse_str(id).map_err(|_| "导入字体 ID 无效。")?;
    if parsed.to_string() != id {
        return Err("导入字体 ID 必须是原始 UUID。".into());
    }
    Ok(())
}

fn font_directory(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map(|path| path.join("font-assets"))
        .map_err(|error| error.to_string())
}

fn check_directory(directory: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(directory) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(true),
        Ok(_) => Err("字体资源目录必须是本机文件夹，不能是符号链接。".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

fn create_directory(directory: &Path) -> Result<(), String> {
    if check_directory(directory)? {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(directory)
        .map_err(|error| format!("无法建立字体资源目录：{error}"))
}

fn read_font(path: &Path) -> Result<Vec<u8>, String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !metadata.file_type().is_file() {
        return Err("字体必须是普通文件，不能是符号链接。".into());
    }
    if metadata.len() > MAX_FONT_BYTES as u64 {
        return Err("字体文件不能超过 64 MiB。".into());
    }
    crate::storage::read_limited(path, MAX_FONT_BYTES)
}

fn font_metadata(bytes: Arc<Vec<u8>>) -> Result<SystemFont, String> {
    if ttf_parser::fonts_in_collection(&bytes).is_some() {
        return Err("暂不支持 TTC／OTC 字体集合，请选择单个 TTF 或 OTF 文件。".into());
    }
    ttf_parser::Face::parse(&bytes, 0).map_err(|error| format!("无法解析字体：{error:?}"))?;
    let (cjk, monospace) = font_characteristics(&bytes, 0)?;
    let mut database = Database::new();
    let faces = database.load_font_source(fontdb::Source::Binary(bytes));
    if faces.len() != 1 {
        return Err("字体文件需要包含一个有效字体。".into());
    }
    let face = database.face(faces[0]).ok_or("字体元数据缺失。")?;
    let family = face.families.first().ok_or("字体缺少名称。")?.0.clone();
    FontSelection::System {
        family: family.clone(),
    }
    .validate()?;
    Ok(SystemFont {
        family,
        monospace,
        cjk,
    })
}

fn asset_path(directory: &Path, id: &str) -> Result<PathBuf, String> {
    validate_id(id)?;
    if !check_directory(directory)? {
        return Err("导入的字体目录不存在。".into());
    }
    let mut found = None;
    for extension in ["ttf", "otf"] {
        let path = directory.join(format!("{id}.{extension}"));
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if !metadata.file_type().is_file() || metadata.len() > MAX_FONT_BYTES as u64 {
                    return Err("导入字体必须是有效大小的普通文件。".into());
                }
                if found.is_some() {
                    return Err("导入字体 ID 对应多个文件，请检查字体资源目录。".into());
                }
                found = Some(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    found.ok_or_else(|| "导入的字体文件不存在，请重新导入。".into())
}

fn imported_metadata(directory: &Path, id: &str) -> Result<ImportedFont, String> {
    let path = asset_path(directory, id)?;
    let font = font_metadata(Arc::new(read_font(&path)?))?;
    Ok(ImportedFont {
        id: id.into(),
        family: font.family,
        monospace: font.monospace,
        cjk: font.cjk,
        path: path.to_str().ok_or("字体路径需要 UTF-8 编码。")?.into(),
    })
}

fn import_selected_font(
    directory: &Path,
    selected: Option<&Path>,
    id: &str,
) -> Result<Option<ImportedFont>, String> {
    let Some(selected) = selected else {
        return Ok(None);
    };
    validate_id(id)?;
    let extension = selected
        .extension()
        .and_then(|extension| extension.to_str())
        .ok_or("请选择 TTF 或 OTF 字体文件。")?
        .to_ascii_lowercase();
    if extension != "ttf" && extension != "otf" {
        return Err("只支持导入单个 TTF 或 OTF 字体文件。".into());
    }
    let bytes = Arc::new(read_font(selected)?);
    let font = font_metadata(bytes.clone())?;
    create_directory(directory)?;
    for extension in ["ttf", "otf"] {
        match fs::symlink_metadata(directory.join(format!("{id}.{extension}"))) {
            Ok(_) => return Err("字体 ID 已存在，不会覆盖。".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    let path = directory.join(format!("{id}.{extension}"));
    let path_string = path.to_str().ok_or("字体路径需要 UTF-8 编码。")?.to_owned();
    let mut temporary =
        tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    temporary
        .write_all(&bytes)
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    temporary
        .persist_noclobber(&path)
        .map_err(|error| format!("无法保存导入字体：{}", error.error))?;
    #[cfg(unix)]
    fs::File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("字体已导入，但目录同步失败：{error}"))?;
    Ok(Some(ImportedFont {
        id: id.into(),
        family: font.family,
        monospace: font.monospace,
        cjk: font.cjk,
        path: path_string,
    }))
}

#[tauri::command]
pub async fn list_system_fonts() -> Result<Vec<SystemFont>, String> {
    tauri::async_runtime::spawn_blocking(system_fonts)
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn list_imported_fonts(app: tauri::AppHandle) -> Result<Vec<ImportedFont>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let directory = font_directory(&app)?;
        if !check_directory(&directory)? {
            return Ok(Vec::new());
        }
        let mut fonts = Vec::new();
        for entry in fs::read_dir(&directory).map_err(|error| error.to_string())? {
            let path = entry.map_err(|error| error.to_string())?.path();
            if !matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("ttf" | "otf")
            ) {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|id| id.to_str()) else {
                continue;
            };
            if validate_id(id).is_err() {
                continue;
            }
            fonts.push(imported_metadata(&directory, id)?);
        }
        fonts.sort_by(|a, b| a.family.cmp(&b.family).then(a.id.cmp(&b.id)));
        Ok(fonts)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn import_font(app: tauri::AppHandle) -> Result<Option<ImportedFont>, String> {
    let selected = rfd::AsyncFileDialog::new()
        .set_title("导入字体（仅在 Termfaro 内使用）")
        .add_filter("TTF / OTF 字体", &["ttf", "otf"])
        .pick_file()
        .await;
    let Some(selected) = selected else {
        return Ok(None);
    };
    let selected = selected.path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        import_selected_font(
            &font_directory(&app)?,
            Some(&selected),
            &uuid::Uuid::new_v4().to_string(),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn imported_font_path(app: tauri::AppHandle, id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        asset_path(&font_directory(&app)?, &id)?
            .to_str()
            .ok_or_else(|| "字体路径需要 UTF-8 编码。".into())
            .map(str::to_owned)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_requires_latin_kana_han_and_punctuation_in_one_face() {
        let font_with_characters = |characters: &str| {
            let characters: std::collections::BTreeSet<_> =
                characters.chars().map(u32::from).collect();
            let mut cmap = vec![0, 0, 0, 1, 0, 0, 0, 4, 0, 0, 0, 12];
            cmap.extend_from_slice(&12_u16.to_be_bytes());
            cmap.extend_from_slice(&0_u16.to_be_bytes());
            cmap.extend_from_slice(&(16_u32 + characters.len() as u32 * 12).to_be_bytes());
            cmap.extend_from_slice(&0_u32.to_be_bytes());
            cmap.extend_from_slice(&(characters.len() as u32).to_be_bytes());
            for (index, character) in characters.iter().enumerate() {
                cmap.extend_from_slice(&character.to_be_bytes());
                cmap.extend_from_slice(&character.to_be_bytes());
                cmap.extend_from_slice(&(index as u32 + 1).to_be_bytes());
            }
            let mut bytes = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
            bytes.extend_from_slice(b"cmap");
            bytes.extend_from_slice(&0_u32.to_be_bytes());
            bytes.extend_from_slice(&28_u32.to_be_bytes());
            bytes.extend_from_slice(&(cmap.len() as u32).to_be_bytes());
            bytes.extend(cmap);
            bytes
        };
        assert!(supports_cjk(&font_with_characters(CJK_SAMPLE), 0).unwrap());
        assert!(!supports_cjk(&font_with_characters("中汉漢文"), 0).unwrap());
        for missing in ['A', '漢', 'あ', 'ア', '。'] {
            let incomplete = CJK_SAMPLE.replace(missing, "");
            assert!(
                !supports_cjk(&font_with_characters(&incomplete), 0).unwrap(),
                "a face missing {missing} must not pass"
            );
        }
        let mut missing_glyph = font_with_characters(CJK_SAMPLE);
        // The first format-12 group is present but points to .notdef, not a usable glyph.
        let first_glyph_offset = 28 + 12 + 16 + 8;
        missing_glyph[first_glyph_offset..first_glyph_offset + 4]
            .copy_from_slice(&0_u32.to_be_bytes());
        assert!(!supports_cjk(&missing_glyph, 0).unwrap());
        assert!(supports_cjk(b"invalid font", 0).is_err());
    }

    #[test]
    fn cancellation_invalid_files_and_oversized_fonts_never_create_assets() {
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path().join("font-assets");
        let id = uuid::Uuid::new_v4().to_string();
        assert!(import_selected_font(&directory, None, &id)
            .unwrap()
            .is_none());
        assert!(!directory.exists());
        let invalid = temporary.path().join("invalid.ttf");
        fs::write(&invalid, b"not a font").unwrap();
        assert!(import_selected_font(&directory, Some(&invalid), &id).is_err());
        assert!(!directory.exists());
        let collection = temporary.path().join("collection.ttc");
        fs::write(&collection, b"ttcf").unwrap();
        assert!(import_selected_font(&directory, Some(&collection), &id).is_err());
        assert!(!directory.exists());
        let large = temporary.path().join("large.ttf");
        fs::File::create(&large)
            .unwrap()
            .set_len(MAX_FONT_BYTES as u64 + 1)
            .unwrap();
        assert!(import_selected_font(&directory, Some(&large), &id)
            .unwrap_err()
            .contains("64 MiB"));
        assert!(!directory.exists());
    }

    #[test]
    fn font_assets_require_original_ids_and_never_follow_symlinks() {
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path().join("font-assets");
        create_directory(&directory).unwrap();
        for id in [
            "../../outside",
            "missing",
            "0123456789ab4cde8f0123456789abcd",
        ] {
            assert!(asset_path(&directory, id).is_err());
        }
        let id = uuid::Uuid::new_v4().to_string();
        assert!(asset_path(&directory, &id).is_err());
        #[cfg(unix)]
        {
            let outside = temporary.path().join("outside.ttf");
            fs::write(&outside, b"preserve").unwrap();
            std::os::unix::fs::symlink(&outside, directory.join(format!("{id}.ttf"))).unwrap();
            assert!(asset_path(&directory, &id).is_err());
            assert_eq!(fs::read(&outside).unwrap(), b"preserve");
            let redirected = temporary.path().join("redirected");
            std::os::unix::fs::symlink(&directory, &redirected).unwrap();
            assert!(check_directory(&redirected).is_err());
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn real_public_font_import_preserves_bytes_and_refuses_id_conflicts() {
        let source = Path::new("/System/Library/Fonts/Supplemental/Courier New.ttf");
        let original = fs::read(source).unwrap();
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path().join("font-assets");
        let id = uuid::Uuid::new_v4().to_string();
        let imported = import_selected_font(&directory, Some(source), &id)
            .unwrap()
            .unwrap();
        assert_eq!(imported.id, id);
        assert_eq!(imported.family, "Courier New");
        assert!(imported.monospace);
        assert!(!imported.cjk);
        assert_eq!(fs::read(&imported.path).unwrap(), original);
        assert_eq!(
            asset_path(&directory, &id).unwrap(),
            Path::new(&imported.path)
        );
        let loaded = imported_metadata(&directory, &id).unwrap();
        assert_eq!(loaded.family, imported.family);
        assert!(import_selected_font(&directory, Some(source), &id).is_err());
        assert_eq!(fs::read(&imported.path).unwrap(), original);
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn system_collection_lists_each_family_once_without_localized_aliases() {
        let mut database = Database::new();
        database
            .load_font_file("/System/Library/Fonts/Supplemental/Songti.ttc")
            .unwrap();
        assert!(database.faces().any(|face| face.families.len() > 1));
        let fonts = system_font_families(&database).unwrap();
        for family in ["Songti SC", "Songti TC"] {
            let matching: Vec<_> = fonts.iter().filter(|font| font.family == family).collect();
            assert_eq!(matching.len(), 1, "{family}");
            assert!(matching[0].cjk && !matching[0].monospace);
        }
        for alias in ["宋体-简", "宋體-簡", "宋体-繁", "宋體-繁"] {
            assert!(fonts.iter().all(|font| font.family != alias), "{alias}");
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn actual_ascii_advances_detect_monospace_without_a_fixed_pitch_metadata_flag() {
        let monaco = "/System/Library/Fonts/Monaco.ttf";
        let mut database = Database::new();
        database.load_font_file(monaco).unwrap();
        assert!(!database.faces().next().unwrap().monospaced);
        let listed = system_font_families(&database).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].monospace);
        let monaco_bytes = fs::read(monaco).unwrap();
        assert!(
            font_metadata(Arc::new(monaco_bytes.clone()))
                .unwrap()
                .monospace
        );
        for (path, monospace) in [
            ("/System/Library/Fonts/Supplemental/Courier New.ttf", true),
            (
                "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
                false,
            ),
        ] {
            let font = font_metadata(Arc::new(fs::read(path).unwrap())).unwrap();
            assert_eq!(font.monospace, monospace, "{path}");
        }
        let bitmap = fs::read("/System/Library/Fonts/Supplemental/NISC18030.ttf").unwrap();
        assert!(!font_characteristics(&bitmap, 0).unwrap().1);

        let mut invalid = monaco_bytes;
        let face = ttf_parser::RawFace::parse(&invalid, 0).unwrap();
        let hhea = face
            .table_records
            .into_iter()
            .find(|record| record.tag == ttf_parser::Tag::from_bytes(b"hhea"))
            .unwrap()
            .offset as usize;
        invalid[hhea + 34..hhea + 36].copy_from_slice(&0_u16.to_be_bytes());
        assert!(font_characteristics(&invalid, 0)
            .unwrap_err()
            .contains("水平度量表损坏"));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn family_flags_describe_the_normal_face_not_the_union_of_unrelated_styles() {
        let mut sources = Database::new();
        sources
            .load_font_file("/System/Library/Fonts/Supplemental/Courier New.ttf")
            .unwrap();
        sources
            .load_font_file("/System/Library/Fonts/Supplemental/Arial Unicode.ttf")
            .unwrap();
        let mono = sources
            .faces()
            .find(|face| face.families[0].0 == "Courier New")
            .unwrap()
            .clone();
        let cjk = sources
            .faces()
            .find(|face| face.families[0].0 == "Arial Unicode MS")
            .unwrap()
            .clone();
        assert!(mono.monospaced);
        assert!(!cjk.monospaced);
        for mono_is_normal in [true, false] {
            let mut mono = mono.clone();
            let mut cjk = cjk.clone();
            for face in [&mut mono, &mut cjk] {
                face.families = vec![(
                    "Shared fixture family".into(),
                    fontdb::Language::English_UnitedStates,
                )];
                face.style = fontdb::Style::Normal;
                face.stretch = fontdb::Stretch::Normal;
            }
            mono.weight = if mono_is_normal {
                fontdb::Weight::NORMAL
            } else {
                fontdb::Weight::BOLD
            };
            cjk.weight = if mono_is_normal {
                fontdb::Weight::BOLD
            } else {
                fontdb::Weight::NORMAL
            };
            let mut database = Database::new();
            database.push_face_info(mono);
            database.push_face_info(cjk);
            let fonts = system_font_families(&database).unwrap();
            assert_eq!(fonts.len(), 1);
            assert_eq!(fonts[0].monospace, mono_is_normal);
            assert_eq!(fonts[0].cjk, !mono_is_normal);
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn unreadable_or_invalid_selected_font_data_is_an_error_not_an_empty_catalog() {
        let mut source = Database::new();
        source
            .load_font_file("/System/Library/Fonts/Supplemental/Courier New.ttf")
            .unwrap();
        let face = source.faces().next().unwrap().clone();
        let temporary = tempfile::tempdir().unwrap();
        let mut missing = face.clone();
        missing.source = fontdb::Source::File(temporary.path().join("missing.ttf"));
        let mut database = Database::new();
        database.push_face_info(missing);
        assert!(system_font_families(&database)
            .unwrap_err()
            .contains("文件已不可用"));
        let mut invalid = face;
        invalid.source = fontdb::Source::Binary(Arc::new(b"invalid font bytes".to_vec()));
        let mut database = Database::new();
        database.push_face_info(invalid);
        assert!(system_font_families(&database)
            .unwrap_err()
            .contains("无法解析字体"));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn real_font_coverage_and_system_families_include_chinese_without_renaming() {
        let cjk_font = Path::new("/System/Library/Fonts/Supplemental/Arial Unicode.ttf");
        let metadata = font_metadata(Arc::new(read_font(cjk_font).unwrap())).unwrap();
        assert!(metadata.cjk);
        let fonts = system_fonts().unwrap();
        assert!(fonts
            .iter()
            .any(|font| font.family == metadata.family && font.cjk));
        assert!(fonts
            .iter()
            .any(|font| font.family == "Courier New" && font.monospace));
        assert!(fonts.windows(2).all(|pair| pair[0].family < pair[1].family));
        let collection = Path::new("/System/Library/Fonts/Supplemental/Songti.ttc");
        assert!(font_metadata(Arc::new(read_font(collection).unwrap()))
            .unwrap_err()
            .contains("TTC"));
    }
}
