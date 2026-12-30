[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'

function Find-InnoCompiler {
    $compiler = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($compiler) { return $compiler.Source }
    $path = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    if (Test-Path -LiteralPath $path) { return $path }
}

Push-Location (Join-Path $PSScriptRoot '../..')
try {
    $iscc = Find-InnoCompiler
    if (!$iscc) {
        choco install innosetup -y --no-progress
        if ($LASTEXITCODE) { throw 'Inno Setup installation failed' }
        $iscc = Find-InnoCompiler
        if (!$iscc) { throw 'Inno Setup 6 compiler not found' }
    }
    if (!(Get-Command rc.exe -ErrorAction SilentlyContinue)) {
        $sdk = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\rc.exe" |
            Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
        if (!$sdk) { throw 'Windows SDK resource compiler not found' }
        $env:Path = "$($sdk.DirectoryName);$env:Path"
    }
    $manifest = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $version = ($manifest.packages | Where-Object name -eq 'neardesk-app').version
    if (!$version) { throw 'Missing NearDesk version' }
    cargo build --locked --release -p neardesk-app --features hwcodec
    if ($LASTEXITCODE) { throw 'Cargo build failed' }
    & $iscc "/DAppVersion=$version" "$PSScriptRoot\neardesk.iss"
    if ($LASTEXITCODE) { throw 'Installer compilation failed' }
} finally {
    Pop-Location
}
