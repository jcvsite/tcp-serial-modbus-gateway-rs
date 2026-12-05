@echo off
rem Build the Windows release zips into dist\, packaged like the CI release assets.
rem   scripts\build-release.bat               fmt + clippy + tests, then build and package
rem   scripts\build-release.bat --skip-tests  build and package only
rem Builds every Windows target installed with rustup (x86_64 always; aarch64 if
rem "rustup target add aarch64-pc-windows-msvc" was run). Linux and macOS
rem downloads are built by CI (.github/workflows/rust.yml).
setlocal EnableDelayedExpansion

cd /d "%~dp0.."
set "APP=tcp-serial-modbus-gateway"

where cargo >nul 2>&1 || (echo ERROR: cargo not found. Install Rust from https://rustup.rs & exit /b 1)

rem Version from the first line of Cargo.toml that starts with "version".
set "VERSION="
for /f "tokens=2 delims==" %%v in ('findstr /b /c:"version" Cargo.toml') do (
    if not defined VERSION set "VERSION=%%~v"
)
set "VERSION=%VERSION: =%"
set "VERSION=%VERSION:"=%"
if not defined VERSION (echo ERROR: no version in Cargo.toml & exit /b 1)
echo === %APP% %VERSION%

if /i not "%~1"=="--skip-tests" (
    echo === Checks: fmt, clippy, tests
    cargo fmt --check || (echo ERROR: run "cargo fmt" first & exit /b 1)
    cargo clippy --all-targets --locked -- -D warnings || exit /b 1
    cargo test --locked || exit /b 1
)

if not exist dist mkdir dist
set "BUILT=0"
for %%T in (x86_64-pc-windows-msvc aarch64-pc-windows-msvc) do (
    rem /b, not /x: findstr /x and /e miss lines piped with CRLF.
    rustup target list --installed | findstr /b /c:"%%T" >nul
    if errorlevel 1 (
        echo --- skip %%T: not installed ^(rustup target add %%T^)
    ) else (
        call :package %%T || exit /b 1
        set /a BUILT+=1
    )
)
if "%BUILT%"=="0" (echo ERROR: nothing built & exit /b 1)

echo === dist\
for %%F in (dist\%APP%-%VERSION%-*.zip) do echo %%~fF  %%~zF bytes
exit /b 0

:package
set "TARGET=%~1"
set "NAME=%APP%-%VERSION%-%TARGET%"
set "STAGE=dist\%NAME%"
echo === Build %TARGET%
cargo build --release --locked --target %TARGET% || exit /b 1

if exist "%STAGE%" rmdir /s /q "%STAGE%"
if exist "%STAGE%.zip" del /q "%STAGE%.zip"
mkdir "%STAGE%\scripts"
copy /y "target\%TARGET%\release\%APP%.exe" "%STAGE%\" >nul || exit /b 1
for %%F in (config.ini.example LICENSE CHANGELOG.md README.md) do (
    copy /y "%%F" "%STAGE%\" >nul || exit /b 1
)
copy /y "scripts\Register-GatewayTask.ps1" "%STAGE%\scripts\" >nul || exit /b 1

powershell -NoProfile -Command "Compress-Archive -Path 'dist\%NAME%' -DestinationPath 'dist\%NAME%.zip' -Force" || exit /b 1
rmdir /s /q "%STAGE%"
powershell -NoProfile -Command "(Get-FileHash 'dist\%NAME%.zip' -Algorithm SHA256).Hash.ToLower() + '  %NAME%.zip' | Set-Content -Encoding ascii 'dist\%NAME%.zip.sha256'"
exit /b 0
