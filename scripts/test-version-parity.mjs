import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { checkVersionParity } from './check-version-parity.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');
const SCRIPT_PATH = path.join(__dirname, 'check-version-parity.mjs');

function withFixture(overrides, fn) {
  const {
    packageVersion = '0.2.0',
    tauriVersion = '0.2.0',
    cargoTomlVersion = '0.2.0',
    cargoLockVersion = '0.2.0',
    readme = [
      '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.0/FYBY_0.2.0_x64-setup.exe">Win</a>',
      '<code>FYBY_0.2.0_x64-setup.exe</code>',
      '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.0/FYBY_0.2.0_aarch64.dmg">Mac ARM</a>',
      '<code>FYBY_0.2.0_aarch64.dmg</code>',
      '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.0/FYBY_0.2.0_x64.dmg">Mac x64</a>',
      '<code>FYBY_0.2.0_x64.dmg</code>',
    ].join('\n'),
    changelog = '# Changelog\n\n## [Unreleased]\n\n## [0.2.0] — 2026-12-20\n',
  } = overrides || {};

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'fyby-version-parity-'));
  try {
    fs.mkdirSync(path.join(dir, 'src-tauri'), { recursive: true });
    fs.writeFileSync(
      path.join(dir, 'package.json'),
      JSON.stringify({ name: 'fyby', version: packageVersion }, null, 2),
    );
    fs.writeFileSync(
      path.join(dir, 'src-tauri', 'tauri.conf.json'),
      JSON.stringify({ productName: 'FYBY', version: tauriVersion }, null, 2),
    );
    fs.writeFileSync(
      path.join(dir, 'src-tauri', 'Cargo.toml'),
      `[package]\nname = "fyby"\nversion = "${cargoTomlVersion}"\n\n[dependencies]\nserde = { version = "1" }\n`,
    );
    fs.writeFileSync(
      path.join(dir, 'src-tauri', 'Cargo.lock'),
      `version = 4\n\n[[package]]\nname = "other"\nversion = "0.1.0"\n\n[[package]]\nname = "fyby"\nversion = "${cargoLockVersion}"\n`,
    );
    fs.writeFileSync(path.join(dir, 'README.md'), readme);
    fs.writeFileSync(path.join(dir, 'CHANGELOG.md'), changelog);
    return fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

test('passes cleanly on the repository with and without --tag', () => {
  const pkgVersion = JSON.parse(
    fs.readFileSync(path.join(REPO_ROOT, 'package.json'), 'utf8'),
  ).version;
  const res = checkVersionParity({ rootDir: REPO_ROOT });
  assert.equal(res.ok, true, res.errors.join('\n'));
  assert.equal(res.version, pkgVersion);

  const tagged = checkVersionParity({ rootDir: REPO_ROOT, tag: `v${res.version}` });
  assert.equal(tagged.ok, true, tagged.errors.join('\n'));

  const cli = spawnSync(process.execPath, [SCRIPT_PATH, '--tag', `v${res.version}`], {
    encoding: 'utf8',
  });
  assert.equal(cli.status, 0, cli.stderr);
  assert.match(cli.stdout, /Verified version parity/);
});

test('rejects a stale Cargo.lock fyby version', () => {
  withFixture({ cargoLockVersion: '0.1.0' }, (dir) => {
    const res = checkVersionParity({ rootDir: dir });
    assert.equal(res.ok, false);
    assert.ok(res.errors.some((e) => e.includes('src-tauri/Cargo.lock')));
  });
});

test('rejects self-destructing /releases/latest/download/FYBY_* links in README.md', () => {
  withFixture(
    {
      readme: [
        '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/latest/download/FYBY_0.2.0_x64-setup.exe">Win</a>',
        '<code>FYBY_0.2.0_x64-setup.exe</code>',
        '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.0/FYBY_0.2.0_aarch64.dmg">Mac ARM</a>',
        '<code>FYBY_0.2.0_aarch64.dmg</code>',
        '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.0/FYBY_0.2.0_x64.dmg">Mac x64</a>',
        '<code>FYBY_0.2.0_x64.dmg</code>',
      ].join('\n'),
    },
    (dir) => {
      const res = checkVersionParity({ rootDir: dir });
      assert.equal(res.ok, false);
      assert.ok(res.errors.some((e) => e.includes('/releases/latest/download/FYBY_*')));
    },
  );
});

test('rejects mismatched README.md installer filenames and CLI exits non-zero', () => {
  withFixture(
    {
      readme: [
        '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.0/FYBY_0.2.0_x64-setup.exe">Win</a>',
        '<code>FYBY_0.1.0_x64-setup.exe</code>',
        '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.0/FYBY_0.2.0_aarch64.dmg">Mac ARM</a>',
        '<code>FYBY_0.2.0_aarch64.dmg</code>',
        '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.0/FYBY_0.2.0_x64.dmg">Mac x64</a>',
        '<code>FYBY_0.2.0_x64.dmg</code>',
      ].join('\n'),
    },
    (dir) => {
      const cli = spawnSync(process.execPath, [SCRIPT_PATH, '--root', dir], { encoding: 'utf8' });
      assert.equal(cli.status, 1);
      assert.match(cli.stderr, /FYBY_0\.1\.0_x64-setup\.exe/);
    },
  );
});

test('enforces --tag match and CHANGELOG heading on stable tags, skipping CHANGELOG on prereleases', () => {
  withFixture({ changelog: '# Changelog\n\n## [Unreleased]\n' }, (dir) => {
    const badTag = checkVersionParity({ rootDir: dir, tag: 'v0.3.0' });
    assert.equal(badTag.ok, false);
    assert.ok(badTag.errors.some((e) => e.includes('does not match manifest version')));

    const missingChangelog = checkVersionParity({ rootDir: dir, tag: 'v0.2.0' });
    assert.equal(missingChangelog.ok, false);
    assert.ok(missingChangelog.errors.some((e) => e.includes('CHANGELOG.md')));
  });

  withFixture(
    {
      packageVersion: '0.3.0-rc.1',
      tauriVersion: '0.3.0-rc.1',
      cargoTomlVersion: '0.3.0-rc.1',
      cargoLockVersion: '0.3.0-rc.1',
      readme: [
        '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.3.0-rc.1/FYBY_0.3.0-rc.1_x64-setup.exe">Win</a>',
        '<code>FYBY_0.3.0-rc.1_x64-setup.exe</code>',
        '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.3.0-rc.1/FYBY_0.3.0-rc.1_aarch64.dmg">Mac ARM</a>',
        '<code>FYBY_0.3.0-rc.1_aarch64.dmg</code>',
        '<a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.3.0-rc.1/FYBY_0.3.0-rc.1_x64.dmg">Mac x64</a>',
        '<code>FYBY_0.3.0-rc.1_x64.dmg</code>',
      ].join('\n'),
      changelog: '# Changelog\n\n## [Unreleased]\n',
    },
    (dir) => {
      const preRes = checkVersionParity({ rootDir: dir, tag: 'v0.3.0-rc.1' });
      assert.equal(preRes.ok, true, preRes.errors.join('\n'));
    },
  );
});
