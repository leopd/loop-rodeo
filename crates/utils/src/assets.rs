use directories::ProjectDirs;
use rust_embed::RustEmbed;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Overrides [`asset_dir`] (config, database, profiles). Tests and the
/// end-to-end harness point it at a temporary directory so they never touch a
/// real install.
pub const ASSET_DIR_ENV: &str = "VK_ASSET_DIR";

pub fn asset_dir() -> std::path::PathBuf {
    let path = if let Some(dir) = std::env::var_os(ASSET_DIR_ENV).filter(|d| !d.is_empty()) {
        std::path::PathBuf::from(dir)
    } else if cfg!(debug_assertions) {
        std::path::PathBuf::from(PROJECT_ROOT).join("../../dev_assets")
    } else {
        ProjectDirs::from("ai", "bloop", "vibe-kanban")
            .expect("OS didn't give us a home directory")
            .data_dir()
            .to_path_buf()
    };

    // Ensure the directory exists
    if !path.exists() {
        std::fs::create_dir_all(&path).expect("Failed to create asset directory");
    }

    path
    // ✔ macOS → ~/Library/Application Support/MyApp
    // ✔ Linux → ~/.local/share/myapp   (respects XDG_DATA_HOME)
    // ✔ Windows → %APPDATA%\Example\MyApp
}

pub fn config_path() -> std::path::PathBuf {
    asset_dir().join("config.json")
}

pub fn profiles_path() -> std::path::PathBuf {
    asset_dir().join("profiles.json")
}

/// Cached results of runtime model discovery, so the model list is available at
/// startup without re-probing every agent.
pub fn models_cache_path() -> std::path::PathBuf {
    asset_dir().join("models_cache.json")
}

pub fn credentials_path() -> std::path::PathBuf {
    asset_dir().join("credentials.json")
}

#[derive(RustEmbed)]
#[folder = "../../assets/sounds"]
pub struct SoundAssets;

#[derive(RustEmbed)]
#[folder = "../../assets/scripts"]
pub struct ScriptAssets;
