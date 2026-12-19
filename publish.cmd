@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0publish.ps1" -Publish
if errorlevel 1 echo Release did not complete.
pause
