param(
    [ValidateSet('x64', 'arm64')][string]$Architecture = 'x64',
    [string]$BinaryDirectory,
    [string]$Wix = 'wix',
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$repository = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $repository '.dist' }
$target = if ($Architecture -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
if (-not $BinaryDirectory) { $BinaryDirectory = Join-Path $repository "target/$target/release" }
$binaries = (Resolve-Path -LiteralPath $BinaryDirectory).Path
foreach ($program in 'ti-respire.exe', 'ti-respire-cli.exe') {
    if (-not (Test-Path -LiteralPath (Join-Path $binaries $program) -PathType Leaf)) {
        throw "$program fehlt in $binaries. Cargo mit --release --target $target ausführen."
    }
}

$metadata = cargo metadata --format-version 1 --no-deps --locked --manifest-path (Join-Path $repository 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$metadata = $metadata | ConvertFrom-Json
$version = ($metadata.packages | Where-Object name -eq 'ti-respire').version
$productVersion = ($version -split '[-+]', 2)[0]
[IO.Directory]::CreateDirectory($OutputDirectory) | Out-Null
$output = Join-Path $OutputDirectory "TI-ReSpire-$version-windows-$Architecture.msi"
& $Wix build -arch $Architecture -d "ProductVersion=$productVersion" -d "BinaryDir=$binaries" -d "SourceDir=$repository" -out $output (Join-Path $PSScriptRoot 'package.wxs')
exit $LASTEXITCODE
