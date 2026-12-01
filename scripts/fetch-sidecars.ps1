<#
.SYNOPSIS
    Fetches all lean Windows x64 runtime sidecars bundled directly with FYBY (فای بای):
    1. llama.cpp Windows Vulkan + CPU release (`llama-server.exe` + ggml Vulkan/CPU DLLs)
       - Keeps the base Windows installer lean; NVIDIA CUDA DLLs are fetched on-demand
         into `%LOCALAPPDATA%\FYBY\backends\cuda\` at runtime.
    2. Piper Windows x64 native ONNX TTS binary (`piper.exe` + `onnxruntime.dll` + espeak-ng-data)
       - Zero Python required.
    3. whisper.cpp Windows x64 CLI (`whisper-cli.exe` + `whisper.dll` + `ggml*.dll`)
       - Bundled in isolated `bin\whisper\` so its ggml DLLs never conflict with llama-server.
    4. stable-diffusion.cpp Windows x64 Vulkan + CPU CLI (`sd-cli.exe` + `*.dll`)
       - Bundled in isolated `bin\sd\` so its ggml DLLs never conflict with llama-server or whisper-cli.
#>

param(
    [string]$LlamaRelease = "b12867",
    [string]$PiperRelease = "2023.11.14-2",
    [string]$WhisperRelease = "b5907",
    [string]$SdRelease = "master-1163-0915ceb",
    [string]$SdCommit = "0915ceb",
    [switch]$SkipImageEngine,
    [string]$DestDir = "$PSScriptRoot\..\src-tauri\resources\bin"
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
$DestDir = (Resolve-Path $DestDir).Path

Write-Host "==> Cleaning stale sidecars in $DestDir (preserving README.txt)..." -ForegroundColor Yellow
Get-ChildItem -Path $DestDir -Force | Where-Object { $_.Name -ne "README.txt" } | ForEach-Object {
    Remove-Item -Path $_.FullName -Recurse -Force
}

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) "fyby-sidecars-win-$LlamaRelease-$([System.Guid]::NewGuid().ToString('N').Substring(0, 8))"
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

try {
    Write-Host "==> Fetching llama.cpp ($LlamaRelease) Windows x64 Vulkan + CPU bundle..." -ForegroundColor Cyan
    $LlamaUrl = "https://github.com/ggml-org/llama.cpp/releases/download/$LlamaRelease/llama-$LlamaRelease-bin-win-vulkan-x64.zip"
    $LlamaZip = Join-Path $TmpDir "llama-vulkan.zip"
    Invoke-WebRequest -Uri $LlamaUrl -OutFile $LlamaZip -UseBasicParsing

    $LlamaExtract = Join-Path $TmpDir "llama"
    Expand-Archive -Path $LlamaZip -DestinationPath $LlamaExtract -Force

    Get-ChildItem -Path $LlamaExtract -Recurse -File | Where-Object {
        $_.Name -eq "llama-server.exe" -or $_.Extension -eq ".dll"
    } | ForEach-Object {
        Copy-Item -Path $_.FullName -Destination (Join-Path $DestDir $_.Name) -Force
    }

    Write-Host "==> Fetching Piper ($PiperRelease) Windows x64 ONNX CPU TTS binary..." -ForegroundColor Cyan
    $PiperUrl = "https://github.com/rhasspy/piper/releases/download/$PiperRelease/piper_windows_amd64.zip"
    $PiperZip = Join-Path $TmpDir "piper.zip"
    Invoke-WebRequest -Uri $PiperUrl -OutFile $PiperZip -UseBasicParsing

    $PiperExtract = Join-Path $TmpDir "piper"
    Expand-Archive -Path $PiperZip -DestinationPath $PiperExtract -Force

    $PiperRoot = Get-ChildItem -Path $PiperExtract -Directory | Select-Object -First 1
    if ($null -eq $PiperRoot) {
        $PiperRoot = Get-Item -Path $PiperExtract
    }
    Get-ChildItem -Path $PiperRoot.FullName -Force | Where-Object { $_.Name -ne "pkgconfig" } | ForEach-Object {
        Copy-Item -Path $_.FullName -Destination (Join-Path $DestDir $_.Name) -Recurse -Force
    }

    # Bundle whisper.cpp (`whisper-cli.exe` + `whisper.dll` + `ggml*.dll`) into isolated `bin\whisper\`
    $WhisperDestDir = Join-Path $DestDir "whisper"
    New-Item -ItemType Directory -Force -Path $WhisperDestDir | Out-Null
    Write-Host "==> Fetching whisper.cpp ($WhisperRelease) Windows x64 CLI into isolated bin\whisper\..." -ForegroundColor Cyan
    $WhisperUrl = "https://github.com/ggml-org/whisper.cpp/releases/download/$WhisperRelease/whisper-bin-x64.zip"
    $WhisperZip = Join-Path $TmpDir "whisper-bin-x64.zip"
    Invoke-WebRequest -Uri $WhisperUrl -OutFile $WhisperZip -UseBasicParsing

    $WhisperExtract = Join-Path $TmpDir "whisper"
    Expand-Archive -Path $WhisperZip -DestinationPath $WhisperExtract -Force

    Get-ChildItem -Path $WhisperExtract -Recurse -File | Where-Object {
        $_.Name -eq "whisper-cli.exe" -or $_.Name -eq "whisper.dll" -or $_.Name -like "ggml*.dll"
    } | ForEach-Object {
        Copy-Item -Path $_.FullName -Destination (Join-Path $WhisperDestDir $_.Name) -Force
    }

    if (-not $SkipImageEngine) {
        $SdDestDir = Join-Path $DestDir "sd"
        New-Item -ItemType Directory -Force -Path $SdDestDir | Out-Null
        Write-Host "==> Fetching stable-diffusion.cpp ($SdRelease) Windows x64 Vulkan bundle into isolated bin\sd\..." -ForegroundColor Cyan
        $SdUrl = "https://github.com/leejet/stable-diffusion.cpp/releases/download/$SdRelease/sd-master-$SdCommit-bin-win-vulkan-x64.zip"
        $SdZip = Join-Path $TmpDir "sd-vulkan.zip"
        Invoke-WebRequest -Uri $SdUrl -OutFile $SdZip -UseBasicParsing

        $SdExtract = Join-Path $TmpDir "sd"
        Expand-Archive -Path $SdZip -DestinationPath $SdExtract -Force

        Get-ChildItem -Path $SdExtract -Recurse -File | Where-Object {
            $_.Name -eq "sd-cli.exe" -or $_.Extension -eq ".dll"
        } | ForEach-Object {
            Copy-Item -Path $_.FullName -Destination (Join-Path $SdDestDir $_.Name) -Force
        }
    }

    # Verify all required sidecar payloads exist
    $Missing = @()
    if (-not (Test-Path -Path (Join-Path $DestDir "llama-server.exe") -PathType Leaf)) {
        $Missing += "llama-server.exe"
    }
    if (-not (Test-Path -Path (Join-Path $DestDir "piper.exe") -PathType Leaf)) {
        $Missing += "piper.exe"
    }
    if (-not (Test-Path -Path (Join-Path $DestDir "whisper\whisper-cli.exe") -PathType Leaf)) {
        $Missing += "whisper\whisper-cli.exe"
    }
    if (-not $SkipImageEngine -and -not (Test-Path -Path (Join-Path $DestDir "sd\sd-cli.exe") -PathType Leaf)) {
        $Missing += "sd\sd-cli.exe"
    }
    $EspeakDir = Join-Path $DestDir "espeak-ng-data"
    if (-not (Test-Path -Path $EspeakDir -PathType Container) -or ((Get-ChildItem -Path $EspeakDir -Force | Measure-Object).Count -eq 0)) {
        $Missing += "espeak-ng-data/"
    }

    if ($Missing.Count -gt 0) {
        Write-Error ("Sidecar verification failed. Missing required artifacts in {0}: {1}" -f $DestDir, ($Missing -join ", "))
        exit 1
    }

    Write-Host "==> All sidecars verified and ready in $DestDir" -ForegroundColor Green
    Get-ChildItem -Path $DestDir -File | Select-Object Name, Length | Format-Table -AutoSize
    Write-Host "  [whisper/]" -ForegroundColor Cyan
    Get-ChildItem -Path $WhisperDestDir -File | Select-Object Name, Length | Format-Table -AutoSize
    if (-not $SkipImageEngine) {
        Write-Host "  [sd/]" -ForegroundColor Cyan
        Get-ChildItem -Path (Join-Path $DestDir "sd") -File | Select-Object Name, Length | Format-Table -AutoSize
    }
}
finally {
    if (Test-Path $TmpDir) {
        Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
