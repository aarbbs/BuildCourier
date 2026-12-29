# Optional per-user installation from an extracted, verified BuildCourier package.
param(
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'Programs\BuildCourier'),
    [switch]$AddToPath
)
$ErrorActionPreference = 'Stop'
$src = Join-Path $PSScriptRoot 'buildcourier.exe'
$expected = (Get-Content -LiteralPath "$src.sha256" -Raw).Trim().Split(' ')[0]
if ($expected -ne (Get-FileHash -LiteralPath $src -Algorithm SHA256).Hash) {
    throw 'Package checksum mismatch. Extract a verified ZIP again.'
}
$Destination = [IO.Path]::GetFullPath($Destination)
New-Item -ItemType Directory -Path $Destination -Force | Out-Null
$exe = Join-Path $Destination 'buildcourier.exe'
if (!(Test-Path -LiteralPath $exe) -or (Get-FileHash -LiteralPath $exe).Hash -ne $expected) {
    Copy-Item -LiteralPath $src -Destination $exe -Force
}
if ((Get-FileHash -LiteralPath $exe).Hash -ne $expected) { throw 'Installation checksum mismatch' }
if ($AddToPath) {
    $userPath = [Environment]::GetEnvironmentVariable('Path','User')
    if (($userPath -split ';') -notcontains $Destination) {
        $newPath = (@($userPath, $Destination) | Where-Object { $_ }) -join ';'
        [Environment]::SetEnvironmentVariable('Path',$newPath,'User')
        'Open a new terminal to use the updated user PATH.'
    }
}
& $exe --version
if ($LASTEXITCODE) { throw 'The installed executable failed its startup check' }
"Installed $exe"
