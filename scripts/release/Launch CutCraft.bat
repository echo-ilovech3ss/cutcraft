@echo off
setlocal
set "CUTCRAFT_ROOT=%~dp0"
if "%CUTCRAFT_ROOT:~-1%"=="\" set "CUTCRAFT_ROOT=%CUTCRAFT_ROOT:~0,-1%"

echo Starting CutCraft from %CUTCRAFT_ROOT% ...
start "" /b cmd /c "timeout /t 2 /nobreak >nul && start http://127.0.0.1:8420"
"%CUTCRAFT_ROOT%\cutcraft-backend.exe"
pause
