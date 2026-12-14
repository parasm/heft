# Release Heft to "prod" on this PC: build the latest version, install it where a double-click
# finds it, refresh the shortcuts, and push the commits.
#
#   scripts\release.cmd             (double-click) build, test, install, push
#   .\scripts\release.ps1 -Launch   ...and start the app afterwards
#   .\scripts\release.ps1 -NoBuild  install what is already built
#   .\scripts\release.ps1 -NoPush   skip git push
#
# What it does, in order:
#   1. runs the tests and builds target\release\heft.exe (with the icon from assets\icon.ico,
#      which is drawn by the app itself and regenerated here if missing);
#   2. copies it to %LOCALAPPDATA%\Programs\Heft\Heft.exe (no admin rights, no registry changes)
#      and checks the installed file is byte-for-byte the one just built;
#   3. creates or refreshes "Heft" shortcuts on the Desktop and in the Start menu;
#   4. runs `git push` if this repo has a remote. It never commits for you: uncommitted changes
#      are reported, and the build still uses what is on disk.

param(
    [switch]$NoBuild,
    [switch]$NoPush,
    [switch]$Launch
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$installDir = Join-Path $env:LOCALAPPDATA 'Programs\Heft'
$installedExe = Join-Path $installDir 'Heft.exe'
$builtExe = Join-Path $root 'target\release\heft.exe'
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

function Step($text) { Write-Host "`n== $text" -ForegroundColor Cyan }

function Invoke-Checked {
    param([string]$What, [scriptblock]$Command)
    # cargo writes progress to stderr. When this script's output is redirected, Windows PowerShell
    # turns those lines into errors, so success is judged by the exit code alone.
    $ErrorActionPreference = 'Continue'
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "$What failed (exit code $LASTEXITCODE)." }
}

Push-Location $root
try {
    if (-not $NoBuild) {
        Step 'Running the tests'
        Invoke-Checked 'cargo test' { cargo test --release }

        if (-not (Test-Path 'assets\icon.ico')) {
            Step 'Drawing the icon'
            Invoke-Checked 'The first build' { cargo build --release }
            Invoke-Checked 'Icon generation' { & $builtExe --write-icon 'assets\icon.ico' | Out-Null }
        }

        Step 'Building Heft (release)'
        Invoke-Checked 'cargo build' { cargo build --release }
    }
    if (-not (Test-Path $builtExe)) { throw "Missing build output: $builtExe. Run without -NoBuild." }

    Step "Installing to $installDir"
    # Stop only the installed copy (matched by its full path), and remember to start it again.
    $running = @(Get-Process -Name 'Heft' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $installedExe })
    $wasRunning = $running.Count -gt 0
    foreach ($process in $running) {
        Write-Host "Stopping the installed Heft (pid $($process.Id))"
        Stop-Process -Id $process.Id -Force
        $process.WaitForExit(5000) | Out-Null
    }
    New-Item -ItemType Directory -Force $installDir | Out-Null
    Copy-Item $builtExe $installedExe -Force
    if ((Get-FileHash $installedExe).Hash -ne (Get-FileHash $builtExe).Hash) {
        throw "The installed $installedExe does not match the build. Nothing else was changed."
    }
    $version = (Get-Item $installedExe).VersionInfo.ProductVersion
    Write-Host "Installed Heft $version"

    Step 'Refreshing shortcuts'
    $shell = New-Object -ComObject WScript.Shell
    $targets = @(
        (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Heft.lnk'),
        (Join-Path ([Environment]::GetFolderPath('Programs')) 'Heft.lnk')
    )
    foreach ($path in $targets) {
        $shortcut = $shell.CreateShortcut($path)
        $shortcut.TargetPath = $installedExe
        $shortcut.WorkingDirectory = $installDir
        $shortcut.Description = 'Heft: see what is filling your disks'
        $shortcut.Save()
        Write-Host "Shortcut: $path"
    }

    Step 'Git'
    $ErrorActionPreference = 'Continue'
    $dirty = @(git status --porcelain)
    if ($dirty.Count -gt 0) {
        Write-Host "Note: $($dirty.Count) uncommitted change(s). They are in this build but not in git; commit them when ready." -ForegroundColor Yellow
    }
    if ($NoPush) {
        Write-Host 'Skipped git push (-NoPush).'
    } elseif (@(git remote).Count -eq 0) {
        Write-Host 'No git remote is configured, so nothing was pushed. Add one with: git remote add origin <url>' -ForegroundColor Yellow
    } else {
        git push
        if ($LASTEXITCODE -ne 0) { Write-Host 'git push failed; the install above is still done.' -ForegroundColor Yellow }
    }
    $ErrorActionPreference = 'Stop'

    if ($Launch -or $wasRunning) {
        Step 'Starting Heft'
        Start-Process $installedExe -WorkingDirectory $installDir
    }
    Write-Host "`nDone. Open Heft from the Desktop or Start menu shortcut." -ForegroundColor Green
} finally {
    Pop-Location
}
