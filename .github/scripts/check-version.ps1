# Checks that a tag such as v0.4.1 matches the version in both Cargo.toml files
# and both .rc files. Prints the version, or stops with a list of differences.
param(
    [Parameter(Mandatory)][string]$Tag,
    [string]$Root = (Join-Path $PSScriptRoot '../..')
)
$ErrorActionPreference = 'Stop'

if ($Tag -cnotmatch '^v(\d+)\.(\d+)\.(\d+)$') { throw "The tag '$Tag' is not like v1.2.3" }
$version = $Tag.Substring(1)
$numbers = "$($Matches[1]),$($Matches[2]),$($Matches[3]),0"

$checks = @()
foreach ($file in 'app/Cargo.toml', 'settings/Cargo.toml') {
    # The first version at the start of a line is the one of the package.
    $checks += , @($file, 'version', '(?m)^version\s*=\s*"([^"]*)"', $version)
}
foreach ($file in 'app/assets/sundown.rc', 'settings/sundown-settings.rc') {
    $checks += , @($file, 'FILEVERSION', '(?m)^FILEVERSION\s+([\d,]+)', $numbers)
    $checks += , @($file, 'PRODUCTVERSION', '(?m)^PRODUCTVERSION\s+([\d,]+)', $numbers)
    $checks += , @($file, 'FileVersion', 'VALUE\s+"FileVersion",\s*"([^"]*)"', $version)
    $checks += , @($file, 'ProductVersion', 'VALUE\s+"ProductVersion",\s*"([^"]*)"', $version)
}

$wrong = foreach ($check in $checks) {
    $file, $name, $pattern, $expected = $check
    $match = [regex]::Match((Get-Content (Join-Path $Root $file) -Raw), $pattern)
    $found = if ($match.Success) { $match.Groups[1].Value } else { 'nothing' }
    if ($found -cne $expected) { "${file}: $name is $found, expected $expected" }
}
if ($wrong) {
    $wrong | ForEach-Object { Write-Host $_ }
    throw "The tag $Tag does not match $(@($wrong).Count) version entries"
}
$version
