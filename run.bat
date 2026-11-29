@echo off
rem ---------------------------------------------------------------------------
rem  Lumen - one-click build & run (made by Akulav)
rem
rem    run.bat          install missing tools, build the exe and the setup, copy them to
rem                     dist\ (dist\Lumen\Lumen.exe + dist\Lumen-setup.exe), launch
rem    run.bat build    same, but do not launch
rem    run.bat quick    portable exe only (faster, no setup), then launch
rem    run.bat dev      build and start a debug copy (cargo run)
rem    run.bat clean    remove build outputs (keeps dist\Lumen\LumenData)
rem
rem  Missing tools (Rust, VS C++ Build Tools, Inno Setup) are installed with winget.
rem  The Build Tools installer asks for administrator rights once (UAC prompt).
rem ---------------------------------------------------------------------------
setlocal
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\build.ps1" %*
set ERR=%ERRORLEVEL%
if not "%ERR%"=="0" (
  echo.
  echo Build failed with code %ERR%. See the messages above.
  pause
)
exit /b %ERR%
