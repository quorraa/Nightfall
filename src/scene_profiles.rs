//! Each scene window is an Edge with its own profile, %LOCALAPPDATA%\Nightfall\screen-profiles\<n>.
//! Left alone, Edge fills each one with components it downloads (hundreds of MB: models, lists,
//! extensions) and with caches, none of which a scene needs. So the scene windows start with
//! those turned off, and what Edge writes anyway is removed when they close and at startup.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Flags for the scene windows' Edge: no component downloads, no background requests, a small
/// cache.
pub const EDGE_FLAGS: &[&str] = &[
    "--disable-component-update",
    "--disable-background-networking",
    "--disk-cache-size=10485760",
    "--media-cache-size=10485760",
];

/// The caches in a profile's Default folder. The rest of it (preferences, the site's storage)
/// stays.
const DEFAULT_CACHES: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "GrShaderCache",
    "ShaderCache",
    "Service Worker",
    "Shared Dictionary",
    "EdgeCoupons",
    "blob_storage",
];

pub fn root() -> PathBuf {
    crate::data_dir().join("screen-profiles")
}

/// The folders to remove from a profile, given the names of the folders at its top and in its
/// Default folder: at the top every folder but the browser profiles themselves (what is there
/// is Edge's downloaded components, metrics and shader caches), and in Default its caches.
fn cache_folders(top: &[String], default: &[String]) -> Vec<PathBuf> {
    let keep = |name: &str| name == "Default" || name.contains("Profile");
    let mut out: Vec<PathBuf> = top.iter().filter(|n| !keep(n)).map(PathBuf::from).collect();
    out.extend(default.iter().filter(|n| DEFAULT_CACHES.contains(&n.as_str())).map(|n| Path::new("Default").join(n)));
    out
}

fn folder_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

fn size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    fs::read_dir(path).map(|entries| entries.flatten().map(|e| size(&e.path())).sum()).unwrap_or(0)
}

/// Edge holds `lockfile` open in a profile it is using, and it goes when Edge does.
fn in_use(profile: &Path) -> bool {
    profile.join("lockfile").exists()
}

/// Remove Edge's components and caches from every scene profile Edge isn't using.
pub fn trim() {
    trim_in(&root());
}

fn trim_in(root: &Path) {
    for n in folder_names(root) {
        let profile = root.join(&n);
        if in_use(&profile) {
            crate::info!("scene profile {n} is in use; leaving it for now");
            continue;
        }
        let (mut count, mut bytes, mut failed) = (0, 0, 0);
        for rel in cache_folders(&folder_names(&profile), &folder_names(&profile.join("Default"))) {
            if in_use(&profile) {
                break; // a new scene started meanwhile
            }
            let path = profile.join(&rel);
            let s = size(&path);
            match fs::remove_dir_all(&path) {
                Ok(()) => {
                    count += 1;
                    bytes += s;
                }
                Err(_) => failed += 1,
            }
        }
        if count > 0 || failed > 0 {
            crate::info!(
                "scene profile {n}: removed {count} of Edge's cache folders ({:.1} MB){}",
                bytes as f64 / 1e6,
                if failed > 0 { format!(", {failed} could not be removed") } else { String::new() }
            );
        }
    }
}

/// After the scene windows close: wait (a few seconds at most) for their Edge to let go of the
/// profiles, then trim them.
pub fn trim_when_closed() {
    let root = root();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(5) && folder_names(&root).iter().any(|n| in_use(&root.join(n))) {
        std::thread::sleep(Duration::from_millis(200));
    }
    trim_in(&root);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn components_and_caches_go_profiles_and_settings_stay() {
        let top = names(&["Default", "component_crx_cache", "ProvenanceData", "Edge Wallet", "Crashpad", "Guest Profile"]);
        let default = names(&["Cache", "Code Cache", "GPUCache", "Service Worker", "Local Storage", "Session Storage", "Network"]);
        let got = cache_folders(&top, &default);
        let want: Vec<PathBuf> = ["component_crx_cache", "ProvenanceData", "Edge Wallet", "Crashpad"]
            .iter()
            .map(PathBuf::from)
            .chain(["Cache", "Code Cache", "GPUCache", "Service Worker"].iter().map(|n| Path::new("Default").join(n)))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn nothing_to_remove_from_an_empty_profile() {
        assert!(cache_folders(&names(&["Default"]), &names(&["Local Storage"])).is_empty());
        assert!(cache_folders(&[], &[]).is_empty());
    }

    #[test]
    fn trims_a_profile_on_disk_but_not_one_in_use() {
        let dir = std::env::temp_dir().join(format!("nightfall-profile-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let free = dir.join("0");
        let busy = dir.join("1");
        for p in [&free, &busy] {
            fs::create_dir_all(p.join(r"Default\Cache")).unwrap();
            fs::create_dir_all(p.join(r"Default\Local Storage")).unwrap();
            fs::create_dir_all(p.join("component_crx_cache")).unwrap();
            fs::write(p.join(r"component_crx_cache\big.crx3"), [0u8; 1000]).unwrap();
            fs::write(p.join("Local State"), "{}").unwrap();
        }
        fs::write(busy.join("lockfile"), "").unwrap();
        assert_eq!(size(&free), 1002);
        trim_in(&dir);
        assert!(!free.join("component_crx_cache").exists());
        assert!(!free.join(r"Default\Cache").exists());
        assert!(free.join(r"Default\Local Storage").exists());
        assert!(free.join("Local State").exists());
        assert!(busy.join("component_crx_cache").exists());
        assert!(busy.join(r"Default\Cache").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
