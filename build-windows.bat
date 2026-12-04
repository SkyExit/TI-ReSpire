@echo off
setlocal EnableExtensions DisableDelayedExpansion

if not "%~2"=="" goto :usage
set "ARCH=%~1"
if not defined ARCH (
    set "ARCH=%PROCESSOR_ARCHITECTURE%"
    if defined PROCESSOR_ARCHITEW6432 set "ARCH=%PROCESSOR_ARCHITEW6432%"
)
if /i "%ARCH%"=="AMD64" set "ARCH=x64"
if /i "%ARCH%"=="x64" (
    set "ARCH=x64"
    set "TARGET=x86_64-pc-windows-msvc"
) else if /i "%ARCH%"=="arm64" (
    set "ARCH=arm64"
    set "TARGET=aarch64-pc-windows-msvc"
) else (
    goto :usage
)

pushd "%~dp0" || exit /b 1
set "VERSION="
for /f "tokens=2 delims== " %%V in ('findstr /r /b /c:"version *=" Cargo.toml') do set "VERSION=%%~V"
if not defined VERSION (
    echo Cargo-Version in Cargo.toml nicht gefunden. >&2
    popd
    exit /b 1
)
for /f "tokens=1 delims=-+" %%V in ("%VERSION%") do set "PRODUCT_VERSION=%%V"

if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=target"
for %%D in ("%CARGO_TARGET_DIR%") do set "CARGO_TARGET_DIR=%%~fD"
set "WIX_DIR=%CARGO_TARGET_DIR%\wix-5.0.2"
set "WIX_EXE=%WIX_DIR%\wix.exe"
if not exist "%WIX_EXE%" (
    where wix.exe >nul 2>nul
    if errorlevel 1 (
        dotnet tool install wix --version 5.0.2 --tool-path "%WIX_DIR%"
        if errorlevel 1 goto :failed
    ) else (
        set "WIX_EXE=wix.exe"
    )
)
"%WIX_EXE%" extension list -g 2>nul | findstr /i "WixToolset.UI.wixext" >nul 2>nul
if errorlevel 1 (
    "%WIX_EXE%" extension add -g WixToolset.UI.wixext/5.0.2
    if errorlevel 1 goto :failed
)

set "RUSTFLAGS=%RUSTFLAGS% -C target-feature=+crt-static"
cargo build --workspace --locked --release --target "%TARGET%"
if errorlevel 1 goto :failed

if not exist ".dist\" mkdir ".dist"
set "BINARIES=%CARGO_TARGET_DIR%\%TARGET%\release"
set "OUTPUT=%CD%\.dist\TI-ReSpire-%VERSION%-windows-%ARCH%.msi"
"%WIX_EXE%" build -ext WixToolset.UI.wixext -culture de-DE -arch "%ARCH%" -d "ProductVersion=%PRODUCT_VERSION%" -d "BinaryDir=%BINARIES%" -d "SourceDir=%CD%" -out "%OUTPUT%" "packaging\windows\package.wxs"
if errorlevel 1 goto :failed

echo Fertig: "%OUTPUT%"
popd
exit /b 0

:failed
set "BUILD_EXIT=%errorlevel%"
echo Release-Build fehlgeschlagen. >&2
popd
exit /b %BUILD_EXIT%

:usage
echo Aufruf: %~nx0 [x64^|arm64] >&2
exit /b 2
