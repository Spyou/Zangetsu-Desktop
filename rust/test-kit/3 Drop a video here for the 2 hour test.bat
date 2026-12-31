@echo off
if "%~1"=="" (
  echo Drag a video file onto this file to start.
  pause
  exit /b
)
start "" "%~dp0zangetsu-rust.exe" --minutes 120 "%~1"
