use super::*;

use flate2::bufread::GzDecoder;
use sha2::{Digest, Sha256};
use std::io::{self, Cursor, Read, Write};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const EXTRACTED_LIMIT: u64 = 50_000_000;

pub(super) enum ArchiveError {
    Invalid(&'static str),
    Io(io::Error),
}

impl From<io::Error> for ArchiveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub(super) fn extract(name: &str, bytes: &[u8], root: &Path) -> Result<(), ArchiveError> {
    let name = name.to_ascii_lowercase();
    let mut remaining = EXTRACTED_LIMIT;
    if name.ends_with(".zip") && bytes.starts_with(b"PK\x03\x04") {
        let mut archive = ZipArchive::new(Cursor::new(bytes))
            .map_err(|_| ArchiveError::Invalid("ZIP 格式无效"))?;
        let mut central = archive.central_directory_start() as usize;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|_| ArchiveError::Invalid("ZIP 条目无效、不受支持或已加密"))?;
            // ZIP 库按名称索引条目，检查中央目录连续性以发现被重名条目覆盖的记录。
            let invalid = || ArchiveError::Invalid("ZIP 条目重复或本地标头无效");
            let central_header = bytes.get(central..).ok_or_else(invalid)?;
            if entry.central_header_start() != central as u64
                || central_header.len() < 46
                || !central_header.starts_with(b"PK\x01\x02")
                || zip_word(central_header, 8) & 0x2041 != 0
            {
                return Err(invalid());
            }
            central += 46
                + [28, 30, 32]
                    .into_iter()
                    .map(|offset| zip_word(central_header, offset))
                    .sum::<usize>();
            let local = bytes
                .get(entry.header_start() as usize..)
                .ok_or_else(invalid)?;
            if local.len() < 30
                || !local.starts_with(b"PK\x03\x04")
                || zip_word(local, 6) & 0x2041 != 0
                || local.get(30..30 + zip_word(local, 26)) != Some(entry.name_raw())
            {
                return Err(invalid());
            }
            let directory = entry.is_dir();
            let mode = entry.unix_mode().unwrap_or(0) & 0o170000;
            if entry.encrypted()
                || (mode != 0 && mode != if directory { 0o040000 } else { 0o100000 })
            {
                return Err(ArchiveError::Invalid("ZIP 条目已加密或不是普通文件或目录"));
            }
            let path = std::str::from_utf8(entry.name_raw())
                .map_err(|_| ArchiveError::Invalid("ZIP 路径须使用 UTF-8"))?;
            let path = entry_path(root, path, directory)?;
            write_entry(&path, directory, &mut entry, &mut remaining)?;
        }
        if bytes
            .get(central..)
            .is_some_and(|tail| tail.starts_with(b"PK\x01\x02"))
        {
            return Err(ArchiveError::Invalid("ZIP 条目重复"));
        }
    } else if name.ends_with(".tar.gz") && bytes.starts_with(b"\x1f\x8b") {
        let mut archive = tar::Archive::new(GzDecoder::new(Cursor::new(bytes)));
        let entries = archive
            .entries()
            .map_err(|_| ArchiveError::Invalid("TAR 格式无效"))?;
        for entry in entries.raw(true) {
            let mut entry = entry.map_err(|_| ArchiveError::Invalid("TAR 条目无效"))?;
            let kind = entry.header().entry_type();
            let directory = kind.is_dir();
            if !directory && !kind.is_file() {
                return Err(ArchiveError::Invalid("TAR 条目不是普通文件或目录"));
            }
            if directory && entry.size() != 0 {
                return Err(ArchiveError::Invalid("TAR 目录条目含有数据"));
            }
            let path = entry.path_bytes();
            let path = std::str::from_utf8(&path)
                .map_err(|_| ArchiveError::Invalid("TAR 路径须使用 UTF-8"))?;
            let path = entry_path(root, path, directory)?;
            write_entry(&path, directory, &mut entry, &mut remaining)?;
        }
        // 消费结束块与填充并验证 gzip 校验和，限制填充数据的读取量。
        let mut decoder = archive.into_inner();
        let mut padding = [0; 8192];
        let mut remaining_padding = EXTRACTED_LIMIT;
        loop {
            let count = decoder
                .read(&mut padding)
                .map_err(|_| ArchiveError::Invalid("gzip 校验失败"))?;
            if count == 0 {
                break;
            }
            if padding[..count].iter().any(|byte| *byte != 0) || count as u64 > remaining_padding {
                return Err(ArchiveError::Invalid("TAR 结束块后有无效数据"));
            }
            remaining_padding -= count as u64;
        }
        if decoder.into_inner().position() != bytes.len() as u64 {
            return Err(ArchiveError::Invalid("gzip 数据后有多余内容"));
        }
    } else {
        return Err(ArchiveError::Invalid("压缩包格式与扩展名不符"));
    }
    Ok(())
}

fn zip_word(header: &[u8], offset: usize) -> usize {
    usize::from(u16::from_le_bytes(
        header[offset..offset + 2].try_into().unwrap(),
    ))
}

pub(super) fn safe_segment(segment: &str) -> bool {
    if segment.len() > 255
        || !path_segment(segment)
        || segment
            .chars()
            .any(|c| c.is_control() || "<>\"|?*".contains(c))
    {
        return false;
    }
    let stem = segment
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit()
                || matches!(suffix, "¹" | "²" | "³")
        })
    })
}

fn entry_path(root: &Path, name: &str, directory: bool) -> Result<PathBuf, ArchiveError> {
    let name = if directory {
        name.strip_suffix('/').unwrap_or(name)
    } else {
        name
    };
    let mut path = root.to_owned();
    for segment in name.split('/') {
        if !safe_segment(segment)
            || ["theme.json", "settings.json"]
                .iter()
                .any(|reserved| segment.eq_ignore_ascii_case(reserved) && segment != *reserved)
        {
            return Err(ArchiveError::Invalid("压缩包含有不安全的路径"));
        }
        path.push(segment);
    }
    Ok(path)
}

fn write_entry(
    path: &Path,
    directory: bool,
    reader: &mut impl Read,
    remaining: &mut u64,
) -> Result<(), ArchiveError> {
    let mut buffer = [0; 8192];
    if directory {
        return if reader
            .read(&mut buffer[..1])
            .map_err(|_| ArchiveError::Invalid("无法解压主题文件"))?
            == 0
        {
            create_directory(path)
        } else {
            Err(ArchiveError::Invalid("目录条目含有数据"))
        };
    }
    create_directory(path.parent().unwrap())?;
    let mut file = fs::File::create_new(path).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            ArchiveError::Invalid("压缩包内路径重复")
        } else {
            error.into()
        }
    })?;
    loop {
        let max_read = (*remaining + 1).min(buffer.len() as u64) as usize;
        let count = reader
            .read(&mut buffer[..max_read])
            .map_err(|_| ArchiveError::Invalid("无法解压主题文件"))?;
        if count == 0 {
            return Ok(());
        }
        if count as u64 > *remaining {
            return Err(ArchiveError::Invalid("解压后主题包超过 50 MB"));
        }
        file.write_all(&buffer[..count])?;
        *remaining -= count as u64;
    }
}

fn create_directory(path: &Path) -> Result<(), ArchiveError> {
    fs::create_dir_all(path).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory => {
            ArchiveError::Invalid("文件与目录路径冲突")
        }
        _ => error.into(),
    })
}

fn files(root: &Path) -> StorageResult<Vec<String>> {
    let mut files = Vec::new();
    let mut folders = vec![(root.to_owned(), String::new())];
    while let Some((directory, prefix)) = folders.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "主题路径不是 UTF-8")?;
            let path = format!("{prefix}{name}");
            let kind = entry.file_type()?;
            if kind.is_dir() {
                folders.push((entry.path(), format!("{path}/")));
            } else if kind.is_file() {
                files.push(path);
            } else {
                return Err("主题目录含有非普通文件".into());
            }
        }
    }
    files.sort_unstable();
    Ok(files)
}

pub(super) fn content_hash(root: &Path) -> StorageResult<[u8; 32]> {
    let mut digest = Sha256::new();
    for name in files(root)? {
        let mut file = fs::File::open(root.join(&name))?;
        digest.update((name.len() as u64).to_be_bytes());
        digest.update(name.as_bytes());
        digest.update(file.metadata()?.len().to_be_bytes());
        let mut buffer = [0; 8192];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
        }
    }
    Ok(digest.finalize().into())
}

pub(super) fn export_zip(
    root: Option<&Path>,
    builtin_zip: &[u8],
    settings: Option<&Map<String, Value>>,
) -> StorageResult<Vec<u8>> {
    if root.is_none() && settings.is_none() {
        return Ok(builtin_zip.to_vec());
    }
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    if let Some(root) = root {
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for name in files(root)? {
            if name == "settings.json" {
                continue;
            }
            let mut file = fs::File::open(root.join(&name))?;
            writer.start_file(name, options)?;
            io::copy(&mut file, &mut writer)?;
        }
    } else {
        let mut archive = ZipArchive::new(Cursor::new(builtin_zip))?;
        for index in 0..archive.len() {
            writer.raw_copy_file(archive.by_index_raw(index)?)?;
        }
    }
    if let Some(settings) = settings {
        writer.start_file("settings.json", SimpleFileOptions::default())?;
        serde_json::to_writer(&mut writer, settings)?;
    }
    Ok(writer.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extraction_reads_only_one_byte_past_the_remaining_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("large");
        let mut reader = Cursor::new(vec![0; 80_000]);
        let mut remaining = 10_000;
        assert!(matches!(
            write_entry(&path, false, &mut reader, &mut remaining),
            Err(ArchiveError::Invalid("解压后主题包超过 50 MB"))
        ));
        assert_eq!(reader.position(), 10_001);
        assert_eq!(fs::metadata(path).unwrap().len(), 8192);
    }
}
