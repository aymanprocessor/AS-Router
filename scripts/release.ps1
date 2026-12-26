# Signs a built program and writes the files of a release to the folder "out".
# The workflow runs this. It needs rsign (cargo install rsign2) and the secret key.
param(
    [Parameter(Mandatory)] [string] $Program,
    [Parameter(Mandatory)] [string] $Setup,
    [Parameter(Mandatory)] [string] $SecretKey
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location "$PSScriptRoot/.."

$package = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0]
$version = $package.version
$source = Get-Content src/update.rs -Raw
$repository = [regex]::Match($source, 'REPOSITORY: &str = "([^"]+)"').Groups[1].Value
$publicKey = [regex]::Match($source, 'PUBLIC_KEY: &str = "([^"]*)"').Groups[1].Value
if (-not $publicKey) { throw 'PUBLIC_KEY in src/update.rs is empty' }

# The part of the notes about this version, without its title.
$notes = Get-Content docs/RELEASE_NOTES.md -Raw
$part = [regex]::Match($notes, '(?ms)^## ' + [regex]::Escape($version) + '\s*?$(.*?)(?=^## |\z)')
if (-not $part.Success) { throw "docs/RELEASE_NOTES.md says nothing about $version" }

New-Item -ItemType Directory out -Force | Out-Null
Copy-Item $Program out/as-router.exe
Copy-Item $Setup out/AS-Router-Setup.exe
$comment = "AS Router $version"
rsign sign -W -s $SecretKey -x out/signature -t $comment out/as-router.exe
# Fails when the program would refuse this update.
rsign verify -P $publicKey -x out/signature out/as-router.exe

[ordered]@{
    version   = $version
    url       = "$repository/releases/download/v$version/as-router.exe"
    signature = (Get-Content out/signature -Raw).Trim()
} | ConvertTo-Json | Set-Content out/latest.json
Remove-Item out/signature
$hashes = 'as-router.exe', 'AS-Router-Setup.exe' | ForEach-Object {
    "$((Get-FileHash out/$_).Hash.ToLower())  $_`n"
}
# With "\n" alone, because `sha256sum -c` does not accept the line ends of Windows.
-join $hashes | Set-Content out/SHA256SUMS.txt -NoNewline
$part.Groups[1].Value.Trim() | Set-Content out/notes.md
