use std::path::{Path, PathBuf};
use std::time::Duration;

use directories::BaseDirs;
use sysinfo::Disks;

use crate::error::AppError;

/// Canonical filesystem layout under `%LOCALAPPDATA%\FYBY` on Windows
/// (and `~/.local/share/FYBY` on Linux/macOS during development).
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root: PathBuf,
    pub resource_dir: Option<PathBuf>,
}

impl AppPaths {
    pub fn resolve(resource_dir: Option<PathBuf>) -> Result<Self, AppError> {
        let root = if let Some(override_dir) = std::env::var_os("FYBY_DATA_DIR") {
            PathBuf::from(override_dir)
        } else if let Some(base) = BaseDirs::new() {
            base.data_local_dir().join("FYBY")
        } else {
            PathBuf::from(".fyby-data")
        };

        let paths = Self { root, resource_dir };
        paths.ensure_dirs()?;
        Ok(paths)
    }

    pub fn from_root(root: PathBuf) -> Result<Self, AppError> {
        let paths = Self {
            root,
            resource_dir: None,
        };
        paths.ensure_dirs()?;
        Ok(paths)
    }

    pub fn db_path(&self) -> PathBuf {
        self.root.join("fyby.db")
    }

    pub fn models_dir(&self) -> PathBuf {
        self.root.join("models")
    }

    pub fn loras_dir(&self) -> PathBuf {
        self.root.join("loras")
    }

    pub fn backends_dir(&self) -> PathBuf {
        self.root.join("backends")
    }

    pub fn cuda_dir(&self) -> PathBuf {
        self.backends_dir().join("cuda")
    }

    /// Dedicated isolated directory for `stable-diffusion.cpp` (`sd-cli` + its ggml DLLs/dylibs)
    /// so its shared libraries never conflict with `llama-server` in `bin/` or `backends/cuda/`.
    pub fn sd_dir(&self) -> PathBuf {
        self.backends_dir().join("sd")
    }

    /// Dedicated isolated directory for `whisper.cpp` (`whisper-cli` + its ggml DLLs/dylibs)
    /// so its shared libraries never conflict with `llama-server` or `sd-cli`.
    pub fn whisper_dir(&self) -> PathBuf {
        self.backends_dir().join("whisper")
    }

    pub fn stt_models_dir(&self) -> PathBuf {
        self.root.join("stt-models")
    }

    pub fn image_models_dir(&self) -> PathBuf {
        self.root.join("image-models")
    }

    pub fn images_dir(&self) -> PathBuf {
        self.root.join("images")
    }

    pub fn attachments_dir(&self) -> PathBuf {
        self.root.join("attachments")
    }

    pub fn tts_dir(&self) -> PathBuf {
        self.root.join("tts")
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.root.join("bin")
    }

    pub fn exports_dir(&self) -> PathBuf {
        self.root.join("exports")
    }

    pub fn ensure_dirs(&self) -> Result<(), AppError> {
        for dir in [
            self.root.as_path(),
            &self.models_dir(),
            &self.loras_dir(),
            &self.backends_dir(),
            &self.cuda_dir(),
            &self.sd_dir(),
            &self.whisper_dir(),
            &self.stt_models_dir(),
            &self.image_models_dir(),
            &self.images_dir(),
            &self.attachments_dir(),
            &self.tts_dir(),
            &self.bin_dir(),
            &self.exports_dir(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    /// Searches isolated stable-diffusion.cpp locations (`backends/sd/`, bundled `resources/sd`,
    /// `resources/bin/sd`, `bin/`, exe dir, and `PATH`) for `sd-cli` / `sd`.
    pub fn find_image_binary(
        &self,
        names: &[&str],
        explicit_override: Option<&Path>,
    ) -> Option<PathBuf> {
        self.find_sidecar_binary(names, explicit_override, Some("sd"), false)
    }

    /// Searches isolated whisper.cpp locations (`backends/whisper/`, bundled `resources/whisper`,
    /// `resources/bin/whisper`, `bin/`, exe dir, and `PATH`) for `whisper-cli`.
    pub fn find_whisper_binary(
        &self,
        names: &[&str],
        explicit_override: Option<&Path>,
    ) -> Option<PathBuf> {
        self.find_sidecar_binary(names, explicit_override, Some("whisper"), false)
    }

    /// Searches candidate locations for a general sidecar binary (`piper`, Vulkan/CPU `llama-server`, etc.).
    /// Deliberately excludes `cuda_dir()` so non-CUDA backends never accidentally load CUDA binaries.
    pub fn find_binary(&self, names: &[&str], explicit_override: Option<&Path>) -> Option<PathBuf> {
        self.find_binary_for_backend(names, "vulkan", explicit_override)
    }

    /// Backend-aware binary lookup:
    /// - Searches `cuda_dir()` FIRST and ONLY when `backend == "cuda"`.
    /// - For `"vulkan"` / `"cpu"` (and any other backend), searches `bin_dir()`, bundled resources,
    ///   executable directory, and `PATH` — never `cuda_dir()`.
    pub fn find_binary_for_backend(
        &self,
        names: &[&str],
        backend: &str,
        explicit_override: Option<&Path>,
    ) -> Option<PathBuf> {
        self.find_sidecar_binary(
            names,
            explicit_override,
            None,
            backend.eq_ignore_ascii_case("cuda"),
        )
    }

    fn find_sidecar_binary(
        &self,
        names: &[&str],
        explicit_override: Option<&Path>,
        isolated_subdir: Option<&str>,
        include_cuda_dir: bool,
    ) -> Option<PathBuf> {
        if let Some(path) = explicit_override {
            if path.is_file() {
                return Some(path.to_path_buf());
            }
        }

        let mut search_dirs: Vec<PathBuf> = Vec::new();
        if let Some(subdir) = isolated_subdir {
            search_dirs.push(self.backends_dir().join(subdir));
        } else {
            if include_cuda_dir {
                search_dirs.push(self.cuda_dir());
            }
            search_dirs.push(self.bin_dir());
        }

        if let Some(res) = &self.resource_dir {
            if let Some(subdir) = isolated_subdir {
                search_dirs.push(res.join(subdir));
                search_dirs.push(res.join("bin").join(subdir));
                search_dirs.push(res.join("resources").join("bin").join(subdir));
            }
            search_dirs.push(res.join("bin"));
            search_dirs.push(res.clone());
        }

        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                if let Some(subdir) = isolated_subdir {
                    search_dirs.push(exe_dir.join(subdir));
                    search_dirs.push(exe_dir.join("bin").join(subdir));
                    // Also resolve workspace `src-tauri/resources/bin/<subdir>` during `cargo run` / `tauri dev`
                    if let Some(target_dir) = exe_dir.parent() {
                        if let Some(src_tauri_dir) = target_dir.parent() {
                            search_dirs
                                .push(src_tauri_dir.join("resources").join("bin").join(subdir));
                        }
                    }
                }
                search_dirs.push(exe_dir.join("bin"));
                search_dirs.push(exe_dir.to_path_buf());
            }
        }

        if isolated_subdir.is_some() {
            search_dirs.push(self.bin_dir());
        }

        for dir in &search_dirs {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }

        // Finally search PATH
        if let Some(path_env) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_env) {
                for name in names {
                    let candidate = dir.join(name);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }

        None
    }
}

/// Converts a Windows path containing non-ASCII characters (e.g., Persian usernames or model folders)
/// into its 8.3 short path via `GetShortPathNameW` so narrow-char C++ `fopen()` calls inside
/// `llama-server.exe` and `piper.exe` succeed reliably.
/// Falls back cleanly to the original path if it is already pure ASCII or if 8.3 names are disabled.
pub fn to_short_path_if_non_ascii(path: &Path) -> PathBuf {
    if path.to_str().is_some_and(|s| s.is_ascii()) {
        return path.to_path_buf();
    }

    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;

        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let required = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), None) };
        if required > 0 {
            let mut buf = vec![0u16; required as usize];
            let written = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buf)) };
            if written > 0 && (written as usize) < buf.len() {
                let short = PathBuf::from(OsString::from_wide(&buf[..written as usize]));
                if !short.as_os_str().is_empty() {
                    return short;
                }
            }
        }
    }

    path.to_path_buf()
}

/// Returns `true` if the `std::io::Error` is likely a transient Windows Defender / antivirus
/// or sharing-violation lock (`ERROR_ACCESS_DENIED = 5`, `ERROR_SHARING_VIOLATION = 32`,
/// `ERROR_LOCK_VIOLATION = 33`).
pub fn is_transient_windows_lock(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(err.raw_os_error(), Some(5) | Some(32) | Some(33))
}

/// Atomically renames `from` -> `to` with up to 5 retries (200..1000 ms backoff) to survive
/// transient Windows Defender Real-Time Protection locks on freshly written multi-GB files.
pub async fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let delays_ms = [200u64, 400, 600, 800, 1000];
    for (idx, delay) in delays_ms.iter().enumerate() {
        match tokio::fs::rename(from, to).await {
            Ok(()) => return Ok(()),
            Err(err) if idx + 1 < delays_ms.len() && is_transient_windows_lock(&err) => {
                tokio::time::sleep(Duration::from_millis(*delay)).await;
            }
            Err(err) => return Err(err),
        }
    }
    tokio::fs::rename(from, to).await
}

/// Synchronous variant of `rename_with_retry` for blocking helpers (e.g., atomic manifests).
pub fn rename_with_retry_sync(from: &Path, to: &Path) -> std::io::Result<()> {
    let delays_ms = [200u64, 400, 600, 800, 1000];
    for (idx, delay) in delays_ms.iter().enumerate() {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) if idx + 1 < delays_ms.len() && is_transient_windows_lock(&err) => {
                std::thread::sleep(Duration::from_millis(*delay));
            }
            Err(err) => return Err(err),
        }
    }
    std::fs::rename(from, to)
}

/// Removes a file with short retry backoff for transient Windows Defender / process-exit handle release.
pub async fn remove_file_with_retry(path: &Path) -> std::io::Result<()> {
    let delays_ms = [150u64, 300, 500, 800];
    for (idx, delay) in delays_ms.iter().enumerate() {
        match tokio::fs::remove_file(path).await {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) if idx + 1 < delays_ms.len() && is_transient_windows_lock(&err) => {
                tokio::time::sleep(Duration::from_millis(*delay)).await;
            }
            Err(err) => return Err(err),
        }
    }
    tokio::fs::remove_file(path).await
}

/// Atomically writes `contents` to `path` via a unique sibling `.tmp` file + retryable rename.
pub fn atomic_write_sync(path: &Path, contents: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let tmp_name = format!(
        "{}.tmp.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        uuid::Uuid::new_v4()
    );
    let tmp_path = path.with_file_name(tmp_name);
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(contents)?;
        f.sync_all()?;
    }
    if let Err(err) = rename_with_retry_sync(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

/// Queries available free space (in bytes) on the volume containing `path` (or its nearest
/// existing ancestor) using `sysinfo::Disks`.
pub fn available_disk_bytes(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|a| a.exists()).unwrap_or(path);
    let canonical = std::fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    let target_str = normalize_mount_path(&canonical);

    let disks = Disks::new_with_refreshed_list();
    let mut best: Option<(usize, u64)> = None;
    for disk in disks.list() {
        let mount = normalize_mount_path(disk.mount_point());
        if mount.is_empty() {
            continue;
        }
        let matches = if cfg!(windows) {
            target_str.starts_with(&mount)
        } else {
            target_str == mount
                || mount == "/"
                || target_str.starts_with(&format!("{}/", mount.trim_end_matches('/')))
        };
        if matches {
            let score = mount.len();
            if best.is_none_or(|(best_len, _)| score > best_len) {
                best = Some((score, disk.available_space()));
            }
        }
    }
    best.map(|(_, space)| space)
}

fn normalize_mount_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if cfg!(windows) {
        stripped.to_ascii_lowercase()
    } else {
        stripped.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_aware_binary_resolution_isolates_cuda_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();

        let bin_name = if cfg!(windows) {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        let cuda_bin = paths.cuda_dir().join(bin_name);
        let vulkan_bin = paths.bin_dir().join(bin_name);
        std::fs::write(&cuda_bin, b"cuda-bin").unwrap();
        std::fs::write(&vulkan_bin, b"vulkan-bin").unwrap();

        // CUDA backend prefers cuda_dir()
        let resolved_cuda = paths
            .find_binary_for_backend(&[bin_name], "cuda", None)
            .unwrap();
        assert_eq!(resolved_cuda, cuda_bin);

        // Vulkan and CPU backends must ignore cuda_dir() and use bin_dir()
        let resolved_vk = paths
            .find_binary_for_backend(&[bin_name], "vulkan", None)
            .unwrap();
        assert_eq!(resolved_vk, vulkan_bin);

        let resolved_cpu = paths
            .find_binary_for_backend(&[bin_name], "cpu", None)
            .unwrap();
        assert_eq!(resolved_cpu, vulkan_bin);

        // If only cuda_dir has the binary, vulkan must NOT pick it up from cuda_dir
        std::fs::remove_file(&vulkan_bin).unwrap();
        let vk_after_remove = paths.find_binary_for_backend(&[bin_name], "vulkan", None);
        if let Some(found) = vk_after_remove {
            assert_ne!(found, cuda_bin);
        }
    }

    #[test]
    fn short_path_helper_preserves_ascii_and_handles_persian_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let ascii_file = tmp.path().join("model.gguf");
        std::fs::write(&ascii_file, b"ok").unwrap();
        assert_eq!(to_short_path_if_non_ascii(&ascii_file), ascii_file);

        let persian_dir = tmp.path().join("مدل‌های_فارسی");
        std::fs::create_dir_all(&persian_dir).unwrap();
        let persian_file = persian_dir.join("کوئن.gguf");
        std::fs::write(&persian_file, b"ok").unwrap();

        let converted = to_short_path_if_non_ascii(&persian_file);
        assert!(converted.exists());
    }

    #[test]
    fn atomic_write_and_disk_space_check_succeed() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("manifest.json");
        atomic_write_sync(&target, br#"{"ok":true}"#).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), r#"{"ok":true}"#);

        let free = available_disk_bytes(&target);
        assert!(free.is_some());
        assert!(free.unwrap() > 0);
    }

    fn assert_isolated_binary_precedence<F>(subdir: &str, bin_name: &str, finder: F)
    where
        F: Fn(&AppPaths, &[&str], Option<&Path>) -> Option<PathBuf>,
    {
        let tmp = tempfile::tempdir().unwrap();
        let data_root = tmp.path().join("data");
        let resource_dir = tmp.path().join("resources");
        std::fs::create_dir_all(&resource_dir).unwrap();

        let mut paths = AppPaths::from_root(data_root).unwrap();
        paths.resource_dir = Some(resource_dir.clone());

        let override_bin = tmp.path().join("custom-override-bin");
        let missing_override = tmp.path().join("does-not-exist-bin");
        let isolated_bin = paths.backends_dir().join(subdir).join(bin_name);
        let res_subdir_bin = resource_dir.join(subdir).join(bin_name);
        let res_bin_subdir_bin = resource_dir.join("bin").join(subdir).join(bin_name);
        let res_nested_subdir_bin = resource_dir
            .join("resources")
            .join("bin")
            .join(subdir)
            .join(bin_name);
        let res_bin_dir_bin = resource_dir.join("bin").join(bin_name);
        let res_root_bin = resource_dir.join(bin_name);
        let bin_dir_fallback = paths.bin_dir().join(bin_name);

        for file in [
            &override_bin,
            &isolated_bin,
            &res_subdir_bin,
            &res_bin_subdir_bin,
            &res_nested_subdir_bin,
            &res_bin_dir_bin,
            &res_root_bin,
            &bin_dir_fallback,
        ] {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(file, b"stub").unwrap();
        }

        // 1. Existing explicit_override wins over everything.
        assert_eq!(
            finder(&paths, &[bin_name], Some(&override_bin)),
            Some(override_bin)
        );

        // 2. Non-existent explicit_override falls through to isolated backend dir.
        assert_eq!(
            finder(&paths, &[bin_name], Some(&missing_override)),
            Some(isolated_bin.clone())
        );
        assert_eq!(
            finder(&paths, &[bin_name], None),
            Some(isolated_bin.clone())
        );

        // 3. Removing isolated dir falls through to resource_dir candidates before bin_dir().
        std::fs::remove_file(&isolated_bin).unwrap();
        assert_eq!(
            finder(&paths, &[bin_name], None),
            Some(res_subdir_bin.clone())
        );

        std::fs::remove_file(&res_subdir_bin).unwrap();
        assert_eq!(
            finder(&paths, &[bin_name], None),
            Some(res_bin_subdir_bin.clone())
        );

        std::fs::remove_file(&res_bin_subdir_bin).unwrap();
        assert_eq!(
            finder(&paths, &[bin_name], None),
            Some(res_nested_subdir_bin.clone())
        );

        std::fs::remove_file(&res_nested_subdir_bin).unwrap();
        assert_eq!(
            finder(&paths, &[bin_name], None),
            Some(res_bin_dir_bin.clone())
        );

        std::fs::remove_file(&res_bin_dir_bin).unwrap();
        assert_eq!(
            finder(&paths, &[bin_name], None),
            Some(res_root_bin.clone())
        );

        // 4. Removing all resource_dir candidates falls back to bin_dir().
        std::fs::remove_file(&res_root_bin).unwrap();
        assert_eq!(
            finder(&paths, &[bin_name], None),
            Some(bin_dir_fallback.clone())
        );

        // 5. Non-existent override still falls through to bin_dir() fallback.
        assert_eq!(
            finder(&paths, &[bin_name], Some(&missing_override)),
            Some(bin_dir_fallback)
        );
    }

    #[test]
    fn image_binary_resolution_respects_override_isolated_dir_resources_and_bin_fallback() {
        assert_isolated_binary_precedence(
            "sd",
            "test-fyby-sd-cli",
            |paths, names, override_path| paths.find_image_binary(names, override_path),
        );
    }

    #[test]
    fn whisper_binary_resolution_respects_override_isolated_dir_resources_and_bin_fallback() {
        assert_isolated_binary_precedence(
            "whisper",
            "test-fyby-whisper-cli",
            |paths, names, override_path| paths.find_whisper_binary(names, override_path),
        );
    }
}
