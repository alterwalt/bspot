@echo off
echo No bspot release installer. Build from the Linux checkout: cargo build --locked --bin bspot-tui --features cover-art 1>&2
exit /b 1

REM Inherited upstream installer (disabled).
REM spotatui installer for Windows CMD.
REM
REM   curl -fsSL https://spotatui.com/install.cmd -o install.cmd && install.cmd
REM
REM Delegates to the PowerShell installer so there is a single source of truth.
powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://spotatui.com/install.ps1 | iex"
