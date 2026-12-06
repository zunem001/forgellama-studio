$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root

Write-Output "=== 1. Generating ForgeLlama Studio icons & Windows PE resources (amd64 + arm64) ==="
go run ./cmd/genassets

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Path $dist -Force | Out-Null

function Get-PEMachineHex([string]$filePath) {
    $fs = [IO.File]::OpenRead($filePath)
    try {
        $br = New-Object System.IO.BinaryReader($fs)
        $fs.Seek(0x3C, [IO.SeekOrigin]::Begin) | Out-Null
        $peOff = $br.ReadInt32()
        $fs.Seek($peOff + 4, [IO.SeekOrigin]::Begin) | Out-Null
        $mach = $br.ReadUInt16()
        return ('0x{0:X4}' -f $mach)
    } finally {
        $fs.Dispose()
    }
}

function Pack-SetupPayload([string]$payloadPath, $filesToPack) {
    $fs = [IO.File]::Create($payloadPath)
    $gz = New-Object System.IO.Compression.GZipStream($fs, [IO.Compression.CompressionLevel]::Optimal)
    $bw = New-Object System.IO.BinaryWriter($gz, [Text.Encoding]::UTF8)
    $bw.Write([int]$filesToPack.Count)
    foreach ($f in $filesToPack) {
        $nameBytes = [Text.Encoding]::UTF8.GetBytes($f.Name)
        $data = [IO.File]::ReadAllBytes($f.Path)
        $bw.Write([int]$nameBytes.Length)
        $bw.Write($nameBytes)
        $bw.Write([int64]$data.Length)
        $bw.Write($data)
    }
    $bw.Flush()
    $bw.Dispose()
    $gz.Dispose()
    $fs.Dispose()
}

$cscCandidates = @(
    'C:\Windows\Microsoft.NET\FrameworkArm64\v4.0.30319\csc.exe',
    'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe',
    'C:\Windows\Microsoft.NET\Framework\v4.0.30319\csc.exe'
)
$csc = $cscCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not $csc) {
    throw "csc.exe not found in FrameworkArm64, Framework64, or Framework"
}
$ico = Join-Path $root 'ui\assets\forgellama.ico'

Write-Output "=== 2. Compiling ForgeLlamaStudio.exe (windows/amd64 & windows/arm64, pure Go, GUI subsystem) ==="
$env:GOOS = 'windows'
$env:CGO_ENABLED = '0'

$env:GOARCH = 'amd64'
$appExeX64 = Join-Path $dist 'ForgeLlamaStudio.exe'
go build -trimpath -ldflags="-s -w -H=windowsgui" -o $appExeX64 .
Copy-Item -LiteralPath $appExeX64 -Destination (Join-Path $dist 'ForgeLlamaStudio-portable-windows-amd64.exe') -Force

$env:GOARCH = 'arm64'
$appExeArm64 = Join-Path $dist 'ForgeLlamaStudio-portable-windows-arm64.exe'
go build -trimpath -ldflags="-s -w -H=windowsgui" -o $appExeArm64 .

Remove-Item Env:GOOS, Env:GOARCH -ErrorAction SilentlyContinue

$mX64 = Get-PEMachineHex $appExeX64
$mArm = Get-PEMachineHex $appExeArm64
Write-Output "PE machine verification: amd64=$mX64 (expect 0x8664), arm64=$mArm (expect 0xAA64)"
if ($mX64 -ne '0x8664') { throw "Unexpected amd64 PE machine header: $mX64" }
if ($mArm -ne '0xAA64') { throw "Unexpected arm64 PE machine header: $mArm" }

Write-Output "=== 3. Compiling AnyCPU Uninstall.exe (native on both x64 and ARM64 Windows) ==="
$uninstExe = Join-Path $dist 'Uninstall.exe'
& $csc /nologo /target:winexe /platform:anycpu /optimize+ "/win32icon:$ico" /r:System.Windows.Forms.dll "/out:$uninstExe" (Join-Path $PSScriptRoot 'Uninstall.cs')
if ($LASTEXITCODE -ne 0) { throw "Uninstall.cs compilation failed" }

Write-Output "=== 4. Building ForgeLlama-Studio-Setup.exe (Windows x64) ==="
$payloadX64 = Join-Path $dist 'ForgeLlamaPayload-x64.gz'
Pack-SetupPayload $payloadX64 @(
    @{ Name = 'ForgeLlamaStudio.exe'; Path = $appExeX64 },
    @{ Name = 'Uninstall.exe';        Path = $uninstExe },
    @{ Name = 'forgellama.ico';       Path = $ico }
)
$setupX64 = Join-Path $dist 'ForgeLlama-Studio-Setup.exe'
& $csc /nologo /target:winexe /platform:anycpu /optimize+ "/win32icon:$ico" `
    /r:System.Windows.Forms.dll /r:System.Drawing.dll `
    "/resource:$payloadX64,ForgeLlamaPayload.gz" `
    "/out:$setupX64" `
    (Join-Path $PSScriptRoot 'SetupWizard.cs')
if ($LASTEXITCODE -ne 0) { throw "SetupWizard.cs (x64) compilation failed" }
Remove-Item -LiteralPath $payloadX64 -Force -ErrorAction SilentlyContinue

Write-Output "=== 5. Building ForgeLlama-Studio-Setup-arm64.exe (Windows ARM64 — Snapdragon & RTX Spark) ==="
$payloadArm64 = Join-Path $dist 'ForgeLlamaPayload-arm64.gz'
Pack-SetupPayload $payloadArm64 @(
    @{ Name = 'ForgeLlamaStudio.exe'; Path = $appExeArm64 },
    @{ Name = 'Uninstall.exe';        Path = $uninstExe },
    @{ Name = 'forgellama.ico';       Path = $ico }
)
$setupArm64 = Join-Path $dist 'ForgeLlama-Studio-Setup-arm64.exe'
& $csc /nologo /target:winexe /platform:anycpu /define:ARM64_BUILD /optimize+ "/win32icon:$ico" `
    /r:System.Windows.Forms.dll /r:System.Drawing.dll `
    "/resource:$payloadArm64,ForgeLlamaPayload.gz" `
    "/out:$setupArm64" `
    (Join-Path $PSScriptRoot 'SetupWizard.cs')
if ($LASTEXITCODE -ne 0) { throw "SetupWizard.cs (arm64) compilation failed" }
Remove-Item -LiteralPath $payloadArm64 -Force -ErrorAction SilentlyContinue

Write-Output ("Built Windows x64 + ARM64 artifacts cleanly:")
Get-ChildItem -LiteralPath $dist -Filter "*.exe" | Select-Object Name, @{N='MB';E={[math]::Round($_.Length/1MB,2)}} | Format-Table -AutoSize
