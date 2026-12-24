<#
.SYNOPSIS
    Fetches all lean Windows x64 runtime sidecars bundled directly with FYBY (فای بای):
    1. llama.cpp Windows Vulkan + CPU release (`llama-server.exe` + ggml Vulkan/CPU DLLs)
       - Keeps the base Windows installer lean; NVIDIA CUDA DLLs are fetched on-demand
         into `%LOCALAPPDATA%\FYBY\backends\cuda\` at runtime.
    2. Piper Windows x64 native ONNX TTS binary (`piper.exe` + `onnxruntime.dll` + espeak-ng-data)
       - Zero Python required.
    3. whisper.cpp Windows x64 STT (`whisper-server.exe` + `whisper-cli.exe` + `whisper.dll` + `ggml*.dll`)
       - Bundled in isolated `bin\whisper\` from SHA-256-pinned prebuilt `whisper-bin-x64.zip` (with portable
         CPU backend variants) so its ggml DLLs never conflict with llama-server.
    4. stable-diffusion.cpp Windows x64 Vulkan + CPU (`sd-server.exe` + `sd-cli.exe` + `*.dll`)
       - Bundled in isolated `bin\sd\` so its ggml DLLs never conflict with llama-server or whisper-cli.
#>

param(
    [string]$LockFile = "$PSScriptRoot\sidecars.lock.json",
    [string]$LlamaRelease,
    [string]$LlamaSha256,
    [string]$PiperRelease,
    [string]$PiperSha256,
    [string]$WhisperRelease,
    [string]$WhisperSha256,
    [string]$SdRelease,
    [string]$SdCommit,
    [string]$SdSha256,
    [switch]$AllowUnverified,
    [switch]$SkipImageEngine,
    [string]$DestDir = "$PSScriptRoot\..\src-tauri\resources\bin"
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

if (-not (Test-Path -Path $LockFile -PathType Leaf)) {
    [Console]::Error.WriteLine("Error: sidecar lock manifest not found at $LockFile")
    exit 1
}

$Manifest = Get-Content -Path $LockFile -Raw -Encoding UTF8 | ConvertFrom-Json
$WinTargets = $Manifest.targets.'windows-x64'
if ($null -eq $WinTargets) {
    [Console]::Error.WriteLine("Error: sidecar lock manifest is missing 'targets.windows-x64' in $LockFile")
    exit 1
}

function Assert-OverrideGuard {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [Parameter(Mandatory = $true)][bool]$Overridden,
        [Parameter(Mandatory = $true)][string]$ShaParamName,
        [string]$SuppliedSha
    )

    if ($Overridden -and [string]::IsNullOrWhiteSpace($SuppliedSha) -and (-not $AllowUnverified)) {
        [Console]::Error.WriteLine("Error: custom version override for '$Name' requires -$ShaParamName <sha256> or -AllowUnverified for local testing.")
        exit 1
    }
}

$LlamaOverridden = $PSBoundParameters.ContainsKey('LlamaRelease')
$PiperOverridden = $PSBoundParameters.ContainsKey('PiperRelease')
$WhisperOverridden = $PSBoundParameters.ContainsKey('WhisperRelease')
$SdOverridden = $PSBoundParameters.ContainsKey('SdRelease') -or $PSBoundParameters.ContainsKey('SdCommit')

Assert-OverrideGuard -Name "llama.cpp" -Overridden $LlamaOverridden -ShaParamName "LlamaSha256" -SuppliedSha $LlamaSha256
Assert-OverrideGuard -Name "rhasspy/piper" -Overridden $PiperOverridden -ShaParamName "PiperSha256" -SuppliedSha $PiperSha256
Assert-OverrideGuard -Name "whisper.cpp" -Overridden $WhisperOverridden -ShaParamName "WhisperSha256" -SuppliedSha $WhisperSha256
Assert-OverrideGuard -Name "stable-diffusion.cpp" -Overridden $SdOverridden -ShaParamName "SdSha256" -SuppliedSha $SdSha256

function Download-VerifiedArchive {
    param(
        [Parameter(Mandatory = $true)][string]$TargetName,
        [Parameter(Mandatory = $true)][string]$Url,
        [Parameter(Mandatory = $true)][string]$OutFile,
        [string]$ExpectedSha256,
        [bool]$Unverified = $false
    )

    if ([string]::IsNullOrWhiteSpace($Url)) {
        [Console]::Error.WriteLine("Error: missing download URL for $TargetName.")
        exit 1
    }

    $NormalizedExpected = ""
    if (-not [string]::IsNullOrWhiteSpace($ExpectedSha256)) {
        $NormalizedExpected = $ExpectedSha256.Trim().ToLowerInvariant()
    }

    if ((-not $Unverified) -or (-not [string]::IsNullOrWhiteSpace($NormalizedExpected))) {
        if ([string]::IsNullOrWhiteSpace($NormalizedExpected) -or ($NormalizedExpected -notmatch '^[0-9a-f]{64}$')) {
            if (Test-Path -Path $OutFile) {
                Remove-Item -Path $OutFile -Force -ErrorAction SilentlyContinue
            }
            $ExpectedDisplay = if ([string]::IsNullOrWhiteSpace($NormalizedExpected)) { "<missing>" } else { $NormalizedExpected }
            [Console]::Error.WriteLine("Error: missing or invalid SHA-256 digest for $TargetName.")
            [Console]::Error.WriteLine("  Target:   $TargetName")
            [Console]::Error.WriteLine("  Expected: $ExpectedDisplay")
            [Console]::Error.WriteLine("  Actual:   <not downloaded>")
            exit 1
        }
    }

    Invoke-WebRequest -Uri $Url -OutFile $OutFile -UseBasicParsing

    if ($Unverified -and [string]::IsNullOrWhiteSpace($NormalizedExpected)) {
        Write-Warning "Skipping SHA-256 verification for $TargetName (-AllowUnverified)."
        return
    }

    $ActualSha256 = (Get-FileHash -Path $OutFile -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($ActualSha256 -ne $NormalizedExpected) {
        Remove-Item -Path $OutFile -Force -ErrorAction SilentlyContinue
        [Console]::Error.WriteLine("Error: SHA-256 checksum mismatch for $TargetName!")
        [Console]::Error.WriteLine("  Target:   $TargetName")
        [Console]::Error.WriteLine("  URL:      $Url")
        [Console]::Error.WriteLine("  Expected: $NormalizedExpected")
        [Console]::Error.WriteLine("  Actual:   $ActualSha256")
        exit 1
    }

    Write-Host "    Verified SHA-256 ($TargetName): $ActualSha256" -ForegroundColor DarkGray
}

if ($LlamaOverridden) {
    $LlamaUrl = "https://github.com/ggml-org/llama.cpp/releases/download/$LlamaRelease/llama-$LlamaRelease-bin-win-vulkan-x64.zip"
    $LlamaExpectedSha = $LlamaSha256
    $LlamaUnverified = [bool]$AllowUnverified
} else {
    $LlamaRelease = $WinTargets.llama.release
    $LlamaUrl = $WinTargets.llama.url
    $LlamaExpectedSha = if (-not [string]::IsNullOrWhiteSpace($LlamaSha256)) { $LlamaSha256 } else { $WinTargets.llama.sha256 }
    $LlamaUnverified = $false
}

if ($PiperOverridden) {
    $PiperUrl = "https://github.com/rhasspy/piper/releases/download/$PiperRelease/piper_windows_amd64.zip"
    $PiperExpectedSha = $PiperSha256
    $PiperUnverified = [bool]$AllowUnverified
} else {
    $PiperRelease = $WinTargets.piper.release
    $PiperUrl = $WinTargets.piper.url
    $PiperExpectedSha = if (-not [string]::IsNullOrWhiteSpace($PiperSha256)) { $PiperSha256 } else { $WinTargets.piper.sha256 }
    $PiperUnverified = $false
}

if ($WhisperOverridden) {
    $WhisperUrl = "https://github.com/ggml-org/whisper.cpp/releases/download/$WhisperRelease/whisper-bin-x64.zip"
    $WhisperExpectedSha = $WhisperSha256
    $WhisperUnverified = [bool]$AllowUnverified
} else {
    $WhisperRelease = $WinTargets.whisper.release
    $WhisperUrl = $WinTargets.whisper.url
    $WhisperExpectedSha = if (-not [string]::IsNullOrWhiteSpace($WhisperSha256)) { $WhisperSha256 } else { $WinTargets.whisper.sha256 }
    $WhisperUnverified = $false
}

if ($SdOverridden) {
    if ([string]::IsNullOrWhiteSpace($SdRelease)) { $SdRelease = $WinTargets.sd.release }
    if ([string]::IsNullOrWhiteSpace($SdCommit)) { $SdCommit = $WinTargets.sd.commit }
    $SdUrl = "https://github.com/leejet/stable-diffusion.cpp/releases/download/$SdRelease/sd-master-$SdCommit-bin-win-vulkan-x64.zip"
    $SdExpectedSha = $SdSha256
    $SdUnverified = [bool]$AllowUnverified
} else {
    $SdRelease = $WinTargets.sd.release
    $SdCommit = $WinTargets.sd.commit
    $SdUrl = $WinTargets.sd.url
    $SdExpectedSha = if (-not [string]::IsNullOrWhiteSpace($SdSha256)) { $SdSha256 } else { $WinTargets.sd.sha256 }
    $SdUnverified = $false
}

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
    $LlamaZip = Join-Path $TmpDir "llama-vulkan.zip"
    Download-VerifiedArchive -TargetName "windows-x64/llama" -Url $LlamaUrl -OutFile $LlamaZip -ExpectedSha256 $LlamaExpectedSha -Unverified $LlamaUnverified

    $LlamaExtract = Join-Path $TmpDir "llama"
    Expand-Archive -Path $LlamaZip -DestinationPath $LlamaExtract -Force

    Get-ChildItem -Path $LlamaExtract -Recurse -File | Where-Object {
        $_.Name -eq "llama-server.exe" -or $_.Extension -eq ".dll"
    } | ForEach-Object {
        Copy-Item -Path $_.FullName -Destination (Join-Path $DestDir $_.Name) -Force
    }

    Write-Host "==> Fetching Piper ($PiperRelease) Windows x64 ONNX CPU TTS binary..." -ForegroundColor Cyan
    $PiperZip = Join-Path $TmpDir "piper.zip"
    Download-VerifiedArchive -TargetName "windows-x64/piper" -Url $PiperUrl -OutFile $PiperZip -ExpectedSha256 $PiperExpectedSha -Unverified $PiperUnverified

    $PiperExtract = Join-Path $TmpDir "piper"
    Expand-Archive -Path $PiperZip -DestinationPath $PiperExtract -Force

    $PiperRoot = Get-ChildItem -Path $PiperExtract -Directory | Select-Object -First 1
    if ($null -eq $PiperRoot) {
        $PiperRoot = Get-Item -Path $PiperExtract
    }
    Get-ChildItem -Path $PiperRoot.FullName -Force | Where-Object { $_.Name -ne "pkgconfig" } | ForEach-Object {
        Copy-Item -Path $_.FullName -Destination (Join-Path $DestDir $_.Name) -Recurse -Force
    }

    # Bundle whisper.cpp (`whisper-server.exe` + `whisper-cli.exe` + `whisper.dll` + `ggml*.dll`) into isolated `bin\whisper\`
    $WhisperDestDir = Join-Path $DestDir "whisper"
    New-Item -ItemType Directory -Force -Path $WhisperDestDir | Out-Null
    Write-Host "==> Fetching whisper.cpp ($WhisperRelease) Windows x64 bundle into isolated bin\whisper\..." -ForegroundColor Cyan
    $WhisperZip = Join-Path $TmpDir "whisper-bin-x64.zip"
    Download-VerifiedArchive -TargetName "windows-x64/whisper" -Url $WhisperUrl -OutFile $WhisperZip -ExpectedSha256 $WhisperExpectedSha -Unverified $WhisperUnverified

    $WhisperExtract = Join-Path $TmpDir "whisper"
    Expand-Archive -Path $WhisperZip -DestinationPath $WhisperExtract -Force

    Get-ChildItem -Path $WhisperExtract -Recurse -File | Where-Object {
        $_.Name -eq "whisper-server.exe" -or $_.Name -eq "whisper-cli.exe" -or $_.Name -eq "whisper.dll" -or $_.Name -like "ggml*.dll"
    } | ForEach-Object {
        Copy-Item -Path $_.FullName -Destination (Join-Path $WhisperDestDir $_.Name) -Force
    }

    if (-not $SkipImageEngine) {
        $SdDestDir = Join-Path $DestDir "sd"
        New-Item -ItemType Directory -Force -Path $SdDestDir | Out-Null
        Write-Host "==> Fetching stable-diffusion.cpp ($SdRelease) Windows x64 Vulkan bundle into isolated bin\sd\..." -ForegroundColor Cyan
        $SdZip = Join-Path $TmpDir "sd-vulkan.zip"
        Download-VerifiedArchive -TargetName "windows-x64/sd" -Url $SdUrl -OutFile $SdZip -ExpectedSha256 $SdExpectedSha -Unverified $SdUnverified

        $SdExtract = Join-Path $TmpDir "sd"
        Expand-Archive -Path $SdZip -DestinationPath $SdExtract -Force

        Get-ChildItem -Path $SdExtract -Recurse -File | Where-Object {
            $_.Name -eq "sd-server.exe" -or $_.Name -eq "sd-cli.exe" -or $_.Extension -eq ".dll"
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
    if (-not (Test-Path -Path (Join-Path $DestDir "whisper\whisper-server.exe") -PathType Leaf)) {
        $Missing += "whisper\whisper-server.exe"
    }
    if (-not $SkipImageEngine -and -not (Test-Path -Path (Join-Path $DestDir "sd\sd-cli.exe") -PathType Leaf)) {
        $Missing += "sd\sd-cli.exe"
    }
    if (-not $SkipImageEngine -and -not (Test-Path -Path (Join-Path $DestDir "sd\sd-server.exe") -PathType Leaf)) {
        $Missing += "sd\sd-server.exe"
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
