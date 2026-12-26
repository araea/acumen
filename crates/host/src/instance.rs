use crate::util::{FileLock, ensure_dir, random_hex};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Instance {
    pub root: PathBuf,
    pub dev: bool,
}

impl Instance {
    pub fn resolve(explicit: Option<&str>) -> Result<Self, String> {
        let dev = crate::util::env_var("ACUMEN_DEV").ok().as_deref() == Some("1");
        let root = if let Some(path) = explicit {
            PathBuf::from(path)
        } else if let Ok(home) = crate::util::env_var("ACUMEN_HOME") {
            PathBuf::from(home)
        } else {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            let clean = PathBuf::from(&home).join(".local/share/acumen");
            if !clean.exists() {
                let old = PathBuf::from(&home).join(".local/share/acumen2");
                if old.exists() { old } else { clean }
            } else {
                clean
            }
        };
        Ok(Self { root, dev })
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.toml")
    }
    pub fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }
    pub fn db_path(&self) -> PathBuf {
        let clean = self.data_dir().join("acumen.db");
        if !clean.exists() {
            let old = self.data_dir().join("acumen2.db");
            if old.exists() {
                return old;
            }
        }
        clean
    }

    /// 在宿主进程尚未打开数据库时调用：把旧库文件名无损原子改名为 acumen.db（含 WAL/SHM）。
    /// 目标文件已存在时不覆盖，确保可回退旧二进制时仍能找到数据（回退时也会把 acumen.db 留在原处由运维按需恢复）。
    pub fn migrate_db_filename(&self) {
        let data = self.data_dir();
        let clean = data.join("acumen.db");
        let old = data.join("acumen2.db");
        if clean.exists() || !old.exists() {
            return;
        }
        if std::fs::rename(&old, &clean).is_ok() {
            for suffix in ["-wal", "-shm"] {
                let o = data.join(format!("acumen2.db{suffix}"));
                let n = data.join(format!("acumen.db{suffix}"));
                if o.exists() && !n.exists() {
                    let _ = std::fs::rename(o, n);
                }
            }
        }
    }
    pub fn packages_dir(&self) -> PathBuf {
        self.root.join("packages")
    }
    pub fn resources_dir(&self) -> PathBuf {
        self.root.join("resources")
    }
    pub fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }
    pub fn migration_dir(&self) -> PathBuf {
        self.root.join("migration")
    }
    pub fn run_dir(&self) -> PathBuf {
        self.root.join("run")
    }
    pub fn trust_dir(&self) -> PathBuf {
        self.root.join("trust")
    }
    pub fn plugin_data_dir(&self, feature: &str) -> PathBuf {
        self.data_dir().join("plugins").join(feature)
    }

    pub fn init(&self) -> Result<(), String> {
        self.migrate_db_filename();
        for dir in [
            self.data_dir(),
            self.packages_dir(),
            self.resources_dir(),
            self.state_dir(),
            self.logs_dir(),
            self.backups_dir(),
            self.migration_dir(),
            self.run_dir(),
            self.trust_dir(),
            self.data_dir().join("plugins"),
        ] {
            ensure_dir(&dir).map_err(|e| format!("create dir {}: {e}", dir.display()))?;
        }
        let id_path = self.state_dir().join("instance-id");
        if !id_path.exists() {
            crate::util::atomic_write(&id_path, random_hex(16).as_bytes(), 0o600)
                .map_err(|e| format!("write instance id: {e}"))?;
        }
        Ok(())
    }

    pub fn lock(&self) -> Result<FileLock, String> {
        ensure_dir(&self.run_dir()).map_err(|e| e.to_string())?;
        FileLock::acquire(&self.run_dir().join("instance.lock"))
            .map_err(|e| format!("lock instance: {e}"))
    }

    pub fn instance_id(&self) -> String {
        std::fs::read_to_string(self.state_dir().join("instance-id"))
            .unwrap_or_default()
            .trim()
            .to_string()
    }
}
