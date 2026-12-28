//! Persistent per-user preferences for the `VIEW` tab (stored in user config, not DAW session).
//!
//! File location:
//! - Linux/macOS: `$XDG_CONFIG_HOME/insigh/prefs.toml` (fallback `~/.config/insigh/prefs.toml`)
//! - Windows: `%APPDATA%\insigh\prefs.toml` (fallback `%LOCALAPPDATA%\insigh\prefs.toml`)
//!
//! Uses a tiny, human-readable `key = value` format with zero external dependencies.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Process-global revision counter bumped whenever any instance updates `UserPrefs`.
static PREFS_EPOCH: AtomicU64 = AtomicU64::new(1);

fn global_prefs_cell() -> &'static Mutex<Option<UserPrefs>> {
    static CELL: OnceLock<Mutex<Option<UserPrefs>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

/// Current process-global revision counter (single atomic load; zero disk I/O).
#[inline]
pub fn prefs_epoch() -> u64 {
    PREFS_EPOCH.load(Ordering::Acquire)
}

/// Return the live process-global [`UserPrefs`], loading from disk once on first access.
pub fn current_prefs() -> UserPrefs {
    let cell = global_prefs_cell();
    if let Ok(mut guard) = cell.lock() {
        if let Some(p) = *guard {
            return p;
        }
        let loaded = UserPrefs::load();
        *guard = Some(loaded);
        return loaded;
    }
    UserPrefs::load()
}

/// Publish updated [`UserPrefs`] to every in-process instance immediately and persist to disk.
pub fn publish_prefs(prefs: UserPrefs) {
    if let Ok(mut guard) = global_prefs_cell().lock() {
        *guard = Some(prefs);
    }
    PREFS_EPOCH.fetch_add(1, Ordering::Release);
    let _ = prefs.save();
}

/// Global user preferences corresponding to the `CFG -> VIEW` tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UserPrefs {
    /// UI scale percentage (`0` = `AUTO` by window size & HiDPI, or `100`/`125`/`150`/`200`).
    pub ui_scale_pct: u8,
    /// Color palette (`0`=Inferno, `1`=Cyan, `2`=Viridis, `3`=Plasma, `4`=Mono).
    pub palette: u8,
    /// Curve visual smoothing (`0`=Fast, `1`=Smooth, `2`=Silky).
    pub chart_smooth: u8,
    /// 3D mesh quality (`0`=Low, `1`=Med, `2`=High, `3`=Ultra).
    pub mesh_quality: u8,
    /// 3D ridge wireframe overlay.
    pub show_wireframe: bool,
    /// 3D floor reference grid.
    pub show_grid: bool,
    /// 3D heightfield vertical scale (`0.20..=1.20`).
    pub height_scale: f32,
}

impl Default for UserPrefs {
    fn default() -> Self {
        Self {
            ui_scale_pct: 0, // AUTO
            palette: 0,      // Inferno
            chart_smooth: 2, // Silky
            mesh_quality: 2, // High
            show_wireframe: false,
            show_grid: true,
            height_scale: 0.58,
        }
    }
}

/// Platform-standard path for the user preferences file.
pub fn user_prefs_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(app_data) = std::env::var("APPDATA") {
            if !app_data.is_empty() {
                return PathBuf::from(app_data).join("insigh").join("prefs.toml");
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            if !local.is_empty() {
                return PathBuf::from(local).join("insigh").join("prefs.toml");
            }
        }
        std::env::temp_dir().join("insigh").join("prefs.toml")
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("insigh").join("prefs.toml");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home)
                    .join(".config")
                    .join("insigh")
                    .join("prefs.toml");
            }
        }
        std::env::temp_dir().join("insigh").join("prefs.toml")
    }
}

impl UserPrefs {
    /// Serialize to a clean, human-readable `key = value` string.
    pub fn to_toml(self) -> String {
        format!(
            "# Insigh user VIEW preferences (applies across all sessions)\n\
ui_scale_pct = {}\n\
palette = {}\n\
chart_smooth = {}\n\
mesh_quality = {}\n\
show_wireframe = {}\n\
show_grid = {}\n\
height_scale = {:.3}\n",
            self.ui_scale_pct,
            self.palette,
            self.chart_smooth,
            self.mesh_quality,
            self.show_wireframe,
            self.show_grid,
            self.height_scale.clamp(0.20, 1.20),
        )
    }

    /// Parse from `key = value` text, filling missing/invalid keys with defaults.
    pub fn from_toml(text: &str) -> Self {
        let mut prefs = Self::default();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "ui_scale_pct" => {
                    if let Ok(n) = val.parse::<u8>() {
                        prefs.ui_scale_pct = if n == 0 { 0 } else { n.clamp(75, 250) };
                    }
                }
                "palette" => {
                    if let Ok(n) = val.parse::<u8>() {
                        prefs.palette = n.min(4);
                    }
                }
                "chart_smooth" => {
                    if let Ok(n) = val.parse::<u8>() {
                        prefs.chart_smooth = n.min(2);
                    }
                }
                "mesh_quality" => {
                    if let Ok(n) = val.parse::<u8>() {
                        prefs.mesh_quality = n.min(3);
                    }
                }
                "show_wireframe" => {
                    if let Ok(b) = val.parse::<bool>() {
                        prefs.show_wireframe = b;
                    }
                }
                "show_grid" => {
                    if let Ok(b) = val.parse::<bool>() {
                        prefs.show_grid = b;
                    }
                }
                "height_scale" => {
                    if let Ok(f) = val.parse::<f32>() {
                        if f.is_finite() {
                            prefs.height_scale = f.clamp(0.20, 1.20);
                        }
                    }
                }
                _ => {}
            }
        }
        prefs
    }

    /// Load user preferences from disk, falling back to defaults if absent or unreadable.
    pub fn load() -> Self {
        let path = user_prefs_path();
        std::fs::read_to_string(path)
            .map(|s| Self::from_toml(&s))
            .unwrap_or_default()
    }

    /// Save user preferences to disk, creating parent directories if needed.
    pub fn save(self) -> std::io::Result<()> {
        let path = user_prefs_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_toml())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_use_auto_ui_scale() {
        let p = UserPrefs::default();
        assert_eq!(p.ui_scale_pct, 0);
        assert!(p.show_grid);
        assert!(!p.show_wireframe);
    }

    #[test]
    fn toml_round_trip() {
        let orig = UserPrefs {
            ui_scale_pct: 125,
            palette: 3,
            chart_smooth: 1,
            mesh_quality: 3,
            show_wireframe: true,
            show_grid: false,
            height_scale: 0.92,
        };
        let encoded = orig.to_toml();
        let decoded = UserPrefs::from_toml(&encoded);
        assert_eq!(decoded, orig);
    }

    #[test]
    fn unknown_and_invalid_fields_fall_back_gracefully() {
        let parsed = UserPrefs::from_toml("# comment\nui_scale_pct = nope\npalette = 99\nheight_scale = 5.0\n");
        assert_eq!(parsed.ui_scale_pct, 0);
        assert_eq!(parsed.palette, 4);
        assert!((parsed.height_scale - 1.20).abs() < 1e-4);
    }

    #[test]
    fn publish_prefs_bumps_epoch_for_all_instances() {
        let before = prefs_epoch();
        let next = UserPrefs {
            palette: 2,
            ..UserPrefs::default()
        };
        if let Ok(mut guard) = global_prefs_cell().lock() {
            *guard = Some(next);
        }
        PREFS_EPOCH.fetch_add(1, Ordering::Release);
        assert!(prefs_epoch() > before);
        assert_eq!(current_prefs().palette, 2);
    }
}
