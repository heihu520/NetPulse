@echo off
setlocal enabledelayedexpansion
chcp 65001 >nul

set "ROOT=%~dp0.."
cd /d "%ROOT%"

set "MODE=%~1"
if "%MODE%"=="" set "MODE=release"

echo [NetPulse] Workspace: %CD%
echo [NetPulse] Mode: %MODE%
echo [NetPulse] Rust:
rustc --version
cargo --version

if /I "%MODE%"=="check" (
    cargo check -p netpulse --target-dir target-win
    exit /b %ERRORLEVEL%
)

if /I "%MODE%"=="test" (
    cargo test -p netpulse-core -p netpulse-history --target-dir target-win
    exit /b %ERRORLEVEL%
)

if /I "%MODE%"=="release" (
    cargo build --release -p netpulse --bin NetPulse --target-dir target-win
    if errorlevel 1 exit /b %ERRORLEVEL%
    if not exist "dist" mkdir "dist"
    copy /Y "target-win\release\NetPulse.exe" "dist\NetPulse.exe" >nul
    echo [NetPulse] Built Release EXE: dist\NetPulse.exe
    exit /b 0
)

if /I "%MODE%"=="portable" (
    cargo build --release -p netpulse --bin NetPulse --target-dir target-win
    if errorlevel 1 exit /b %ERRORLEVEL%
    set "PORTABLE_DIR=dist\NetPulse-Portable-x64"
    if exist "!PORTABLE_DIR!" rmdir /s /q "!PORTABLE_DIR!"
    mkdir "!PORTABLE_DIR!"
    copy /Y "target-win\release\NetPulse.exe" "!PORTABLE_DIR!\NetPulse.exe" >nul
    copy /Y "LICENSE" "!PORTABLE_DIR!\LICENSE" >nul
    copy /Y "THIRD-PARTY-NOTICES.txt" "!PORTABLE_DIR!\THIRD-PARTY-NOTICES.txt" >nul
    if exist "README.md" copy /Y "README.md" "!PORTABLE_DIR!\README.md" >nul
    echo portable > "!PORTABLE_DIR!\portable.flag"
    powershell -NoProfile -Command "Compress-Archive -Path '!PORTABLE_DIR!\*' -DestinationPath 'dist\NetPulse-Portable-x64.zip' -Force"
    echo [NetPulse] Built Portable ZIP: dist\NetPulse-Portable-x64.zip
    exit /b 0
)

echo Usage: build-local.bat [check^|test^|release^|portable]
exit /b 1
