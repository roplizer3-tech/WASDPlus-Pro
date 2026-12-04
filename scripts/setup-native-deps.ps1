$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$sdkDir = Join-Path $root 'native-deps\ffmpeg-sdk'
$ffmpegDir = Join-Path $root 'native-deps\ffmpeg'
$adbDir = Join-Path $root 'native-deps\adb'
$resourcesDir = Join-Path $root 'resources'

New-Item -ItemType Directory -Force -Path $sdkDir, $ffmpegDir, $adbDir, $resourcesDir | Out-Null

Write-Host '=== 1. Setting up FFmpeg 7.1.1 Shared + Dev Headers (include/lib/bin) ==='
$requiredFfmpegDlls = @('avcodec-61.dll', 'avutil-59.dll', 'avformat-61.dll', 'swresample-5.dll')
$hasSdk = (Test-Path (Join-Path $sdkDir 'include\libavcodec\avcodec.h')) -and (Test-Path (Join-Path $sdkDir 'lib\avcodec.lib'))
$hasDlls = $true
foreach ($dll in $requiredFfmpegDlls) {
    if (-not (Test-Path (Join-Path $ffmpegDir $dll))) { $hasDlls = $false; break }
}

if (-not $hasSdk -or -not $hasDlls) {
    $url = 'https://github.com/GyanD/codexffmpeg/releases/download/7.1.1/ffmpeg-7.1.1-full_build-shared.zip'
    $tempZip = Join-Path $env:TEMP 'ffmpeg-7.1.1-shared.zip'
    $extractDir = Join-Path $env:TEMP 'ffmpeg-7.1.1-extract'
    if (Test-Path $extractDir) { Remove-Item $extractDir -Recurse -Force }

    Write-Host "Downloading FFmpeg 7.1.1 SDK from $url ..."
    Invoke-WebRequest -Uri $url -OutFile $tempZip -UseBasicParsing
    Expand-Archive -Path $tempZip -DestinationPath $extractDir -Force

    $innerRoot = Get-ChildItem -Path $extractDir -Directory | Select-Object -First 1
    if (-not $innerRoot) { throw 'Unexpected FFmpeg archive structure.' }

    foreach ($sub in @('include', 'lib', 'bin')) {
        $srcSub = Join-Path $innerRoot.FullName $sub
        $dstSub = Join-Path $sdkDir $sub
        if (Test-Path $dstSub) { Remove-Item $dstSub -Recurse -Force }
        Copy-Item $srcSub $dstSub -Recurse -Force
    }

    Get-ChildItem -Path (Join-Path $sdkDir 'bin') -Filter '*.dll' | ForEach-Object {
        Copy-Item $_.FullName (Join-Path $ffmpegDir $_.Name) -Force
    }

    Remove-Item $tempZip -Force -ErrorAction SilentlyContinue
    Remove-Item $extractDir -Recurse -Force -ErrorAction SilentlyContinue
}

foreach ($dll in $requiredFfmpegDlls) {
    if (-not (Test-Path (Join-Path $ffmpegDir $dll))) { throw "Missing expected FFmpeg DLL: $dll" }
}
Write-Host "FFmpeg 7.1.1 SDK ready at $sdkDir"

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
        $src = @($candidates)[0]
        foreach ($f in $adbFiles) {
            Copy-Item (Join-Path $src $f) (Join-Path $adbDir $f) -Force
        }
    } else {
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
Write-Host "ADB tools ready at $adbDir"
