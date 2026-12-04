$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$appRoot = Join-Path $root 'android\companion-app'
$manifest = Join-Path $appRoot 'AndroidManifest.xml'
$srcFiles = @(Get-ChildItem -Path (Join-Path $appRoot 'src') -Recurse -Filter '*.java' | ForEach-Object { $_.FullName })
$outApk = Join-Path $root 'resources\wasd-companion.apk'
$buildDir = Join-Path $appRoot 'build'

$javacCandidates = @(
    'C:\Program Files\Android\Android Studio\jbr\bin\javac.exe',
    ($(if ($env:JAVA_HOME) { Join-Path $env:JAVA_HOME 'bin\javac.exe' } else { '' }))
)
$javacCandidates = @($javacCandidates | Where-Object { $_ -and (Test-Path $_) })
if ($javacCandidates.Count -eq 0) {
    $cmdJavac = Get-Command javac.exe -ErrorAction SilentlyContinue
    if ($cmdJavac) { $javacCandidates = @($cmdJavac.Source) }
}
if ($javacCandidates.Count -eq 0) { throw 'javac.exe not found.' }
$javac = $javacCandidates[0]
$binDir = Split-Path -Parent $javac
$java = Join-Path $binDir 'java.exe'
$keytool = Join-Path $binDir 'keytool.exe'

$sdkRoots = @(
    $env:ANDROID_HOME,
    $env:ANDROID_SDK_ROOT,
    (Join-Path $env:LOCALAPPDATA 'Android\Sdk')
)
$sdkRoots = @($sdkRoots | Where-Object { $_ -and (Test-Path $_) } | Select-Object -Unique)
if ($sdkRoots.Count -eq 0) { throw 'Android SDK not found.' }
$sdkRoot = $sdkRoots[0]

$androidJar = Get-ChildItem (Join-Path $sdkRoot 'platforms') -Directory |
    Sort-Object { if ($_.Name -match 'android-(\d+)') { [int]$Matches[1] } else { 0 } } -Descending |
    ForEach-Object { Join-Path $_.FullName 'android.jar' } |
    Where-Object { Test-Path $_ } |
    Select-Object -First 1

$btDir = Get-ChildItem (Join-Path $sdkRoot 'build-tools') -Directory |
    Sort-Object Name -Descending |
    Where-Object { (Test-Path (Join-Path $_.FullName 'aapt2.exe')) -and (Test-Path (Join-Path $_.FullName 'lib\d8.jar')) } |
    Select-Object -First 1
if (-not $btDir) { throw 'Android build-tools with aapt2 & d8.jar not found.' }

$aapt2 = Join-Path $btDir.FullName 'aapt2.exe'
$d8Jar = Join-Path $btDir.FullName 'lib\d8.jar'
$apksignerJar = Join-Path $btDir.FullName 'lib\apksigner.jar'
$zipalign = Join-Path $btDir.FullName 'zipalign.exe'

if (Test-Path $buildDir) { Remove-Item $buildDir -Recurse -Force }
$classesDir = Join-Path $buildDir 'classes'
$dexDir = Join-Path $buildDir 'dex'
New-Item -ItemType Directory -Force -Path $classesDir, $dexDir, (Split-Path -Parent $outApk) | Out-Null

# 1. Link manifest with aapt2 to create base APK skeleton
$linkedApk = Join-Path $buildDir 'linked.apk'
& $aapt2 link -I $androidJar --manifest $manifest --min-sdk-version 29 --target-sdk-version 35 -o $linkedApk
if ($LASTEXITCODE -ne 0) { throw "aapt2 link failed ($LASTEXITCODE)" }

# 2. Compile Java -> class -> classes.dex
& $javac --release 11 -cp $androidJar -d $classesDir @srcFiles
if ($LASTEXITCODE -ne 0) { throw "javac failed ($LASTEXITCODE)" }

$classFiles = @(Get-ChildItem -Path $classesDir -Recurse -Filter '*.class' | ForEach-Object { $_.FullName })
& $java -cp $d8Jar com.android.tools.r8.D8 --min-api 29 --lib $androidJar --output $dexDir @classFiles
if ($LASTEXITCODE -ne 0) { throw "d8 failed ($LASTEXITCODE)" }

# 3. Insert classes.dex into APK zip archive
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$unsignedApk = Join-Path $buildDir 'unsigned.apk'
Copy-Item $linkedApk $unsignedApk -Force
$zip = [System.IO.Compression.ZipFile]::Open($unsignedApk, [System.IO.Compression.ZipArchiveMode]::Update)
try {
    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $dexDir 'classes.dex'), 'classes.dex', [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
} finally {
    $zip.Dispose()
}

# 4. Align & sign APK with deterministic debug keystore
$alignedApk = Join-Path $buildDir 'aligned.apk'
if (Test-Path $zipalign) {
    & $zipalign -f 4 $unsignedApk $alignedApk
    if ($LASTEXITCODE -ne 0) { throw "zipalign failed ($LASTEXITCODE)" }
} else {
    Copy-Item $unsignedApk $alignedApk -Force
}

$keystore = Join-Path $appRoot 'wasdplus-debug.keystore'
if (-not (Test-Path $keystore)) {
    $prevErr = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    & $keytool -genkeypair -keystore $keystore -storepass android -alias wasddebug -keypass android -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=WASDPlus,O=WASDPlus,C=EG" 2>$null
    $ktExit = $LASTEXITCODE
    $ErrorActionPreference = $prevErr
    if ($ktExit -ne 0) { throw "keytool failed ($ktExit)" }
}

& $java -jar $apksignerJar sign --ks $keystore --ks-pass pass:android --ks-key-alias wasddebug --key-pass pass:android --out $outApk $alignedApk
if ($LASTEXITCODE -ne 0) { throw "apksigner failed ($LASTEXITCODE)" }

Write-Host "Built $outApk ($((Get-Item $outApk).Length) bytes)"
