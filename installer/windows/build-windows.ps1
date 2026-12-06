$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root

Write-Output "=== 1. Generating ForgeLlama Studio icons & Windows PE resources ==="
go run ./cmd/genassets

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Path $dist -Force | Out-Null

Write-Output "=== 2. Compiling ForgeLlamaStudio.exe (windows/amd64, pure Go, GUI subsystem) ==="
$env:GOOS = 'windows'
$env:GOARCH = 'amd64'
$env:CGO_ENABLED = '0'
$appExe = Join-Path $dist 'ForgeLlamaStudio.exe'
go build -trimpath -ldflags="-s -w -H=windowsgui" -o $appExe .
Copy-Item -LiteralPath $appExe -Destination (Join-Path $dist 'ForgeLlamaStudio-portable-windows-amd64.exe') -Force

$csc = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path -LiteralPath $csc)) {
    throw "csc.exe not found at $csc"
}
$ico = Join-Path $root 'ui\assets\forgellama.ico'

Write-Output "=== 3. Compiling Uninstall.exe ==="
$uninstExe = Join-Path $dist 'Uninstall.exe'
& $csc /nologo /target:winexe /optimize+ "/win32icon:$ico" /r:System.Windows.Forms.dll "/out:$uninstExe" (Join-Path $PSScriptRoot 'Uninstall.cs')
if ($LASTEXITCODE -ne 0) { throw "Uninstall.cs compilation failed" }

Write-Output "=== 4. Packing compressed installer payload ==="
$payloadPath = Join-Path $dist 'ForgeLlamaPayload.gz'
$filesToPack = @(
    @{ Name = 'ForgeLlamaStudio.exe'; Path = $appExe },
    @{ Name = 'Uninstall.exe';        Path = $uninstExe },
    @{ Name = 'forgellama.ico';       Path = $ico }
)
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

Write-Output "=== 5. Compiling single-file ForgeLlama-Studio-Setup.exe ==="
$setupExe = Join-Path $dist 'ForgeLlama-Studio-Setup.exe'
& $csc /nologo /target:winexe /optimize+ "/win32icon:$ico" `
    /r:System.Windows.Forms.dll /r:System.Drawing.dll `
    "/resource:$payloadPath,ForgeLlamaPayload.gz" `
    "/out:$setupExe" `
    (Join-Path $PSScriptRoot 'SetupWizard.cs')
if ($LASTEXITCODE -ne 0) { throw "SetupWizard.cs compilation failed" }

Remove-Item -LiteralPath $payloadPath -Force -ErrorAction SilentlyContinue
Write-Output ("Built Windows artifacts cleanly:")
Get-ChildItem -LiteralPath $dist -Filter "*.exe" | Select-Object Name, @{N='MB';E={[math]::Round($_.Length/1MB,2)}} | Format-Table -AutoSize
