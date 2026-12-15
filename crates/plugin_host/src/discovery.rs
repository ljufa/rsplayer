//! Finding plugins: every directory in the plugins directories that holds
//! a `plugin.toml`.
//!
//! There can be several plugins directories (the user's,
//! and a system one for plugins from distribution packages); a plugin in an
//! earlier one hides the plugin with the same directory name in later ones,
//! so a copy installed by hand overrides the packaged one.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use log::info;

use rsplayer_plugin_api::{API_VERSION, Capability, Manifest};

pub const MANIFEST_FILE: &str = "plugin.toml";

/// A plugin directory and what was found in it.
#[derive(Debug)]
pub struct Discovered {
    pub dir: PathBuf,
    /// The directory name.
    pub dir_name: String,
    /// The manifest and the executable's path, or why the plugin cannot run.
    pub plugin: Result<(Manifest, PathBuf), String>,
}

/// The plugins in `plugins_dir`, sorted by directory name. A missing
/// directory has none.
#[must_use]
pub fn discover(plugins_dir: &Path) -> Vec<Discovered> {
    let Ok(entries) = std::fs::read_dir(plugins_dir) else {
        return Vec::new();
    };
    let mut found: Vec<Discovered> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let dir = e.path();
            let dir_name = e.file_name().to_string_lossy().into_owned();
            let plugin = load(&dir, &dir_name);
            Discovered { dir, dir_name, plugin }
        })
        .collect();
    found.sort_by(|a, b| a.dir_name.cmp(&b.dir_name));
    found
}

/// The plugins in `plugins_dirs`, sorted by directory name. For a
/// directory name found in several of them, the first one's.
#[must_use]
pub fn discover_all(plugins_dirs: &[PathBuf]) -> Vec<Discovered> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for plugins_dir in plugins_dirs {
        for plugin in discover(plugins_dir) {
            if seen.insert(plugin.dir_name.clone()) {
                found.push(plugin);
            } else {
                info!("Plugin in {} is hidden by one with the same name in an earlier directory", plugin.dir.display());
            }
        }
    }
    found.sort_by(|a, b| a.dir_name.cmp(&b.dir_name));
    found
}

fn load(dir: &Path, dir_name: &str) -> Result<(Manifest, PathBuf), String> {
    let text = std::fs::read_to_string(dir.join(MANIFEST_FILE)).map_err(|e| format!("cannot read {MANIFEST_FILE}: {e}"))?;
    let manifest: Manifest = toml::from_str(&text).map_err(|e| format!("invalid {MANIFEST_FILE}: {e}"))?;
    check(&manifest, dir_name)?;
    let executable = dir.join(manifest.executable.for_current_os());
    // The executable must stay inside the plugin's directory.
    let inside = executable
        .canonicalize()
        .ok()
        .zip(dir.canonicalize().ok())
        .is_some_and(|(exe, dir)| exe.starts_with(dir) && exe.is_file());
    if !inside {
        return Err(format!(
            "executable {} not found in the plugin's directory",
            manifest.executable.for_current_os()
        ));
    }
    Ok((manifest, executable))
}

fn check(manifest: &Manifest, dir_name: &str) -> Result<(), String> {
    if !Manifest::valid_id(&manifest.id) {
        return Err(format!("invalid id {:?}", manifest.id));
    }
    if manifest.id != dir_name {
        return Err(format!("id {:?} differs from its directory name", manifest.id));
    }
    if manifest.api_version != API_VERSION {
        return Err(format!(
            "needs plugin API version {}, this RSPlayer has {API_VERSION}",
            manifest.api_version
        ));
    }
    if manifest.capabilities.contains(&Capability::Unknown) {
        return Err("needs a capability this RSPlayer does not have; a newer RSPlayer may run it".to_string());
    }
    if manifest.capabilities.is_empty() {
        return Err("declares no capabilities".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str, extra: &str) -> String {
        format!(
            "id = \"{id}\"\nname = \"N\"\nversion = \"1\"\napi_version = {API_VERSION}\n\
             capabilities = [\"event_listener\"]\n{extra}\n[executable]\ndefault = \"run\"\n"
        )
    }

    fn plugin(root: &Path, dir: &str, toml: &str, with_exe: bool) {
        let dir = root.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), toml).unwrap();
        if with_exe {
            std::fs::write(dir.join("run"), "").unwrap();
        }
    }

    #[test]
    fn finds_valid_plugins_and_explains_broken_ones() {
        let root = tempfile::tempdir().unwrap();
        plugin(root.path(), "good", &manifest("good", ""), true);
        plugin(root.path(), "no-exe", &manifest("no-exe", ""), false);
        plugin(root.path(), "renamed", &manifest("other", ""), true);
        plugin(
            root.path(),
            "future",
            &manifest("future", "").replace("[\"event_listener\"]", "[\"event_listener\", \"teleport\"]"),
            true,
        );
        plugin(
            root.path(),
            "old-api",
            &manifest("old-api", "").replace(&format!("api_version = {API_VERSION}"), "api_version = 0"),
            true,
        );
        plugin(root.path(), "garbage", "not toml [", true);
        std::fs::create_dir_all(root.path().join("empty")).unwrap();
        std::fs::write(root.path().join("stray-file"), "").unwrap();

        let found = discover(root.path());
        let names: Vec<&str> = found.iter().map(|d| d.dir_name.as_str()).collect();
        assert_eq!(names, ["empty", "future", "garbage", "good", "no-exe", "old-api", "renamed"]);
        let error = |name: &str| found.iter().find(|d| d.dir_name == name).unwrap().plugin.clone().unwrap_err();
        assert!(error("empty").contains("cannot read"));
        assert!(error("future").contains("newer RSPlayer"));
        assert!(error("garbage").contains("invalid plugin.toml"));
        assert!(error("no-exe").contains("not found"));
        assert!(error("old-api").contains("API version 0"));
        assert!(error("renamed").contains("directory name"));
        let (good, exe) = found.iter().find(|d| d.dir_name == "good").unwrap().plugin.clone().unwrap();
        assert_eq!(good.id, "good");
        assert!(exe.ends_with("good/run"));
    }

    #[test]
    fn an_executable_outside_the_plugin_directory_is_refused() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("evil"), "").unwrap();
        plugin(root.path(), "escape", &manifest("escape", "").replace("default = \"run\"", "default = \"../evil\""), false);
        assert!(discover(root.path())[0].plugin.as_ref().unwrap_err().contains("not found"));
    }

    #[test]
    fn the_user_copy_hides_the_packaged_one() {
        let user = tempfile::tempdir().unwrap();
        let system = tempfile::tempdir().unwrap();
        plugin(user.path(), "spotify", &manifest("spotify", "").replace("version = \"1\"", "version = \"2\""), true);
        plugin(system.path(), "spotify", &manifest("spotify", ""), true);
        plugin(system.path(), "logger", &manifest("logger", ""), true);
        let dirs = [user.path().to_path_buf(), system.path().to_path_buf(), PathBuf::from("/nonexistent")];
        let found = discover_all(&dirs);
        let names: Vec<&str> = found.iter().map(|d| d.dir_name.as_str()).collect();
        assert_eq!(names, ["logger", "spotify"]);
        let spotify = &found[1];
        assert!(spotify.dir.starts_with(user.path()));
        assert_eq!(spotify.plugin.as_ref().unwrap().0.version, "2");
    }

    #[test]
    fn a_missing_plugins_directory_has_no_plugins() {
        assert!(discover(Path::new("/nonexistent/rsplayer/plugins")).is_empty());
    }
}
