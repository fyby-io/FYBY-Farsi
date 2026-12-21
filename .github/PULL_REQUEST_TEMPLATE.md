## Summary
<!-- Describe what this PR changes and why. -->

## Type of Change
- [ ] Bug fix
- [ ] New feature / UX polish
- [ ] Persian / RTL typography or localization improvement
- [ ] Documentation / build / CI

## Verification
- [ ] `pnpm check` (Biome lint, format & import order) passes with 0 errors
- [ ] `pnpm typecheck` passes with 0 errors
- [ ] `pnpm test` passes
- [ ] `node scripts/test-sidecars-lock.mjs` passes (if sidecar scripts or `scripts/sidecars.lock.json` changed)
- [ ] `node scripts/test-version-parity.mjs` passes
- [ ] `node scripts/check-version-parity.mjs` passes
- [ ] `pnpm build` succeeds
- [ ] `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check` reports no diffs
- [ ] `cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` passes
- [ ] `cargo test --locked --manifest-path src-tauri/Cargo.toml` passes with 0 warnings
- [ ] Tested in **Black carpet**, **Cream carpet**, and **Plain dark** (for UI changes)
- [ ] Tested in both **Farsi (RTL)** and **English (LTR)** (for UI changes)

## License & Brand Confirmation
- [ ] I confirm my contribution complies with [`LICENSE`](https://github.com/fyby-io/FYBY-Farsi/blob/main/LICENSE) (Non-Commercial & Brand-Protected License) and does not misuse FYBY brand assets.
