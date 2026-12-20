@echo off
rem Runs one sim, headless, on one thread. See INSTRUCTIONS.txt.
rem   Double-click:                  runs chains\pond.ron, sim after sim until you close the window
rem   Drop a chain file (.ron) on it: runs that chain
rem   Two sims at once:              start this file twice
setlocal
set "CHAIN=%~f1"
if "%~1"=="" set "CHAIN=%~dp0chains\pond.ron"
cd /d "%~dp0"
if not exist "%CHAIN%" (
  echo Chain file not found: %CHAIN%
  pause
  exit /b 1
)
echo Running %CHAIN%
echo A progress line appears every 30 sim seconds. Close this window to stop.
echo.
"%~dp0sim_chain.exe" "%CHAIN%"
set "CODE=%ERRORLEVEL%"
echo.
if not "%CODE%"=="0" (
  echo The sim stopped with error code %CODE%. See the message above.
  pause
  exit /b %CODE%
)
echo Done. Open runs\catalog.html to see the results.
pause
