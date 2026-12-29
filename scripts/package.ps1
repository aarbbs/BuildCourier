# Build a self-contained x64 binary and test the exact release configuration.
param([switch]$CompileOnly)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
$previous = $env:CARGO_ENCODED_RUSTFLAGS
try {
    $triple = 'x86_64-pc-windows-msvc'
    $opts = @('--release', '--locked', '--target', $triple)
    $flags = @('-Ctarget-feature=+crt-static', "--remap-path-prefix=$PWD=buildcourier")
    if ($env:CARGO_HOME) { $flags += "--remap-path-prefix=$env:CARGO_HOME=cargo" }
    if ($env:USERPROFILE) { $flags += "--remap-path-prefix=$env:USERPROFILE=user" }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    cargo test @opts
    if ($LASTEXITCODE) { throw 'Tests failed' }
    cargo build @opts
    if ($LASTEXITCODE) { throw 'Build failed' }
    if ($CompileOnly) { return }
    $source = "target\$triple\release\buildcourier.exe"
    $version = (& $source --version).Split(' ')[1]
    if ($LASTEXITCODE -or $version -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid executable version' }
    $name = "BuildCourier-v$version-windows-x64"
    $dist = Join-Path $PWD 'dist'
    $stage = Join-Path $dist ([guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    foreach ($p in @($source,'README.md','LICENSE','scripts\install.ps1')) {
        Copy-Item -LiteralPath $p -Destination $stage
    }
    foreach ($p in @('docs\architecture.md', 'docs\quickstart.zh-CN.md', 'examples\cargo.toml',
        'examples\cmake.toml', 'examples\node.toml', 'examples\desktwill.toml',
        'examples\hello\buildcourier.toml','examples\hello\build.ps1','examples\hello\Hello.cs')) {
        $dest = Join-Path $stage $p
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dest) | Out-Null
        Copy-Item -LiteralPath $p -Destination $dest
    }
    $metadata = cargo metadata --locked --offline --format-version 1 --filter-platform $triple
    if ($LASTEXITCODE) { throw 'Cannot read locked dependencies' }
    $notices = [Text.StringBuilder]::new()
    foreach ($pkg in (($metadata | ConvertFrom-Json).packages | Sort-Object name,version)) {
        if ($pkg.name -eq 'buildcourier') { continue }
        $dir = Split-Path -Parent $pkg.manifest_path
        $licenses = Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICENSE|LICENCE|COPYING|NOTICE)'
        if (!$licenses) { throw "Missing notices for $($pkg.name)" }
        [void]$notices.AppendLine("===== $($pkg.name) $($pkg.version) :: $($pkg.license) =====")
        foreach ($file in $licenses) {
            [void]$notices.AppendLine($file.Name)
            [void]$notices.AppendLine([IO.File]::ReadAllText($file.FullName))
        }
    }
    [IO.File]::WriteAllText("$stage\THIRD-PARTY-NOTICES.txt", $notices.ToString())
    function Write-PackageDigest([string]$Path) {
        $digest = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
        "$digest  $(Split-Path -Leaf $Path)" | Set-Content -LiteralPath "$Path.sha256" -Encoding ASCII
    }
    Write-PackageDigest "$stage\buildcourier.exe"
    $zip = Join-Path $dist "$name.zip"
    Compress-Archive -Path "$stage\*" -DestinationPath $zip -CompressionLevel Optimal -Force
    Write-PackageDigest $zip
    Get-Content -LiteralPath "$zip.sha256"
    # Only remove this invocation's temporary staging directory.
    $resolved = (Resolve-Path -LiteralPath $stage).Path
    if ((Split-Path -Parent $resolved) -eq (Resolve-Path -LiteralPath $dist).Path -and
        (Split-Path -Leaf $resolved) -match '^[a-f0-9]{32}$') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous
    Pop-Location
}
