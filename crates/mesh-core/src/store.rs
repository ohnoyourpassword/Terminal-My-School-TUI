use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::session::Session;

/// Файловое хранилище сессии.
///
/// Каталог по умолчанию: `$XDG_DATA_HOME/mesh-cli` (обычно
/// `~/.local/share/mesh-cli`). Переопределяется переменной `MESH_CLI_HOME`.
#[derive(Debug, Clone)]
pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn open() -> Result<Self> {
        let dir = match std::env::var_os("MESH_CLI_HOME") {
            Some(value) => PathBuf::from(value),
            None => dirs::data_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("mesh-cli"),
        };
        fs::create_dir_all(&dir)?;
        restrict(&dir, 0o700)?;
        Ok(Self {
            path: dir.join("session.json"),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Option<Session>> {
        if !self.path.exists() {
            return Ok(None);
        }
        let raw = fs::read(&self.path)?;
        let session = serde_json::from_slice(&raw).map_err(|e| {
            Error::Decode(format!(
                "файл сессии {} повреждён: {e}. Удалите его или выполните `mesh logout`",
                self.path.display()
            ))
        })?;
        Ok(Some(session))
    }

    pub fn save(&self, session: &Session) -> Result<()> {
        let data = serde_json::to_vec_pretty(session)?;
        let tmp = self.path.with_extension("json.tmp");
        {
            let mut file = fs::File::create(&tmp)?;
            restrict_file(&file)?;
            file.write_all(&data)?;
            file.sync_all()?;
        }
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn clear(&self) -> Result<()> {
        if self.path.exists() {
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

#[cfg(unix)]
fn restrict(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn restrict_file(file: &fs::File) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_file(_file: &fs::File) -> Result<()> {
    Ok(())
}
