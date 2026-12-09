# Applies the Mac style to WinRust and installs the patched plugins.
#   powershell -File integrations\winrust\install.ps1 -Dir C:\src\WinRust
# Gets Lemxy/WinRust at the patch's base commit (or uses the clone in -Dir), applies mac-style.patch once,
# builds, then installs topbar and rust-explorer with WinRust's own update script (it asks for UAC).
# WinRust stays pinned at v0.8.0: the patched launcher registers no WinRust-update task, and one left by an upstream
# install is removed at the end (a newer upstream release would replace the patched plugins).
param([Parameter(Mandatory)][string]$Dir)
$ErrorActionPreference = 'Stop'
$base = '65224513250ead324bade90d5be000e1c4999bfd' # Lemxy/WinRust v0.8.0
$patch = Join-Path $PSScriptRoot 'mac-style.patch'
function Invoke-Git { & git @args; if ($LASTEXITCODE) { throw "git $args failed" } }
if (-not (Test-Path (Join-Path $Dir '.git'))) {
    Invoke-Git clone https://github.com/Lemxy/WinRust.git $Dir
    Invoke-Git -C $Dir checkout -q -b mac-style $base
}
& git -C $Dir apply --check --reverse $patch 2>$null
if ($LASTEXITCODE) {
    Invoke-Git -C $Dir apply --whitespace=nowarn $patch
    Write-Host 'Mac style patch applied.'
} else {
    Write-Host 'Mac style patch is already in place.'
}
Push-Location $Dir
try {
    cmd /c "cargo build --release 2>&1"
    if ($LASTEXITCODE) { throw 'cargo build failed' }
    powershell -NoProfile -File scripts\update-plugin.ps1 topbar
    powershell -NoProfile -File scripts\update-plugin.ps1 rust-explorer
} finally { Pop-Location }
# The updater runs as SYSTEM, so removing it needs admin; it may already be gone (the patched launcher deletes it).
if (Get-ScheduledTask -TaskName WinRust-update -ErrorAction SilentlyContinue) {
    try { Start-Process schtasks -ArgumentList '/delete /tn WinRust-update /f' -Verb RunAs -Wait -WindowStyle Hidden } catch {} # UAC declined: warned below
}
if (Get-ScheduledTask -TaskName WinRust-update -ErrorAction SilentlyContinue) {
    Write-Warning 'WinRust-update is still there: disable it in Task Scheduler, or it will replace the patched plugins.'
} else {
    Write-Host 'WinRust is pinned at v0.8.0 (no automatic updates).'
}
Write-Host 'Done: open the bar''s gear menu and pick Theme > Mac.'
