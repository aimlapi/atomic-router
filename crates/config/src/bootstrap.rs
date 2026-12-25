//! Path resolution and first-boot bootstrap order (data-shapes §2, D82, D105).

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::schema::{Config, ConfigError, DEFAULT_CONFIG, parse_toml};

/// A loaded boot config with its resolved absolute paths.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedConfig {
    pub config: Config,
    pub config_path: PathBuf,
    pub managed_dir: PathBuf,
    pub database_path: PathBuf,
}

/// Expands `~` and `~/…` against `home` (D82).
pub fn expand_tilde(value: &str, home: &Path) -> PathBuf {
    if value == "~" {
        home.to_path_buf()
    } else if let Some(rest) = value.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(value)
    }
}

/// `~/.atomic-router/config.toml`.
pub fn default_config_path(home: &Path) -> PathBuf {
    home.join(".atomic-router").join("config.toml")
}

/// The effective config path: `--config <path>` if given, else the default (D82, D105).
pub fn effective_config_path(cli_config: Option<&Path>, home: &Path) -> PathBuf {
    match cli_config {
        Some(path) => expand_path(path, home),
        None => default_config_path(home),
    }
}

fn expand_path(path: &Path, home: &Path) -> PathBuf {
    match path.to_str() {
        Some(text) => expand_tilde(text, home),
        None => path.to_path_buf(),
    }
}

/// First-boot config load, in data-shapes §2 order: resolve the effective config path;
/// absent → the embedded default (`config/default.toml`) is parsed and written there
/// (parents created); parse + validate; resolve `managed_dir` and the database path; create
/// `managed_dir`, `plugins/` and `models/`.
pub fn load(cli_config: Option<&Path>, home: &Path) -> Result<ResolvedConfig, ConfigError> {
    let config_path = effective_config_path(cli_config, home);
    let (text, missing) = if config_path.exists() {
        let text = std::fs::read_to_string(&config_path).map_err(|error| {
            ConfigError::file(format!("cannot read {}: {error}", config_path.display()))
        })?;
        (text, false)
    } else {
        (DEFAULT_CONFIG.to_string(), true)
    };
    let config = parse_toml(&text)?;
    if !missing {
        // D199: config.toml can hold `[auth] data_tokens`; keep it 0600 even if an older
        // install created it world-readable.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(0o600));
        }
    }

    let managed_dir = expand_tilde(&config.paths.managed_dir, home);
    let expanded_db = expand_tilde(&config.database.path, home);
    let database_path = if expanded_db.is_absolute() {
        expanded_db
    } else {
        managed_dir.join(expanded_db)
    };

    for dir in [
        managed_dir.clone(),
        managed_dir.join("plugins"),
        managed_dir.join("models"),
    ] {
        std::fs::create_dir_all(&dir).map_err(|error| {
            ConfigError::file(format!("cannot create {}: {error}", dir.display()))
        })?;
        // D199: state directories are private to the user (0700) regardless of the
        // caller's umask.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(
                |error| {
                    ConfigError::file(format!(
                        "cannot set permissions on {}: {error}",
                        dir.display()
                    ))
                },
            )?;
        }
    }

    if missing {
        if let Some(parent) = config_path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                ConfigError::file(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        // Mode 0600: config.toml can hold `[auth] data_tokens` (D136).
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&config_path)
                .and_then(|mut file| file.write_all(DEFAULT_CONFIG.as_bytes()))
                .map_err(|error| {
                    ConfigError::file(format!("cannot write {}: {error}", config_path.display()))
                })?;
            let _ = std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(0o600));
        }
        #[cfg(not(unix))]
        std::fs::write(&config_path, DEFAULT_CONFIG).map_err(|error| {
            ConfigError::file(format!("cannot write {}: {error}", config_path.display()))
        })?;
    }

    Ok(ResolvedConfig {
        config,
        config_path,
        managed_dir,
        database_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_expansion() {
        let home = Path::new("/home/u");
        assert_eq!(expand_tilde("~/x", home), PathBuf::from("/home/u/x"));
        assert_eq!(expand_tilde("~", home), PathBuf::from("/home/u"));
        assert_eq!(expand_tilde("/abs/x", home), PathBuf::from("/abs/x"));
        assert_eq!(expand_tilde("rel", home), PathBuf::from("rel"));
    }

    #[test]
    fn absent_config_writes_the_embedded_default() {
        let home = tempfile::tempdir().unwrap();
        let absent = home.path().join("nested/cfg.toml");
        let resolved = load(Some(&absent), home.path()).unwrap();
        assert!(absent.is_file());
        assert_eq!(std::fs::read_to_string(&absent).unwrap(), DEFAULT_CONFIG);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&absent).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "first-boot config.toml is 0600");
        }
        assert_eq!(resolved.config_path, absent);
        assert_eq!(resolved.managed_dir, home.path().join(".atomic-router"));
        assert_eq!(
            resolved.database_path,
            home.path().join(".atomic-router/router.sqlite3")
        );
        assert!(resolved.managed_dir.join("plugins").is_dir());
        assert!(resolved.managed_dir.join("models").is_dir());
    }

    #[test]
    fn relative_database_resolves_against_managed_dir() {
        let home = tempfile::tempdir().unwrap();
        let config_path = home.path().join("config.toml");
        std::fs::write(
            &config_path,
            "[paths]\nmanaged_dir = \"~/managed\"\n[database]\npath = \"data/router.sqlite3\"\n",
        )
        .unwrap();
        let resolved = load(Some(&config_path), home.path()).unwrap();
        assert_eq!(resolved.managed_dir, home.path().join("managed"));
        assert_eq!(
            resolved.database_path,
            home.path().join("managed/data/router.sqlite3")
        );
    }

    #[test]
    fn existing_config_is_not_overwritten() {
        let home = tempfile::tempdir().unwrap();
        let config_path = home.path().join("config.toml");
        std::fs::write(&config_path, "[telemetry]\nretention_days = 1\n").unwrap();
        let resolved = load(Some(&config_path), home.path()).unwrap();
        assert_eq!(resolved.config.telemetry.retention_days, 1);
        assert_eq!(
            std::fs::read_to_string(&config_path).unwrap(),
            "[telemetry]\nretention_days = 1\n"
        );
    }
}
