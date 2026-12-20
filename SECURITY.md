# Security Policy

## Security & Privacy Architecture

FYBY Farsi is designed from the ground up as an **offline-first, privacy-preserving** desktop AI workstation:

- **Loopback-Only Local Inference:** `llama-server` and the opt-in Local OpenAI API Server bind strictly to `127.0.0.1` on an ephemeral or user-configured loopback port and require a fresh per-launch 256-bit random Bearer API key.
- **VPN & Proxy Isolation:** Local inference traffic uses a dedicated `reqwest` client with `.no_proxy()` so system proxies or VPNs cannot intercept loopback requests.
- **Sandboxed Live Artifacts:** HTML, SVG, and Mermaid live previews execute inside `<iframe sandbox="allow-scripts">` with an air-gapped inner CSP (`default-src 'none'`), preventing access to Tauri IPC, cookies, local storage, or the network.
- **Human-in-the-Loop MCP Tools:** Every Model Context Protocol (MCP) tool invocation requires explicit user approval (**Approve & Run** / **Deny**).
- **Verified Downloads:** HuggingFace LFS and runtime archives undergo SHA-256 verification and Zip-Slip path-traversal protection before extraction. Every bundled sidecar archive is pinned in [`scripts/sidecars.lock.json`](scripts/sidecars.lock.json) and rejected on any hash mismatch.
- **Release Build Provenance:** Release installers are published with a deterministic `SHA256SUMS.txt` and Sigstore build-provenance attestations (`actions/attest-build-provenance`). Verify a download with `gh attestation verify <installer> --repo fyby-io/FYBY-Farsi`.
- **Secret Hygiene:** Remote API keys and HuggingFace tokens are stored in local SQLite, never mirrored in `localStorage`, and automatically redacted from JSON backups. Each remote provider profile keeps its own isolated API key alongside its endpoint, so switching profiles never reuses another provider's credential.

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub Issues.

Instead, use **GitHub Private Vulnerability Reporting** under the **Security** tab of [`fyby-io/FYBY-Farsi`](https://github.com/fyby-io/FYBY-Farsi/security/advisories/new) with:

1. A clear description of the vulnerability and potential impact.
2. Step-by-step reproduction instructions or a minimal proof of concept.
3. Affected OS/architecture (Windows x64, macOS arm64, macOS x64) and FYBY version.

We will acknowledge reports promptly and coordinate a fix before public disclosure.
