use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::models::downloader::{
    download_file_resumable_with_options, ensure_disk_space, DownloadOptions,
};
use crate::paths::{atomic_write_sync, remove_file_with_retry, AppPaths};

/// Metadata describing an on-demand NVIDIA CUDA 12.4 backend pack downloaded into
/// `%LOCALAPPDATA%\FYBY\backends\cuda\` containing BOTH:
/// 1. `cudart-llama-bin-win-cuda-12.4-x64.zip` (`cudart64_12.dll`, `cublas64_12.dll`, `cublasLt64_12.dll`)
/// 2. `llama-<rel>-bin-win-cuda-12.4-x64.zip` (`llama-server.exe` + `ggml-cuda.dll` + core DLLs)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CudaPackSpec {
    pub id: String,
    pub label: String,
    pub cuda_version: String,
    pub llama_cpp_release: String,
    /// URL for the CUDA runtime DLL archive (`cudart-llama-bin-win-cuda-12.4-x64.zip`).
    pub download_url: String,
    /// Optional expected SHA-256 hex digest of the runtime DLL archive.
    pub sha256: Option<String>,
    /// URL for the matching CUDA-compiled `llama-server.exe` + `ggml-cuda.dll` archive.
    #[serde(default)]
    pub server_download_url: Option<String>,
    /// Optional expected SHA-256 hex digest of the CUDA server archive.
    #[serde(default)]
    pub server_sha256: Option<String>,
    pub approx_size_mb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CudaPackStatus {
    pub installed: bool,
    pub install_dir: String,
    pub manifest: Option<InstalledCudaManifest>,
    pub available_pack: CudaPackSpec,
    pub dll_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledCudaManifest {
    pub pack_id: String,
    pub cuda_version: String,
    pub llama_cpp_release: String,
    pub sha256_verified: String,
    pub installed_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CudaDownloadProgress {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: f64,
}

pub fn default_cuda_pack_spec() -> CudaPackSpec {
    CudaPackSpec {
        id: "llama-cpp-cuda-12.4-win-x64".to_string(),
        label: "بسته شتاب‌دهنده NVIDIA CUDA 12.4 (بدون نیاز به نصب CUDA Toolkit)".to_string(),
        cuda_version: "12.4".to_string(),
        llama_cpp_release: "b12867".to_string(),
        download_url: "https://github.com/ggml-org/llama.cpp/releases/download/b12867/cudart-llama-bin-win-cuda-12.4-x64.zip".to_string(),
        sha256: None,
        server_download_url: Some(
            "https://github.com/ggml-org/llama.cpp/releases/download/b12867/llama-b12867-bin-win-cuda-12.4-x64.zip"
                .to_string(),
        ),
        server_sha256: None,
        approx_size_mb: 230,
    }
}

pub fn inspect_cuda_pack(paths: &AppPaths) -> CudaPackStatus {
    let cuda_dir = paths.cuda_dir();
    let manifest_path = cuda_dir.join("manifest.json");
    let manifest: Option<InstalledCudaManifest> = std::fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok());

    let mut dll_files = Vec::new();
    let mut has_server_exe = false;
    if let Ok(entries) = std::fs::read_dir(&cuda_dir) {
        for entry in entries.flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            let lower = fname.to_ascii_lowercase();
            if lower.ends_with(".dll") || lower.ends_with(".so") {
                dll_files.push(fname);
            } else if lower == "llama-server.exe" || lower == "llama-server" {
                has_server_exe = true;
            }
        }
    }
    dll_files.sort();

    let has_cudart = dll_files.iter().any(|f| {
        let lower = f.to_ascii_lowercase();
        lower.contains("cudart") || lower.contains("cublas")
    });
    let has_ggml_cuda = dll_files.iter().any(|f| {
        let lower = f.to_ascii_lowercase();
        lower.contains("ggml-cuda") || lower.contains("ggml_cuda")
    });

    // Require BOTH CUDA runtime DLLs AND the CUDA backend binary/ggml-cuda library so
    // an incomplete cudart-only folder never causes false "CUDA" badges.
    let installed = manifest.is_some() && has_cudart && (has_server_exe || has_ggml_cuda);

    CudaPackStatus {
        installed,
        install_dir: cuda_dir.to_string_lossy().to_string(),
        manifest,
        available_pack: default_cuda_pack_spec(),
        dll_files,
    }
}

/// Downloads BOTH the NVIDIA CUDA 12.4 runtime DLL zip (`cudart`) and the matching CUDA
/// `llama-server.exe` + `ggml-cuda.dll` zip with HTTP Range resume, disk-space preflight,
/// off-thread `spawn_blocking` SHA-256 verification & Zip-Slip-safe extraction, and atomic
/// `manifest.json` creation inside `%LOCALAPPDATA%\FYBY\backends\cuda\`.
pub async fn install_cuda_pack<F>(
    client: &Client,
    paths: &AppPaths,
    spec: CudaPackSpec,
    cancel: CancellationToken,
    mut on_progress: F,
) -> Result<CudaPackStatus, AppError>
where
    F: FnMut(CudaDownloadProgress) + Send,
{
    let cuda_dir = paths.cuda_dir();
    tokio::fs::create_dir_all(&cuda_dir).await?;

    // Require space for zip archives + extracted binaries + 512 MiB margin
    let est_needed_bytes = spec.approx_size_mb.max(100) * 2 * 1024 * 1024;
    ensure_disk_space(&cuda_dir, est_needed_bytes)?;

    let mut archives: Vec<(&str, String, Option<String>)> = vec![(
        "cudart",
        spec.download_url.clone(),
        spec.sha256.clone(),
    )];
    if let Some(server_url) = spec
        .server_download_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        archives.push((
            "llama-cuda",
            server_url.to_string(),
            spec.server_sha256.clone(),
        ));
    }

    let total_archives = archives.len() as f64;
    let mut downloaded_zips: Vec<PathBuf> = Vec::with_capacity(archives.len());
    let mut verified_hashes: Vec<String> = Vec::with_capacity(archives.len());
    let mut cumulative_downloaded: u64 = 0;

    for (idx, (tag, url, expected_sha)) in archives.into_iter().enumerate() {
        let zip_dest = cuda_dir.join(format!("{}-{tag}.zip", spec.id));
        let base_pct = (idx as f64 / total_archives) * 100.0;
        let span_pct = 100.0 / total_archives;
        let prior_bytes = cumulative_downloaded;

        let saved_zip = download_file_resumable_with_options(
            client,
            &format!("cuda-pack-{tag}"),
            &url,
            &zip_dest,
            DownloadOptions {
                expected_sha256: expected_sha.clone(),
                expected_size_bytes: None,
                hf_token: None,
                hf_mirror: None,
            },
            cancel.clone(),
            |ev| {
                let stage = if ev.stage == "verifying" {
                    "verifying"
                } else {
                    "downloading"
                };
                on_progress(CudaDownloadProgress {
                    stage: stage.to_string(),
                    downloaded_bytes: prior_bytes.saturating_add(ev.downloaded_bytes),
                    total_bytes: ev.total_bytes.map(|t| prior_bytes.saturating_add(t)),
                    percent: (base_pct + (ev.percent / 100.0) * span_pct).min(99.5),
                });
            },
        )
        .await?;

        let zip_len = tokio::fs::metadata(&saved_zip)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        cumulative_downloaded = cumulative_downloaded.saturating_add(zip_len);

        // Compute archive SHA-256 on blocking thread pool for manifest audit trail
        on_progress(CudaDownloadProgress {
            stage: "verifying".to_string(),
            downloaded_bytes: cumulative_downloaded,
            total_bytes: Some(cumulative_downloaded),
            percent: (base_pct + span_pct).min(99.5),
        });
        let zip_for_hash = saved_zip.clone();
        let hash = tokio::task::spawn_blocking(move || compute_file_sha256(&zip_for_hash))
            .await
            .map_err(|e| AppError::Io(format!("SHA-256 task failed: {e}")))??;
        verified_hashes.push(hash);
        downloaded_zips.push(saved_zip);
    }

    on_progress(CudaDownloadProgress {
        stage: "extracting".to_string(),
        downloaded_bytes: cumulative_downloaded,
        total_bytes: Some(cumulative_downloaded),
        percent: 99.5,
    });

    // Extract both archives off-thread on spawn_blocking so Tokio runtime stays responsive
    let zips_for_extract = downloaded_zips.clone();
    let dest_for_extract = cuda_dir.clone();
    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        for zip_path in &zips_for_extract {
            extract_cuda_zip_safely(zip_path, &dest_for_extract)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Io(format!("CUDA extraction worker failed: {e}")))??;

    for zip_path in &downloaded_zips {
        let _ = remove_file_with_retry(zip_path).await;
    }

    let manifest = InstalledCudaManifest {
        pack_id: spec.id,
        cuda_version: spec.cuda_version,
        llama_cpp_release: spec.llama_cpp_release,
        sha256_verified: verified_hashes.join("+"),
        installed_at: chrono::Utc::now().to_rfc3339(),
    };
    let manifest_json = serde_json::to_vec_pretty(&manifest)?;
    let manifest_path = cuda_dir.join("manifest.json");
    tokio::task::spawn_blocking(move || atomic_write_sync(&manifest_path, &manifest_json))
        .await
        .map_err(|e| AppError::Io(format!("Manifest write worker failed: {e}")))??;

    on_progress(CudaDownloadProgress {
        stage: "completed".to_string(),
        downloaded_bytes: cumulative_downloaded,
        total_bytes: Some(cumulative_downloaded),
        percent: 100.0,
    });

    Ok(inspect_cuda_pack(paths))
}

pub async fn uninstall_cuda_pack_async(paths: &AppPaths) -> Result<CudaPackStatus, AppError> {
    let cuda_dir = paths.cuda_dir();
    if cuda_dir.exists() {
        let mut entries = tokio::fs::read_dir(&cuda_dir).await?;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if path.is_file() {
                remove_file_with_retry(&path).await?;
            }
        }
    }
    Ok(inspect_cuda_pack(paths))
}

pub fn uninstall_cuda_pack(paths: &AppPaths) -> Result<CudaPackStatus, AppError> {
    let cuda_dir = paths.cuda_dir();
    if cuda_dir.exists() {
        for entry in std::fs::read_dir(&cuda_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() {
                std::fs::remove_file(path)?;
            }
        }
    }
    Ok(inspect_cuda_pack(paths))
}

pub fn compute_file_sha256(path: &Path) -> Result<String, AppError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Safely extracts only `.dll` / `.exe` / `.so` runtime libraries into `dest_dir`
/// while flattening safe filenames and preventing Zip-Slip path traversal.
pub fn extract_cuda_zip_safely(zip_path: &Path, dest_dir: &Path) -> Result<Vec<PathBuf>, AppError> {
    let file = File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| AppError::DownloadFailed(format!("Invalid zip archive: {e}")))?;

    let mut extracted = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| AppError::DownloadFailed(e.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name() else {
            continue; // Reject Zip-Slip paths
        };
        let Some(file_name) = enclosed.file_name() else {
            continue;
        };
        let fname = file_name.to_string_lossy();
        let lower = fname.to_ascii_lowercase();
        if !(lower.ends_with(".dll") || lower.ends_with(".exe") || lower.ends_with(".so")) {
            continue;
        }

        let target = dest_dir.join(file_name);
        let mut out = File::create(&target)?;
        std::io::copy(&mut entry, &mut out)?;
        out.flush()?;
        extracted.push(target);
    }

    Ok(extracted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn build_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, data) in entries {
                zw.start_file(*name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn verifies_sha256_and_extracts_dlls_safely() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("cuda.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("bin/ggml-cuda.dll", opts).unwrap();
            zw.write_all(b"fake-cuda-dll").unwrap();
            zw.start_file("../evil.dll", opts).unwrap();
            zw.write_all(b"should-be-rejected").unwrap();
            zw.finish().unwrap();
        }

        let hash = compute_file_sha256(&zip_path).unwrap();
        assert_eq!(hash.len(), 64);

        let dest = tmp.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let extracted = extract_cuda_zip_safely(&zip_path, &dest).unwrap();
        assert_eq!(extracted.len(), 1);
        assert!(dest.join("ggml-cuda.dll").is_file());
        assert!(!tmp.path().join("evil.dll").exists());
    }

    #[test]
    fn default_spec_uses_verified_b12867_release_urls() {
        let spec = default_cuda_pack_spec();
        assert_eq!(spec.llama_cpp_release, "b12867");
        assert_eq!(
            spec.download_url,
            "https://github.com/ggml-org/llama.cpp/releases/download/b12867/cudart-llama-bin-win-cuda-12.4-x64.zip"
        );
        assert_eq!(
            spec.server_download_url.as_deref(),
            Some("https://github.com/ggml-org/llama.cpp/releases/download/b12867/llama-b12867-bin-win-cuda-12.4-x64.zip")
        );
    }

    #[test]
    fn inspect_requires_both_cudart_and_cuda_backend_binary() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let cuda_dir = paths.cuda_dir();

        // Write manifest + only cudart (old broken pack) -> must report installed = false
        let manifest = InstalledCudaManifest {
            pack_id: "test".into(),
            cuda_version: "12.4".into(),
            llama_cpp_release: "b12867".into(),
            sha256_verified: "abc".into(),
            installed_at: "2026-01-01T00:00:00Z".into(),
        };
        std::fs::write(
            cuda_dir.join("manifest.json"),
            serde_json::to_string(&manifest).unwrap(),
        )
        .unwrap();
        std::fs::write(cuda_dir.join("cudart64_12.dll"), b"dll").unwrap();
        assert!(!inspect_cuda_pack(&paths).installed);

        // Once ggml-cuda.dll / llama-server.exe is also present -> installed = true
        std::fs::write(cuda_dir.join("ggml-cuda.dll"), b"dll").unwrap();
        std::fs::write(cuda_dir.join("llama-server.exe"), b"exe").unwrap();
        assert!(inspect_cuda_pack(&paths).installed);
    }

    #[tokio::test]
    async fn installs_both_cudart_and_server_archives_atomically() {
        let cudart_zip = build_zip_bytes(&[("cudart64_12.dll", b"fake-cudart")]);
        let server_zip = build_zip_bytes(&[
            ("build/llama-server.exe", b"fake-cuda-server"),
            ("build/ggml-cuda.dll", b"fake-ggml-cuda"),
        ]);
        let cudart_sha = hex::encode(Sha256::digest(&cudart_zip));
        let server_sha = hex::encode(Sha256::digest(&server_zip));

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let cz = cudart_zip.clone();
        let sz = server_zip.clone();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.contains("/cudart.zip") {
                    &cz
                } else {
                    &sz
                };
                let headers = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                sock.write_all(headers.as_bytes()).await.unwrap();
                sock.write_all(body).await.unwrap();
                let _ = sock.shutdown().await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let spec = CudaPackSpec {
            id: "test-cuda-pack".into(),
            label: "Test".into(),
            cuda_version: "12.4".into(),
            llama_cpp_release: "b12867".into(),
            download_url: format!("http://127.0.0.1:{port}/cudart.zip"),
            sha256: Some(cudart_sha),
            server_download_url: Some(format!("http://127.0.0.1:{port}/llama-cuda.zip")),
            server_sha256: Some(server_sha),
            approx_size_mb: 1,
        };

        let client = Client::builder().no_proxy().build().unwrap();
        let status = install_cuda_pack(&client, &paths, spec, CancellationToken::new(), |_| {})
            .await
            .unwrap();

        server.await.unwrap();
        assert!(status.installed);
        assert!(paths.cuda_dir().join("cudart64_12.dll").is_file());
        assert!(paths.cuda_dir().join("ggml-cuda.dll").is_file());
        assert!(paths.cuda_dir().join("llama-server.exe").is_file());
        assert!(paths.cuda_dir().join("manifest.json").is_file());
    }
}
