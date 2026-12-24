import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

function resolveBashExecutable() {
  if (process.platform !== 'win32') {
    return 'bash';
  }

  const candidates = [];
  if (process.env.BASH_PATH) {
    candidates.push(process.env.BASH_PATH);
  }

  const programFiles = process.env.ProgramFiles || 'C:\\Program Files';
  const programFilesX86 = process.env['ProgramFiles(x86)'] || 'C:\\Program Files (x86)';
  const localAppData = process.env.LOCALAPPDATA;

  candidates.push(
    path.join(programFiles, 'Git', 'bin', 'bash.exe'),
    path.join(programFiles, 'Git', 'usr', 'bin', 'bash.exe'),
    path.join(programFilesX86, 'Git', 'bin', 'bash.exe'),
    path.join(programFilesX86, 'Git', 'usr', 'bin', 'bash.exe'),
  );
  if (localAppData) {
    candidates.push(
      path.join(localAppData, 'Programs', 'Git', 'bin', 'bash.exe'),
      path.join(localAppData, 'Programs', 'Git', 'usr', 'bin', 'bash.exe'),
    );
  }

  const gitExec = spawnSync('git', ['--exec-path'], { encoding: 'utf8' });
  if (gitExec.status === 0 && gitExec.stdout) {
    const gitRoot = path.resolve(gitExec.stdout.trim(), '..', '..', '..');
    candidates.push(
      path.join(gitRoot, 'bin', 'bash.exe'),
      path.join(gitRoot, 'usr', 'bin', 'bash.exe'),
    );
  }

  for (const candidate of candidates) {
    if (candidate && fs.existsSync(candidate)) {
      const probe = spawnSync(candidate, ['-c', 'true'], { encoding: 'utf8' });
      if (probe.status === 0) {
        return candidate;
      }
    }
  }

  return 'bash';
}

const BASH_EXECUTABLE = resolveBashExecutable();

function runBash(args) {
  return new Promise((resolve, reject) => {
    const child = spawn(BASH_EXECUTABLE, args, { stdio: ['ignore', 'pipe', 'pipe'] });
    let stdout = '';
    let stderr = '';
    child.stdout.on('data', (chunk) => {
      stdout += chunk.toString();
    });
    child.stderr.on('data', (chunk) => {
      stderr += chunk.toString();
    });
    child.on('error', reject);
    child.on('close', (status) => resolve({ status, stdout, stderr }));
  });
}

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');
const LOCK_PATH = path.join(REPO_ROOT, 'scripts/sidecars.lock.json');
const SH_SCRIPT = path.join(REPO_ROOT, 'scripts/fetch-sidecars.sh');
const PS1_SCRIPT = path.join(REPO_ROOT, 'scripts/fetch-sidecars.ps1');
const TAURI_CONF_PATH = path.join(REPO_ROOT, 'src-tauri/tauri.conf.json');
const WORKFLOW_PATH = path.join(REPO_ROOT, '.github/workflows/windows-build.yml');
const RELEASE_WORKFLOW_PATH = path.join(REPO_ROOT, '.github/workflows/release.yml');

function sha256File(filePath) {
  return crypto.createHash('sha256').update(fs.readFileSync(filePath)).digest('hex');
}

function createTarGz(outPath, files) {
  const stageDir = fs.mkdtempSync(path.join(os.tmpdir(), 'fyby-tar-stage-'));
  try {
    for (const [relPath, spec] of Object.entries(files)) {
      const fullPath = path.join(stageDir, relPath);
      fs.mkdirSync(path.dirname(fullPath), { recursive: true });
      const content = typeof spec === 'string' ? spec : spec.content;
      fs.writeFileSync(fullPath, content);
      if (typeof spec !== 'string' && spec.mode) {
        fs.chmodSync(fullPath, spec.mode);
      }
    }
    execFileSync('tar', ['-czf', outPath, '-C', stageDir, '.']);
  } finally {
    fs.rmSync(stageDir, { recursive: true, force: true });
  }
}

test('sidecars.lock.json defines all 13 archives with valid URLs and 64-char lowercase SHA-256 digests', () => {
  const manifest = JSON.parse(fs.readFileSync(LOCK_PATH, 'utf8'));
  assert.equal(manifest.schemaVersion, 1);

  const expected = {
    'macos-arm64': ['llama', 'piper1-gpl', 'whisper', 'sd', 'sd-ggml'],
    'macos-x64': ['llama', 'piper', 'piper-phonemize', 'whisper'],
    'windows-x64': ['llama', 'piper', 'whisper', 'sd'],
  };

  assert.deepEqual(Object.keys(manifest.targets).sort(), Object.keys(expected).sort());

  for (const [target, entries] of Object.entries(expected)) {
    assert.deepEqual(Object.keys(manifest.targets[target]).sort(), [...entries].sort());
    for (const entryName of entries) {
      const entry = manifest.targets[target][entryName];
      assert.ok(entry.release || entry.commit, `${target}/${entryName} must have release or commit`);
      assert.match(entry.url, /^https:\/\/github\.com\//);
      assert.match(entry.sha256, /^[0-9a-f]{64}$/);
    }
  }

  // macOS arm64 sd-cli must be built from SHA-256-locked source tarballs (never the macOS-26 prebuilt zip)
  const macSd = manifest.targets['macos-arm64'].sd;
  const macSdGgml = manifest.targets['macos-arm64']['sd-ggml'];
  assert.match(macSd.commit, /^[0-9a-f]{40}$/);
  assert.match(macSd.url, /^https:\/\/github\.com\/leejet\/stable-diffusion\.cpp\/archive\/[0-9a-f]{40}\.tar\.gz$/);
  assert.ok(!macSd.url.includes('macOS-26'), 'macos-arm64 sd must not use broken macOS-26 zip');
  assert.match(macSdGgml.commit, /^[0-9a-f]{40}$/);
  assert.match(macSdGgml.url, /^https:\/\/github\.com\/leejet\/ggml\/archive\/[0-9a-f]{40}\.tar\.gz$/);

  // macOS arm64 & x64 pin whisper.cpp v1.9.6 source archive; Windows x64 pins prebuilt b5907 zip
  for (const target of ['macos-arm64', 'macos-x64']) {
    const w = manifest.targets[target].whisper;
    assert.equal(w.release, 'v1.9.6', `${target}/whisper must pin v1.9.6`);
    assert.equal(
      w.url,
      'https://github.com/ggml-org/whisper.cpp/archive/refs/tags/v1.9.6.tar.gz',
      `${target}/whisper must reference v1.9.6 source tarball`,
    );
  }
  const winWhisper = manifest.targets['windows-x64'].whisper;
  assert.equal(winWhisper.release, 'b5907', 'windows-x64/whisper must pin prebuilt b5907');
  assert.equal(
    winWhisper.url,
    'https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip',
    'windows-x64/whisper must reference prebuilt b5907 zip (contains whisper-server.exe, whisper-cli.exe, and portable ggml-cpu-*.dll)',
  );
});

test('CI workflows, Tauri config, and fetch scripts enforce SHA-256, macOS 13.3 floor, and static sd-cli/whisper-cli', () => {
  const tauriConf = JSON.parse(fs.readFileSync(TAURI_CONF_PATH, 'utf8'));
  assert.equal(tauriConf.bundle?.macOS?.minimumSystemVersion, '13.3');

  for (const wfPath of [WORKFLOW_PATH, RELEASE_WORKFLOW_PATH]) {
    const workflow = fs.readFileSync(wfPath, 'utf8');
    assert.ok(!workflow.includes('--allow-unverified'), `${wfPath} must not pass --allow-unverified`);
    assert.ok(!workflow.includes('-AllowUnverified'), `${wfPath} must not pass -AllowUnverified`);
    assert.ok(
      !workflow.includes('brew install whisper-cpp'),
      `${wfPath} must not install unpinned Homebrew whisper-cpp`,
    );
    assert.ok(
      workflow.includes('LSMinimumSystemVersion'),
      `${wfPath} must verify LSMinimumSystemVersion against Mach-O minos`,
    );
    assert.ok(
      workflow.includes('vtool -show-build'),
      `${wfPath} must inspect Mach-O minos via vtool -show-build`,
    );
    assert.ok(
      workflow.includes('env -u DYLD_LIBRARY_PATH'),
      `${wfPath} must smoke-test macOS sidecars without DYLD_LIBRARY_PATH`,
    );
    assert.ok(
      workflow.includes('whisper-server'),
      `${wfPath} must verify bundled whisper-server on macOS`,
    );
    assert.ok(
      workflow.includes('sd-server'),
      `${wfPath} must verify bundled sd-server on macOS arm64`,
    );
  }

  const sh = fs.readFileSync(SH_SCRIPT, 'utf8');
  assert.ok(!sh.includes('brew --prefix whisper-cpp'), 'fetch-sidecars.sh must not copy Homebrew whisper-cpp');
  assert.ok(!sh.includes('BREW_WHISPER_PREFIX'), 'fetch-sidecars.sh must not reference Homebrew whisper prefix');
  assert.ok(!sh.includes('macOS-26'), 'fetch-sidecars.sh must not reference broken macOS-26 sd zip');
  assert.ok(!sh.includes('MACOSX_DEPLOYMENT_TARGET="11.3"'), 'fetch-sidecars.sh must align deployment target to 13.3');
  assert.ok(sh.includes('MACOSX_DEPLOYMENT_TARGET="13.3"'), 'fetch-sidecars.sh must set MACOSX_DEPLOYMENT_TARGET=13.3');
  assert.ok(sh.includes('-DCMAKE_OSX_DEPLOYMENT_TARGET=13.3'), 'fetch-sidecars.sh must pass -DCMAKE_OSX_DEPLOYMENT_TARGET=13.3');
  assert.ok(sh.includes('-DGGML_METAL_MACOSX_VERSION_MIN=13.3'), 'fetch-sidecars.sh must pass -DGGML_METAL_MACOSX_VERSION_MIN=13.3');
  assert.ok(sh.includes('-DBUILD_SHARED_LIBS=OFF'), 'fetch-sidecars.sh must build static standalone sidecars');
  assert.ok(sh.includes('-DSD_BUILD_SHARED_LIBS=OFF'), 'fetch-sidecars.sh must build static sd-cli');
  assert.ok(sh.includes('-DSD_BUILD_SHARED_GGML_LIB=OFF'), 'fetch-sidecars.sh must build static ggml for sd-cli');
  assert.ok(sh.includes('-DSD_METAL=ON'), 'fetch-sidecars.sh must enable Metal for arm64 sd-cli');
  assert.ok(sh.includes('-DGGML_METAL_EMBED_LIBRARY=ON'), 'fetch-sidecars.sh must embed Metal shaders');
  assert.ok(sh.includes('-DSD_WEBP=OFF'), 'fetch-sidecars.sh must disable WebP for standalone sd-cli');
  assert.ok(sh.includes('-DSD_WEBM=OFF'), 'fetch-sidecars.sh must disable WebM for standalone sd-cli');
  assert.ok(sh.includes('-DSD_SERVER_BUILD_FRONTEND=OFF'), 'fetch-sidecars.sh must disable sd-server frontend');
  assert.ok(sh.includes('install_name_tool -add_rpath'), 'fetch-sidecars.sh must patch LC_RPATH for x64 piper');
  assert.ok(sh.includes('codesign --force --sign -'), 'fetch-sidecars.sh must ad-hoc codesign patched Mach-O binaries');
  assert.ok(sh.includes('env -u DYLD_LIBRARY_PATH'), 'fetch-sidecars.sh must smoke-test sidecars without DYLD_LIBRARY_PATH');
  assert.ok(sh.includes('sd/sd-cli'), 'fetch-sidecars.sh must verify sd/sd-cli');
  assert.ok(sh.includes('sd/sd-server'), 'fetch-sidecars.sh must verify sd/sd-server');
  assert.ok(sh.includes('--target sd-cli sd-server'), 'fetch-sidecars.sh must build both sd-cli and sd-server');
  assert.ok(sh.includes('-DWHISPER_BUILD_SERVER=ON'), 'fetch-sidecars.sh must enable whisper-server build');
  assert.ok(sh.includes('whisper/whisper-server'), 'fetch-sidecars.sh must verify whisper/whisper-server');

  const ps1 = fs.readFileSync(PS1_SCRIPT, 'utf8');
  assert.ok(ps1.includes('sidecars.lock.json'));
  assert.ok(ps1.includes('ConvertFrom-Json'));
  assert.ok(ps1.includes('Get-FileHash'));
  assert.ok(ps1.includes('-Algorithm SHA256'));
  assert.ok(ps1.includes('-AllowUnverified'));
  assert.ok(ps1.includes("$PSBoundParameters.ContainsKey('LlamaRelease')"));
  assert.ok(ps1.includes('whisper-server.exe'), 'fetch-sidecars.ps1 must bundle whisper-server.exe');
  assert.ok(ps1.includes('whisper-cli.exe'), 'fetch-sidecars.ps1 must bundle whisper-cli.exe');
  assert.ok(ps1.includes('whisper\\whisper-server.exe'), 'fetch-sidecars.ps1 must verify whisper\\whisper-server.exe');
  assert.ok(ps1.includes('whisper\\whisper-cli.exe'), 'fetch-sidecars.ps1 must verify whisper\\whisper-cli.exe');
  assert.ok(ps1.includes('sd-server.exe'), 'fetch-sidecars.ps1 must bundle sd-server.exe');
  assert.ok(ps1.includes('sd\\sd-server.exe'), 'fetch-sidecars.ps1 must verify sd\\sd-server.exe');
  assert.ok(!ps1.includes('-DGGML_VULKAN=OFF'), 'fetch-sidecars.ps1 must not silently build CPU-only whisper from source on Windows CI');
});

test('fetch-sidecars.sh rejects custom version overrides by default without modifying DEST_DIR', () => {
  const destDir = fs.mkdtempSync(path.join(os.tmpdir(), 'fyby-dest-guard-'));
  try {
    const sentinel = path.join(destDir, 'keep.txt');
    fs.writeFileSync(sentinel, 'untouched');

    const result = spawnSync(
      BASH_EXECUTABLE,
      [SH_SCRIPT, '--arch', 'x64', '--llama-release', 'b99999', '--dest-dir', destDir],
      { encoding: 'utf8' },
    );

    assert.equal(result.status, 1);
    assert.match(result.stderr, /--llama-sha256/);
    assert.match(result.stderr, /--allow-unverified/);
    assert.equal(fs.existsSync(sentinel), true);
  } finally {
    fs.rmSync(destDir, { recursive: true, force: true });
  }
});

test('fetch-sidecars.sh verifies checksums, aborts on 1-char mismatch, and fails closed on empty digest', async () => {
  const workDir = fs.mkdtempSync(path.join(os.tmpdir(), 'fyby-sidecar-test-'));
  const llamaTar = path.join(workDir, 'llama.tar.gz');
  const piperTar = path.join(workDir, 'piper.tar.gz');
  const phonemizeTar = path.join(workDir, 'phonemize.tar.gz');

  createTarGz(llamaTar, {
    'llama-server': { content: '#!/bin/sh\necho llama\n', mode: 0o755 },
    'libllama.dylib': 'fake-llama-dylib',
  });
  createTarGz(piperTar, {
    'piper': { content: '#!/bin/sh\necho piper\n', mode: 0o755 },
    'espeak-ng-data/phontab': 'fake-espeak',
  });
  createTarGz(phonemizeTar, {
    'libonnxruntime.1.14.1.dylib': 'fake-ort-dylib',
    'libpiper_phonemize.1.dylib': 'fake-phonemize-dylib',
    'libespeak-ng.1.dylib': 'fake-espeak-dylib',
  });

  const llamaSha = sha256File(llamaTar);
  const piperSha = sha256File(piperTar);
  const phonemizeSha = sha256File(phonemizeTar);

  const filesByRoute = {
    '/llama.tar.gz': llamaTar,
    '/piper.tar.gz': piperTar,
    '/phonemize.tar.gz': phonemizeTar,
  };

  const server = http.createServer((req, res) => {
    const filePath = req.url ? filesByRoute[req.url] : undefined;
    if (!filePath) {
      res.writeHead(404);
      res.end('not found');
      return;
    }
    res.writeHead(200, { 'Content-Type': 'application/gzip' });
    fs.createReadStream(filePath).pipe(res);
  });

  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address();
  const baseUrl = `http://127.0.0.1:${port}`;

  try {
    // 1. Valid lockfile succeeds
    const validLockPath = path.join(workDir, 'valid.lock.json');
    fs.writeFileSync(
      validLockPath,
      JSON.stringify({
        schemaVersion: 1,
        targets: {
          'macos-x64': {
            llama: { release: 'test-1', url: `${baseUrl}/llama.tar.gz`, sha256: llamaSha },
            piper: { release: 'test-1', url: `${baseUrl}/piper.tar.gz`, sha256: piperSha },
            'piper-phonemize': { release: 'test-1', url: `${baseUrl}/phonemize.tar.gz`, sha256: phonemizeSha },
          },
        },
      }),
    );

    const okDest = path.join(workDir, 'dest-ok');
    const okRun = await runBash([
      SH_SCRIPT,
      '--arch',
      'x64',
      '--skip-whisper-engine',
      '--lock-file',
      validLockPath,
      '--dest-dir',
      okDest,
    ]);
    assert.equal(okRun.status, 0, okRun.stderr);
    assert.equal(fs.existsSync(path.join(okDest, 'llama-server')), true);
    assert.equal(fs.existsSync(path.join(okDest, 'piper')), true);
    assert.equal(fs.existsSync(path.join(okDest, 'libonnxruntime.1.14.1.dylib')), true);

    // 2. 1-character digest mismatch aborts before extraction with exit code 1
    const tamperedSha = (llamaSha[0] === 'a' ? 'b' : 'a') + llamaSha.slice(1);
    const badLockPath = path.join(workDir, 'bad.lock.json');
    fs.writeFileSync(
      badLockPath,
      JSON.stringify({
        schemaVersion: 1,
        targets: {
          'macos-x64': {
            llama: { release: 'test-1', url: `${baseUrl}/llama.tar.gz`, sha256: tamperedSha },
            piper: { release: 'test-1', url: `${baseUrl}/piper.tar.gz`, sha256: piperSha },
            'piper-phonemize': { release: 'test-1', url: `${baseUrl}/phonemize.tar.gz`, sha256: phonemizeSha },
          },
        },
      }),
    );

    const badDest = path.join(workDir, 'dest-bad');
    const badRun = await runBash([
      SH_SCRIPT,
      '--arch',
      'x64',
      '--skip-whisper-engine',
      '--lock-file',
      badLockPath,
      '--dest-dir',
      badDest,
    ]);
    assert.equal(badRun.status, 1);
    assert.ok(badRun.stderr.includes('macos-x64/llama'));
    assert.ok(badRun.stderr.includes(tamperedSha));
    assert.ok(badRun.stderr.includes(llamaSha));
    assert.equal(fs.existsSync(path.join(badDest, 'llama-server')), false);

    // 3. Empty digest fails closed with exit code 1
    const emptyLockPath = path.join(workDir, 'empty.lock.json');
    fs.writeFileSync(
      emptyLockPath,
      JSON.stringify({
        schemaVersion: 1,
        targets: {
          'macos-x64': {
            llama: { release: 'test-1', url: `${baseUrl}/llama.tar.gz`, sha256: '' },
            piper: { release: 'test-1', url: `${baseUrl}/piper.tar.gz`, sha256: piperSha },
            'piper-phonemize': { release: 'test-1', url: `${baseUrl}/phonemize.tar.gz`, sha256: phonemizeSha },
          },
        },
      }),
    );

    const emptyDest = path.join(workDir, 'dest-empty');
    const emptyRun = await runBash([
      SH_SCRIPT,
      '--arch',
      'x64',
      '--skip-whisper-engine',
      '--lock-file',
      emptyLockPath,
      '--dest-dir',
      emptyDest,
    ]);
    assert.equal(emptyRun.status, 1);
    assert.ok(emptyRun.stderr.includes('macos-x64/llama'));
    assert.equal(fs.existsSync(path.join(emptyDest, 'llama-server')), false);
  } finally {
    server.close();
    fs.rmSync(workDir, { recursive: true, force: true });
  }
});
