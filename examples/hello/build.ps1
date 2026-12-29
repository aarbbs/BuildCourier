param([switch]$Check)
$ErrorActionPreference = 'Stop'
$source = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'Hello.cs') -Raw
if ($Check) {
    Add-Type -TypeDefinition $source
    if ([Hello]::Greet('world') -ne 'Hello, world!') { throw 'Greeting test failed' }
    'Greeting test passed'
} else {
    $out = Join-Path $PSScriptRoot 'out'
    New-Item -Path $out -ItemType Directory -Force | Out-Null
    $tmp = Join-Path $out (([guid]::NewGuid().ToString('N')) + '.dll')
    Add-Type -TypeDefinition $source -OutputAssembly $tmp -OutputType Library
    Copy-Item -LiteralPath $tmp -Destination (Join-Path $out 'Hello.dll') -Force
    Remove-Item -LiteralPath $tmp
    'Built out/Hello.dll'
}
