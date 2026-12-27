@echo off
setlocal
cd /d "%~dp0"

where node >nul 2>nul
if errorlevel 1 (
  echo Node.js 18+ is required.
  echo Install the LTS build from https://nodejs.org then double-click start-windows.bat again.
  pause
  exit /b 1
)

echo Starting Pale Blue Dot Runner at http://localhost:4180
start "" "http://localhost:4180"
node src\index.js
if errorlevel 1 pause
