$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$javaSrc = Join-Path $root 'android\mic-server\src\com\wasdplus\mic\MicServer.java'
$outJar = Join-Path $root 'resources\wasd-mic-server.jar'
$buildDir = Join-Path $root 'android\mic-server\build'

if (-not (Test-Path $javaSrc)) {
    throw "Missing MicServer.java at $javaSrc"
}

$javacCandidates = @(
    'C:\Program Files\Android\Android Studio\jbr\bin\javac.exe',
    ($(if ($env:JAVA_HOME) { Join-Path $env:JAVA_HOME 'bin\javac.exe' } else { '' }))
)
$javacCandidates = @($javacCandidates | Where-Object { $_ -and (Test-Path $_) })

if ($javacCandidates.Count -eq 0) {
    $cmdJavac = Get-Command javac.exe -ErrorAction SilentlyContinue
    if ($cmdJavac) { $javacCandidates = @($cmdJavac.Source) }
}
if ($javacCandidates.Count -eq 0) {
    throw 'javac.exe not found. Install JDK 17+ or Android Studio.'
}
$javac = $javacCandidates[0]
$java = Join-Path (Split-Path -Parent $javac) 'java.exe'

$sdkRoots = @(
    $env:ANDROID_HOME,
    $env:ANDROID_SDK_ROOT,
    (Join-Path $env:LOCALAPPDATA 'Android\Sdk')
)
$sdkRoots = @($sdkRoots | Where-Object { $_ -and (Test-Path $_) } | Select-Object -Unique)

if ($sdkRoots.Count -eq 0) {
    throw 'Android SDK not found (checked ANDROID_HOME, ANDROID_SDK_ROOT, LocalAppData\Android\Sdk).'
}
$sdkRoot = $sdkRoots[0]

$androidJar = Get-ChildItem (Join-Path $sdkRoot 'platforms') -Directory |
    Sort-Object { if ($_.Name -match 'android-(\d+)') { [int]$Matches[1] } else { 0 } } -Descending |
    ForEach-Object { Join-Path $_.FullName 'android.jar' } |
    Where-Object { Test-Path $_ } |
    Select-Object -First 1

if (-not $androidJar) {
    throw "No android.jar found under $sdkRoot\platforms"
}

$d8Jar = Get-ChildItem (Join-Path $sdkRoot 'build-tools') -Directory |
    Sort-Object Name -Descending |
    ForEach-Object { Join-Path $_.FullName 'lib\d8.jar' } |
    Where-Object { Test-Path $_ } |
    Select-Object -First 1

if (-not $d8Jar) {
    throw "No lib/d8.jar found under $sdkRoot\build-tools"
}

if (Test-Path $buildDir) { Remove-Item $buildDir -Recurse -Force }
$classesDir = Join-Path $buildDir 'classes'
New-Item -ItemType Directory -Force -Path $classesDir | Out-Null
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outJar) | Out-Null

Write-Host "Using javac: $javac"
Write-Host "Using android.jar: $androidJar"
Write-Host "Using d8.jar: $d8Jar"

& $javac --release 11 -cp $androidJar -d $classesDir $javaSrc
if ($LASTEXITCODE -ne 0) { throw "javac failed with exit code $LASTEXITCODE" }

$classFiles = @(Get-ChildItem -Path $classesDir -Recurse -Filter '*.class' | ForEach-Object { $_.FullName })
& $java -cp $d8Jar com.android.tools.r8.D8 --min-api 29 --lib $androidJar --output $outJar @classFiles
if ($LASTEXITCODE -ne 0) { throw "d8 failed with exit code $LASTEXITCODE" }

Write-Host "Built $outJar ($((Get-Item $outJar).Length) bytes)"
