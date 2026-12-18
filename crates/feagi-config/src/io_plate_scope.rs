// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Current IO plate reservation scope.
//!
//! A plate reservation stores the scope in which it was made. FEAGI holds one current scope per
//! process; on genome load, reservations from a different scope are dropped as Unassigned.
//! The scope is an opaque string.

use crate::types::FeagiConfig;
use std::path::Path;
use uuid::Uuid;

/// File under `system.data_dir` holding the persisted installation id (UUIDv7 text).
pub const INSTALLATION_ID_FILE: &str = "io_plate_installation_id";

/// Resolve the current scope: `agent.io_plate_reservation_scope` when configured (config file or
/// `FEAGI_IO_PLATE_RESERVATION_SCOPE`), otherwise the persisted installation id under
/// `system.data_dir`. Returns `None` (every reservation then fails open to Unassigned) when
/// neither is available; the caller logs one warning.
pub fn resolve_io_plate_reservation_scope(config: &FeagiConfig) -> Option<String> {
    if let Some(scope) = config
        .agent
        .io_plate_reservation_scope
        .as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return Some(scope.to_string());
    }
    read_or_create_installation_id(&config.system.data_dir)
}

/// Read the installation id from `data_dir`, creating it when absent. `None` when `data_dir` is
/// empty or the file cannot be read or written.
pub fn read_or_create_installation_id(data_dir: &Path) -> Option<String> {
    if data_dir.as_os_str().is_empty() {
        return None;
    }
    let path = data_dir.join(INSTALLATION_ID_FILE);
    if let Ok(text) = std::fs::read_to_string(&path) {
        let id = text.trim();
        if Uuid::parse_str(id).is_ok() {
            return Some(id.to_string());
        }
    }
    let id = Uuid::now_v7().to_string();
    std::fs::create_dir_all(data_dir).ok()?;
    std::fs::write(&path, &id).ok()?;
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_with_dir(dir: &Path) -> FeagiConfig {
        let mut c = FeagiConfig::default();
        c.system.data_dir = dir.to_path_buf();
        c
    }

    #[test]
    fn installation_id_is_stable_per_data_dir_and_uuid_v7() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let first = resolve_io_plate_reservation_scope(&config_with_dir(a.path())).unwrap();
        let second = resolve_io_plate_reservation_scope(&config_with_dir(a.path())).unwrap();
        let other = resolve_io_plate_reservation_scope(&config_with_dir(b.path())).unwrap();
        assert_eq!(first, second);
        assert_ne!(first, other);
        assert_eq!(Uuid::parse_str(&first).unwrap().get_version_num(), 7);
        let file = std::fs::read_to_string(a.path().join(INSTALLATION_ID_FILE)).unwrap();
        assert_eq!(file.trim(), first);
    }

    #[test]
    fn configured_scope_wins_and_empty_data_dir_gives_none() {
        let mut c = FeagiConfig::default();
        assert_eq!(resolve_io_plate_reservation_scope(&c), None);
        c.agent.io_plate_reservation_scope = Some("host-scope".to_string());
        assert_eq!(
            resolve_io_plate_reservation_scope(&c).as_deref(),
            Some("host-scope")
        );
    }

    #[test]
    fn env_override_sets_scope() {
        let mut c = FeagiConfig::default();
        std::env::set_var("FEAGI_IO_PLATE_RESERVATION_SCOPE", "env-scope");
        crate::apply_environment_overrides(&mut c);
        std::env::remove_var("FEAGI_IO_PLATE_RESERVATION_SCOPE");
        assert_eq!(
            resolve_io_plate_reservation_scope(&c).as_deref(),
            Some("env-scope")
        );
    }
}
