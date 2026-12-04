$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$ffmpegDir = Join-Path $root 'native-deps\ffmpeg'
$adbDir = Join-Path $root 'native-deps\adb'
$resourcesDir = Join-Path $root 'resources'

New-Item -ItemType Directory -Force -Path $ffmpegDir, $adbDir, $resourcesDir | Out-Null

Write-Host '=== 1. Setting up FFmpeg 7.1 Shared (LGPL) ==='
$requiredFfmpegDlls = @('avcodec-61.dll', 'avutil-59.dll', 'swresample-5.dll')
$hasAllFfmpeg = $true
foreach ($dll in $requiredFfmpegDlls) {
    if (-not (Test-Path (Join-Path $ffmpegDir $dll))) {
        $hasAllFfmpeg = $false
        break
    }
}

if (-not $hasAllFfmpeg) {
    $tempZip = Join-Path $env:TEMP 'ffmpeg-7.1-lgpl-shared.zip'
    $extractDir = Join-Path $env:TEMP 'ffmpeg-7.1-extract'
    if (Test-Path $extractDir) { Remove-Item $extractDir -Recurse -Force }

    $urls = @(
        'https://github.com/GyanD/codexffmpeg/releases/download/7.1.1/ffmpeg-7.1.1-full_build-shared.zip'
    )

    $downloaded = $false
    foreach ($url in ($urls | Select-Object -Unique)) {
        try {
            Write-Host "Downloading FFmpeg 7.1 from $url ..."
            Invoke-WebRequest -Uri $url -OutFile $tempZip -UseBasicParsing
            $downloaded = $true
            break
        } catch {
            Write-Warning "Failed download from ${url}: $($_.Exception.Message)"
        }
    }

    if (-not $downloaded) {
        throw 'Unable to download FFmpeg 7.1 shared LGPL build.'
    }

    Expand-Archive -Path $tempZip -DestinationPath $extractDir -Force
    $dllFiles = Get-ChildItem -Path $extractDir -Recurse -Filter '*.dll'
    foreach ($dll in $dllFiles) {
        Copy-Item $dll.FullName (Join-Path $ffmpegDir $dll.Name) -Force
    }
    Remove-Item $tempZip -Force -ErrorAction SilentlyContinue
    Remove-Item $extractDir -Recurse -Force -ErrorAction SilentlyContinue
}

foreach ($dll in $requiredFfmpegDlls) {
    if (-not (Test-Path (Join-Path $ffmpegDir $dll))) {
        throw "Missing expected FFmpeg 7.1 DLL: $dll"
    }
}
Write-Host "FFmpeg 7.1 DLLs ready in $ffmpegDir"

Write-Host '=== 2. Setting up ADB Platform Tools ==='
$adbFiles = @('adb.exe', 'AdbWinApi.dll', 'AdbWinUsbApi.dll')
$hasAdb = $true
foreach ($f in $adbFiles) {
    if (-not (Test-Path (Join-Path $adbDir $f))) { $hasAdb = $false; break }
}

if (-not $hasAdb) {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA 'Android\Sdk\platform-tools'),
        ($(if ($env:ANDROID_HOME) { Join-Path $env:ANDROID_HOME 'platform-tools' } else { '' })),
        ($(if ($env:ANDROID_SDK_ROOT) { Join-Path $env:ANDROID_SDK_ROOT 'platform-tools' } else { '' }))
    ) | Where-Object { $_ -and (Test-Path (Join-Path $_ 'adb.exe')) }

    if ($candidates.Count -gt 0) {
        $src = $candidates[0]
        Write-Host "Copying ADB from local Android SDK: $src"
        foreach ($f in $adbFiles) {
            Copy-Item (Join-Path $src $f) (Join-Path $adbDir $f) -Force
        }
    } else {
        Write-Host 'Downloading Android Platform Tools...'
        $ptZip = Join-Path $env:TEMP 'platform-tools-latest-windows.zip'
        $ptExtract = Join-Path $env:TEMP 'pt-extract'
        if (Test-Path $ptExtract) { Remove-Item $ptExtract -Recurse -Force }
        Invoke-WebRequest -Uri 'https://dl.google.com/android/repository/platform-tools-latest-windows.zip' -OutFile $ptZip -UseBasicParsing
        Expand-Archive -Path $ptZip -DestinationPath $ptExtract -Force
        foreach ($f in $adbFiles) {
            Copy-Item (Join-Path $ptExtract "platform-tools\$f") (Join-Path $adbDir $f) -Force
        }
        Remove-Item $ptZip -Force -ErrorAction SilentlyContinue
        Remove-Item $ptExtract -Recurse -Force -ErrorAction SilentlyContinue
    }
}
Write-Host "ADB tools ready in $adbDir"

Write-Host '=== 3. Checking scrcpy-server ==='
$scrcpyServer = Join-Path $resourcesDir 'scrcpy-server'
if (-not (Test-Path $scrcpyServer)) {
    throw "Missing resources/scrcpy-server. Ensure resources/scrcpy-server (v5.0.1) is present."
}
Write-Host "scrcpy-server ready ($( (Get-Item $scrcpyServer).Length ) bytes)"
