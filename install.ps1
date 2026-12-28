# Installs Sundown for the current user: copies sundown.exe and sundown-settings.exe
# to %LOCALAPPDATA%\Programs\Sundown
# and adds a Start menu shortcut, so Windows Search and launchers find it.
# Run from the unzipped folder:  powershell -ExecutionPolicy Bypass -File install.ps1
# Add -Autostart to also start Sundown when you sign in. Add -Uninstall to remove it all.
param([switch]$Autostart, [switch]$Uninstall)
$ErrorActionPreference = 'Stop'

$dir = Join-Path $env:LOCALAPPDATA 'Programs\Sundown'
$exe = Join-Path $dir 'sundown.exe'
$menu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$lnk = Join-Path $menu 'Sundown.lnk'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

function Exit-Failed($message) {
    Write-Host $message -ForegroundColor Red
    exit 1
}

# Only the copies in $folder, not one that runs from somewhere else.
function Get-Running($folder, $name) {
    Get-Process $name, "$name-settings" -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and (Split-Path $_.Path) -eq $folder }
}

function Stop-Installed($folder, $name) {
    $running = @(Get-Running $folder $name)
    # The settings window has no unsaved state.
    $running | Where-Object { $_.ProcessName -ne $name } | Stop-Process -Force -ErrorAction SilentlyContinue
    # Not `& $app`: PowerShell 5 stops on the "not running" message of sundown.exe.
    # Its exit code is also 1 when nothing runs, so look at the processes instead.
    # `--stop` reaches any running copy, so use it only when that copy is this one.
    $app = Join-Path $folder "$name.exe"
    if ($running | Where-Object { $_.ProcessName -eq $name }) {
        try { Start-Process $app -ArgumentList '--stop' -Wait -WindowStyle Hidden }
        catch { Write-Warning "Could not run $app --stop: $_" }
    }
    foreach ($process in $running) { try { [void]$process.WaitForExit(5000) } catch { } }
    $left = @(Get-Running $folder $name)
    if ($left) {
        $list = ($left | ForEach-Object { "$($_.ProcessName) (process $($_.Id))" }) -join ', '
        Exit-Failed "Still running: $list. Exit it, then run this script again. No files were changed."
    }
}

# These return $false, with a warning, when something stays behind.
function Remove-Files($path) {
    if (-not (Test-Path -LiteralPath $path)) { return $true }
    Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction SilentlyContinue
    if (-not (Test-Path -LiteralPath $path)) { return $true }
    $left = @(Get-ChildItem -LiteralPath $path -Recurse -Force -File -ErrorAction SilentlyContinue |
            ForEach-Object { $_.FullName })
    if (-not $left) { $left = @($path) }
    Write-Warning "Could not remove:`n  $($left -join "`n  ")"
    return $false
}

# Only what the installer put there. Other files, and then the folder, stay.
function Remove-Installed($folder, $name) {
    $ok = $true
    foreach ($file in "$name.exe", "$name-settings.exe", 'LICENSE', 'THIRD-PARTY-NOTICES.md') {
        if (-not (Remove-Files (Join-Path $folder $file))) { $ok = $false }
    }
    if ($ok -and (Test-Path -LiteralPath $folder)) {
        if (Get-ChildItem -LiteralPath $folder -Force | Select-Object -First 1) {
            Write-Host "$folder holds other files, so it stays."
        }
        else { $ok = Remove-Files $folder }
    }
    return $ok
}

function Remove-RunEntry($name) {
    if (-not (Get-ItemProperty $run -Name $name -ErrorAction SilentlyContinue)) { return $true }
    try { Remove-ItemProperty $run -Name $name; return $true }
    catch { Write-Warning "Could not remove the sign-in entry ${name}: $_"; return $false }
}

if ($Uninstall) {
    Stop-Installed $dir 'sundown'
    $results = (Remove-RunEntry 'Sundown'), (Remove-Files $lnk), (Remove-Installed $dir 'sundown')
    if ($results -contains $false) { Exit-Failed 'Sundown is only partly removed. See the warnings above.' }
    Write-Host "Sundown removed. Settings stay in $env:APPDATA\Sundown."
    return
}

# Find all files before the script stops or changes anything.
$files = @()
foreach ($file in @(
        @{ Name = 'sundown.exe'; Built = 'app\target\release'; Needed = $true },
        @{ Name = 'sundown-settings.exe'; Built = 'settings\target\release'; Needed = $true },
        @{ Name = 'LICENSE' },
        @{ Name = 'THIRD-PARTY-NOTICES.md' })) {
    $src = Join-Path $PSScriptRoot $file.Name
    if (-not (Test-Path -LiteralPath $src -PathType Leaf) -and $file.Built) {
        $src = Join-Path (Join-Path $PSScriptRoot $file.Built) $file.Name
    }
    if (Test-Path -LiteralPath $src -PathType Leaf) { $files += $src }
    elseif ($file.Needed) {
        Exit-Failed "$($file.Name) is not in $PSScriptRoot or its $($file.Built) folder. Nothing was changed."
    }
}

# Lull is the old name of Sundown.
$oldDir = Join-Path $env:LOCALAPPDATA 'Programs\Lull'
Stop-Installed $oldDir 'lull'
Stop-Installed $dir 'sundown'

New-Item -ItemType Directory -Force $dir | Out-Null
foreach ($src in $files) {
    # The script can also run from the install folder itself.
    if ((Split-Path $src) -ne $dir) { Copy-Item -LiteralPath $src $dir -Force }
}

$shell = New-Object -ComObject WScript.Shell
$s = $shell.CreateShortcut($lnk)
$s.TargetPath = $exe
$s.WorkingDirectory = $dir
$s.Description = 'Video wallpaper that pauses when hidden'
$s.IconLocation = "$exe,0"
$s.Save()

# Keep the sign-in choice of Lull.
if (Get-ItemProperty $run -Name Lull -ErrorAction SilentlyContinue) { $Autostart = $true }
if ($Autostart) {
    New-ItemProperty $run -Name Sundown -Value "`"$exe`"" -PropertyType String -Force | Out-Null
}

# Remove what is left of Lull, also when lull.exe itself is already gone.
# Its settings in %APPDATA%\Lull stay; Sundown copies them on its first start.
[void](Remove-RunEntry 'Lull')
[void](Remove-Files (Join-Path $menu 'Lull.lnk'))
[void](Remove-Installed $oldDir 'lull')

Start-Process $exe -WorkingDirectory $dir
Write-Host "Sundown installed to $dir and added to the Start menu."
