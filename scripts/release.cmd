@echo off
rem Double-click to release: test and build the latest code, install it, refresh the shortcuts,
rem and push to git if a remote is set. Runs release.ps1; see that file for what each step does.
rem "-ExecutionPolicy Bypass" applies to this one run only and changes no setting on this PC.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0release.ps1" %*
echo.
pause
