# Makes the release files in $Out from the two exe files in $Bin:
# the zip, SHA256SUMS.txt and the text of the draft release.
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Bin,
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'

$root = Join-Path $PSScriptRoot '../..'
$exes = 'sundown.exe', 'sundown-settings.exe' | ForEach-Object { Join-Path $Bin $_ }
$others = 'install.ps1', 'LICENSE', 'README.md', 'THIRD-PARTY-NOTICES.md' |
    ForEach-Object { Join-Path $root $_ }

New-Item -ItemType Directory -Force $Out | Out-Null
$zip = Join-Path $Out "sundown-$Version-windows-x64.zip"
# No folder in the zip: install.ps1 looks for the exe files next to itself.
Compress-Archive -LiteralPath ($exes + $others) -DestinationPath $zip -Force

function Get-Sha256($path) { (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() }

# The format of sha256sum: two spaces, and a line feed at the end.
"$(Get-Sha256 $zip)  $(Split-Path $zip -Leaf)`n" |
    Set-Content (Join-Path $Out 'SHA256SUMS.txt') -NoNewline

$hashes = @($zip) + $exes | ForEach-Object { "- ``$(Split-Path $_ -Leaf)``: ``$(Get-Sha256 $_)``" }
@"
TODO: what changed.

Unzip, then run this in the folder. Add ``-Autostart`` to start Sundown when you sign in.

``````powershell
powershell -ExecutionPolicy Bypass -File install.ps1
``````

SHA-256
$($hashes -join "`n")
"@ | Set-Content (Join-Path $Out 'notes.md')
