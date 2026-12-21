import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SEMVER_RE = /^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$/;
const RELEASE_TAG_RE = /^v[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$/;

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function readCargoTomlVersion(cargoTomlPath) {
  const content = fs.readFileSync(cargoTomlPath, 'utf8');
  const lines = content.split(/\r?\n/);
  let inPackageSection = false;
  for (const line of lines) {
    const trimmed = line.trim();
    if (/^\[/.test(trimmed)) {
      inPackageSection = trimmed === '[package]';
      continue;
    }
    if (inPackageSection) {
      const match = trimmed.match(/^version\s*=\s*"([^"]+)"/);
      if (match) {
        return match[1];
      }
    }
  }
  throw new Error(`Could not find [package] version in ${cargoTomlPath}`);
}

function readCargoLockFybyVersion(cargoLockPath) {
  const content = fs.readFileSync(cargoLockPath, 'utf8');
  const blocks = content.split(/(?:^|\r?\n)\[\[package\]\]\r?\n/);
  const matches = [];
  for (const block of blocks.slice(1)) {
    const nameMatch = block.match(/^name\s*=\s*"([^"]+)"/m);
    if (nameMatch && nameMatch[1] === 'fyby') {
      const verMatch = block.match(/^version\s*=\s*"([^"]+)"/m);
      if (verMatch) {
        matches.push(verMatch[1]);
      }
    }
  }
  if (matches.length !== 1) {
    throw new Error(
      `Expected exactly 1 [[package]] entry for name = "fyby" in ${cargoLockPath}, found ${matches.length}`,
    );
  }
  return matches[0];
}

export function checkVersionParity({ rootDir, tag = '' } = {}) {
  const resolvedRoot = path.resolve(
    rootDir || path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'),
  );
  const errors = [];

  const packageJsonPath = path.join(resolvedRoot, 'package.json');
  const tauriConfPath = path.join(resolvedRoot, 'src-tauri', 'tauri.conf.json');
  const cargoTomlPath = path.join(resolvedRoot, 'src-tauri', 'Cargo.toml');
  const cargoLockPath = path.join(resolvedRoot, 'src-tauri', 'Cargo.lock');
  const readmePath = path.join(resolvedRoot, 'README.md');
  const changelogPath = path.join(resolvedRoot, 'CHANGELOG.md');

  const manifests = {
    'package.json': JSON.parse(fs.readFileSync(packageJsonPath, 'utf8')).version,
    'src-tauri/tauri.conf.json': JSON.parse(fs.readFileSync(tauriConfPath, 'utf8')).version,
    'src-tauri/Cargo.toml': readCargoTomlVersion(cargoTomlPath),
    'src-tauri/Cargo.lock': readCargoLockFybyVersion(cargoLockPath),
  };

  for (const [manifestPath, version] of Object.entries(manifests)) {
    if (typeof version !== 'string' || !SEMVER_RE.test(version)) {
      errors.push(`${manifestPath} has invalid semver version: ${String(version)}`);
    }
  }

  const version = manifests['package.json'];
  for (const [manifestPath, value] of Object.entries(manifests)) {
    if (value !== version) {
      errors.push(
        `Version mismatch: ${manifestPath} has "${value}", expected "${version}" (from package.json)`,
      );
    }
  }

  // Validate README.md download URLs and displayed filenames
  const readme = fs.readFileSync(readmePath, 'utf8');

  const forbiddenLatestMatches = readme.match(
    /https:\/\/github\.com\/fyby-io\/FYBY-Farsi\/releases\/latest\/download\/FYBY_[^\s"'<>)\]]+/g,
  );
  if (forbiddenLatestMatches && forbiddenLatestMatches.length > 0) {
    errors.push(
      `README.md contains self-destructing /releases/latest/download/FYBY_* URL(s): ${[...new Set(forbiddenLatestMatches)].join(', ')}. Use tag-pinned /releases/download/v${version}/FYBY_${version}_* instead.`,
    );
  }

  const expectedAssets = [
    `FYBY_${version}_x64-setup.exe`,
    `FYBY_${version}_aarch64.dmg`,
    `FYBY_${version}_x64.dmg`,
  ];
  const expectedUrls = expectedAssets.map(
    (asset) => `https://github.com/fyby-io/FYBY-Farsi/releases/download/v${version}/${asset}`,
  );
  const expectedUrlSet = new Set(expectedUrls);
  const expectedAssetSet = new Set(expectedAssets);

  const releaseDownloadUrls =
    readme.match(
      /https:\/\/github\.com\/fyby-io\/FYBY-Farsi\/releases\/download\/[^\s"'<>)\]]+\/FYBY_[^\s"'<>)\]]+/g,
    ) || [];

  for (const url of new Set(releaseDownloadUrls)) {
    if (!expectedUrlSet.has(url)) {
      errors.push(
        `README.md release download URL "${url}" does not match expected v${version} assets (${expectedUrls.join(', ')})`,
      );
    }
  }

  for (const expectedUrl of expectedUrls) {
    if (!releaseDownloadUrls.includes(expectedUrl)) {
      errors.push(`README.md is missing tag-pinned download URL: ${expectedUrl}`);
    }
  }

  const codeFilenames = [...readme.matchAll(/<code>(FYBY_[^<]+\.(?:exe|dmg))<\/code>/g)].map(
    (m) => m[1],
  );
  for (const filename of new Set(codeFilenames)) {
    if (!expectedAssetSet.has(filename)) {
      errors.push(
        `README.md <code> filename "${filename}" does not match expected version ${version}`,
      );
    }
  }
  for (const expectedAsset of expectedAssets) {
    if (!codeFilenames.includes(expectedAsset)) {
      errors.push(`README.md is missing <code>${expectedAsset}</code> display filename`);
    }
  }

  // Catch any stray FYBY_<ver>_*.exe/.dmg reference anywhere else in README.md
  const allInstallerMentions =
    readme.match(/\bFYBY_[0-9][0-9A-Za-z._-]*\.(?:exe|dmg)\b/g) || [];
  for (const mention of new Set(allInstallerMentions)) {
    if (!expectedAssetSet.has(mention)) {
      errors.push(
        `README.md mentions mismatched installer filename "${mention}" (expected version ${version})`,
      );
    }
  }

  if (tag) {
    if (!RELEASE_TAG_RE.test(tag)) {
      errors.push(`Invalid release tag "${tag}". Expected format matching vX.Y.Z or vX.Y.Z-pre.`);
    } else {
      const tagVersion = tag.slice(1);
      if (tagVersion !== version) {
        errors.push(
          `Release tag "${tag}" (version "${tagVersion}") does not match manifest version "${version}"`,
        );
      }

      const isPrerelease = tagVersion.includes('-');
      if (!isPrerelease) {
        const changelog = fs.readFileSync(changelogPath, 'utf8');
        const headingRe = new RegExp(`^## \\[${escapeRegExp(tagVersion)}\\](?:\\s|$)`, 'm');
        if (!headingRe.test(changelog)) {
          errors.push(`CHANGELOG.md is missing release heading "## [${tagVersion}]"`);
        }
      }
    }
  }

  return {
    ok: errors.length === 0,
    version,
    manifests,
    expectedAssets,
    errors,
  };
}

function parseCliArgs(argv) {
  let rootDir = '';
  let tag = '';
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--root') {
      rootDir = argv[i + 1] || '';
      i += 1;
    } else if (arg.startsWith('--root=')) {
      rootDir = arg.slice('--root='.length);
    } else if (arg === '--tag') {
      tag = argv[i + 1] || '';
      i += 1;
    } else if (arg.startsWith('--tag=')) {
      tag = arg.slice('--tag='.length);
    } else if (arg === '-h' || arg === '--help') {
      console.log('Usage: node scripts/check-version-parity.mjs [--root <dir>] [--tag <vX.Y.Z>]');
      process.exit(0);
    } else {
      console.error(`Unknown argument: ${arg}`);
      process.exit(1);
    }
  }
  return { rootDir, tag };
}

const isDirectRun =
  process.argv[1] && path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url));

if (isDirectRun) {
  try {
    const { rootDir, tag } = parseCliArgs(process.argv.slice(2));
    const result = checkVersionParity({ rootDir: rootDir || undefined, tag });
    if (!result.ok) {
      for (const err of result.errors) {
        console.error(`Error: ${err}`);
      }
      process.exit(1);
    }
    const tagSummary = tag ? ` (tag ${tag})` : '';
    console.log(
      `Verified version parity across manifests & README.md: ${result.version}${tagSummary}`,
    );
  } catch (err) {
    console.error(`Error: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }
}
