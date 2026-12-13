param(
    [ValidateSet('auto', 'x64', 'arm64', 'all')]
    [string]$Arch = 'auto'
)

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$dist = Join-Path $root 'dist'
$icoPath = Join-Path $root 'ui\assets\forgellama.ico'
$setupCs = Join-Path $PSScriptRoot 'SetupWizard.cs'
$uninstallCs = Join-Path $PSScriptRoot 'Uninstall.cs'

New-Item -ItemType Directory -Force -Path $dist | Out-Null

if ($Arch -eq 'auto') {
    $procArch = ($env:PROCESSOR_ARCHITECTURE + '').ToUpperInvariant()
    if ($procArch -eq 'ARM64') {
        $Arch = 'arm64'
    } else {
        $Arch = 'x64'
    }
}

$csc = @(
    "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe",
    "$env:WINDIR\Microsoft.NET\Framework\v4.0.30319\csc.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if (-not $csc) {
    throw '.NET Framework C# compiler (csc.exe) not found.'
}

function Assert-PeMachine([string]$ExePath, [uint16]$ExpectedMachine, [string]$Label) {
    $fs = [System.IO.File]::OpenRead($ExePath)
    try {
        $br = New-Object System.IO.BinaryReader($fs)
        $fs.Position = 0x3C
        $peOffset = $br.ReadInt32()
        $fs.Position = $peOffset + 4
        $machine = $br.ReadUInt16()
        if ($machine -ne $ExpectedMachine) {
            throw ("PE machine mismatch for {0}: expected 0x{1:X4}, got 0x{2:X4}" -f $Label, $ExpectedMachine, $machine)
        }
    } finally {
        $fs.Dispose()
    }
}

function Build-PayloadGz([string]$AppExe, [string]$UninstExe, [string]$IcoFile, [string]$OutGz) {
    $items = @(
        @{ Name = 'ForgeLlamaStudio.exe'; Path = $AppExe },
        @{ Name = 'Uninstall.exe'; Path = $UninstExe },
        @{ Name = 'forgellama.ico'; Path = $IcoFile }
    )
    $ms = New-Object System.IO.MemoryStream
    $gz = New-Object System.IO.Compression.GZipStream($ms, [System.IO.Compression.CompressionMode]::Compress, $true)
    $bw = New-Object System.IO.BinaryWriter($gz, [System.Text.Encoding]::UTF8, $true)
    $bw.Write([int32]$items.Count)
    foreach ($it in $items) {
        $nameBytes = [System.Text.Encoding]::UTF8.GetBytes($it.Name)
        $dataBytes = [System.IO.File]::ReadAllBytes($it.Path)
        $bw.Write([int32]$nameBytes.Length)
        $bw.Write($nameBytes)
        $bw.Write([int64]$dataBytes.Length)
        $bw.Write($dataBytes)
    }
    $bw.Flush()
    $bw.Close()
    $gz.Close()
    [System.IO.File]::WriteAllBytes($OutGz, $ms.ToArray())
    $ms.Dispose()
}

$uninstallExe = Join-Path $dist 'Uninstall.exe'
Write-Output '=== 1. Compiling Uninstall.exe ==='
& $csc /nologo /target:winexe /platform:anycpu /optimize+ `
    /win32icon:"$icoPath" `
    /r:System.dll /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:System.Core.dll `
    /out:"$uninstallExe" "$uninstallCs"
if ($LASTEXITCODE -ne 0) { throw 'Failed compiling Uninstall.cs' }

Push-Location $root
try {
    if ($Arch -eq 'x64' -or $Arch -eq 'all') {
        Write-Output '=== 2. Building ForgeLlamaStudio (x86_64-pc-windows-msvc, Release) ==='
        cargo build --release --target x86_64-pc-windows-msvc
        if ($LASTEXITCODE -ne 0) { throw 'cargo build x86_64-pc-windows-msvc failed' }

        $builtX64 = Join-Path $root 'target\x86_64-pc-windows-msvc\release\ForgeLlamaStudio.exe'
        Assert-PeMachine $builtX64 0x8664 'Windows x64'

        $appExeX64 = Join-Path $dist 'ForgeLlamaStudio.exe'
        $portX64 = Join-Path $dist 'ForgeLlamaStudio-portable-windows-amd64.exe'
        Copy-Item -LiteralPath $builtX64 -Destination $appExeX64 -Force
        Copy-Item -LiteralPath $builtX64 -Destination $portX64 -Force

        $payloadX64 = Join-Path $dist 'ForgeLlamaPayload-x64.gz'
        Build-PayloadGz $appExeX64 $uninstallExe $icoPath $payloadX64

        $setupX64 = Join-Path $dist 'ForgeLlama-Studio-Setup.exe'
        Write-Output '=== 3. Packaging ForgeLlama-Studio-Setup.exe (x64) ==='
        & $csc /nologo /target:winexe /platform:anycpu /optimize+ `
            /win32icon:"$icoPath" `
            /resource:"$payloadX64,ForgeLlamaPayload.gz" `
            /r:System.dll /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:System.Core.dll /r:Microsoft.CSharp.dll `
            /out:"$setupX64" "$setupCs"
        if ($LASTEXITCODE -ne 0) { throw 'Failed compiling x64 SetupWizard.cs' }
        Remove-Item -LiteralPath $payloadX64 -Force -ErrorAction SilentlyContinue
    }

    if ($Arch -eq 'arm64' -or $Arch -eq 'all') {
        Write-Output '=== 2b. Building ForgeLlamaStudio (aarch64-pc-windows-msvc, Release) ==='
        cargo build --release --target aarch64-pc-windows-msvc
        if ($LASTEXITCODE -ne 0) { throw 'cargo build aarch64-pc-windows-msvc failed' }

        $builtArm64 = Join-Path $root 'target\aarch64-pc-windows-msvc\release\ForgeLlamaStudio.exe'
        Assert-PeMachine $builtArm64 0xAA64 'Windows ARM64'

        $portArm64 = Join-Path $dist 'ForgeLlamaStudio-portable-windows-arm64.exe'
        Copy-Item -LiteralPath $builtArm64 -Destination $portArm64 -Force

        $payloadArm64 = Join-Path $dist 'ForgeLlamaPayload-arm64.gz'
        Build-PayloadGz $portArm64 $uninstallExe $icoPath $payloadArm64

        $setupArm64 = Join-Path $dist 'ForgeLlama-Studio-Setup-arm64.exe'
        Write-Output '=== 3b. Packaging ForgeLlama-Studio-Setup-arm64.exe (ARM64) ==='
        & $csc /nologo /target:winexe /platform:anycpu /optimize+ /define:ARM64_BUILD `
            /win32icon:"$icoPath" `
            /resource:"$payloadArm64,ForgeLlamaPayload.gz" `
            /r:System.dll /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:System.Core.dll /r:Microsoft.CSharp.dll `
            /out:"$setupArm64" "$setupCs"
        if ($LASTEXITCODE -ne 0) { throw 'Failed compiling ARM64 SetupWizard.cs' }
        Remove-Item -LiteralPath $payloadArm64 -Force -ErrorAction SilentlyContinue
    }
} finally {
    Pop-Location
}

Write-Output '=== Build Complete ==='
Get-ChildItem $dist | Select-Object Name, Length | Format-Table -AutoSize
