use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[cfg(windows)]
use tracing_subscriber::fmt::MakeWriter;

#[cfg(windows)]
pub(crate) const MAX_LOG_SIZE: u64 = 10 * 1024 * 1024;
#[cfg(windows)]
pub(crate) const MAX_LOG_FILES: usize = 5;

#[derive(Clone)]
pub(crate) struct RotatingWriter {
    inner: Arc<Mutex<RotatingFile>>,
}

struct RotatingFile {
    dir: PathBuf,
    base_name: String,
    max_size: u64,
    max_files: usize,
    file: Option<File>,
    size: u64,
}

impl RotatingWriter {
    pub(crate) fn new(
        dir: PathBuf,
        base_name: impl Into<String>,
        max_size: u64,
        max_files: usize,
    ) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let base_name = base_name.into();
        let active_path = dir.join(&base_name);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&active_path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            inner: Arc::new(Mutex::new(RotatingFile {
                dir,
                base_name,
                max_size,
                max_files: max_files.max(1),
                file: Some(file),
                size,
            })),
        })
    }
}

impl RotatingFile {
    fn active_path(&self) -> PathBuf {
        self.dir.join(&self.base_name)
    }

    fn rotated_path(&self, index: usize) -> PathBuf {
        self.dir.join(format!("{}.{index}", self.base_name))
    }

    fn rotate(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            let _ = file.flush();
        }
        let max_backups = self.max_files.saturating_sub(1);
        if max_backups > 0 {
            let oldest = self.rotated_path(max_backups);
            remove_if_exists(&oldest)?;
            for index in (1..max_backups).rev() {
                let from = self.rotated_path(index);
                let to = self.rotated_path(index + 1);
                if from.exists() {
                    fs::rename(&from, &to)?;
                }
            }
            let active = self.active_path();
            if active.exists() {
                fs::rename(&active, self.rotated_path(1))?;
            }
        } else {
            remove_if_exists(&self.active_path())?;
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(self.active_path())?;
        self.file = Some(file);
        self.size = 0;
        Ok(())
    }

    fn write_bytes(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.size > 0 && self.size.saturating_add(buf.len() as u64) > self.max_size {
            self.rotate()?;
        }
        if self.file.is_none() {
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.active_path())?;
            self.size = file.metadata()?.len();
            self.file = Some(file);
        }
        let written = self.file.as_mut().expect("日志文件已打开").write(buf)?;
        self.size = self.size.saturating_add(written as u64);
        Ok(written)
    }

    fn flush_file(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.as_mut() {
            file.flush()?;
        }
        Ok(())
    }
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) struct RotatingGuard {
    inner: Arc<Mutex<RotatingFile>>,
}

impl Write for RotatingGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.lock().unwrap().write_bytes(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.lock().unwrap().flush_file()
    }
}

#[cfg(windows)]
impl<'a> MakeWriter<'a> for RotatingWriter {
    type Writer = RotatingGuard;

    fn make_writer(&'a self) -> Self::Writer {
        RotatingGuard {
            inner: Arc::clone(&self.inner),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_at_size_limit_and_retains_at_most_five_files() {
        let dir = tempfile::tempdir().unwrap();
        let writer = RotatingWriter::new(dir.path().to_path_buf(), "agent.log", 20, 5).unwrap();
        for index in 0..8 {
            let mut handle = RotatingGuard {
                inner: Arc::clone(&writer.inner),
            };
            writeln!(handle, "entry-{index:02}-payload").unwrap();
            handle.flush().unwrap();
        }
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "agent.log",
                "agent.log.1",
                "agent.log.2",
                "agent.log.3",
                "agent.log.4",
            ]
        );
        assert!(fs::read_to_string(dir.path().join("agent.log"))
            .unwrap()
            .contains("entry-07"));
        assert!(fs::read_to_string(dir.path().join("agent.log.4"))
            .unwrap()
            .contains("entry-03"));
    }
}
