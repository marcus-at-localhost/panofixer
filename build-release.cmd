@echo off
rem Builds Pano360 (release version) from wherever this file is started.
cd /d "%~dp0"
echo Building Pano360 in %cd% ...
cargo build --release
if errorlevel 1 (
    echo.
    echo Build failed. Read the messages above.
) else (
    if not exist dist mkdir dist
    copy /y target\release\pano360.exe dist\pano360.exe >nul
    echo.
    echo Done. The program is at: %cd%\dist\pano360.exe
)
pause
