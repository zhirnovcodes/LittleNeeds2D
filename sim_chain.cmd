@echo off
rem Headless chain run of the sim. Runs the ready-built sim_chain.exe next to this file: no compiling.
rem   Double-click:              runs crates\sim\chains\pond.ron
rem   Drop a chain file on it,   or: sim_chain.cmd my_chain.ron [--runs-dir DIR]
rem   sim_chain.cmd --rebuild    recompiles sim_chain.exe (only needed after the sim's code changed, ~2 min)
rem Results go to runs\user\<date>\<time>\ ; runs\user\catalog.html opens when the chain ends.
setlocal
cd /d "%~dp0"

if /i "%~1"=="--rebuild" goto build
if not exist "sim_chain.exe" goto build
goto run

:build
echo Compiling sim_chain.exe (release). Only needed once, or after the sim's code changed.
cargo build -q --workspace --release --example chain
if errorlevel 1 (
  echo Build failed.
  pause
  exit /b 1
)
copy /y "target\release\examples\chain.exe" "sim_chain.exe" >nul
echo Built sim_chain.exe
if /i "%~1"=="--rebuild" (
  pause
  exit /b 0
)

:run
set "CHAIN=%~1"
if "%CHAIN%"=="" set "CHAIN=crates\sim\chains\pond.ron"
if not exist "%CHAIN%" (
  echo Chain file not found: %CHAIN%
  pause
  exit /b 1
)
echo Running chain %CHAIN%
echo Each case prints a progress line every 30 sim seconds and a line when it ends.
echo The default chain runs sim after sim until you close this window. Finished runs are saved.
echo.
"%~dp0sim_chain.exe" "%CHAIN%" %2 %3
set "CODE=%ERRORLEVEL%"
echo.
if not "%CODE%"=="0" (
  echo Chain failed with exit code %CODE%.
  pause
  exit /b %CODE%
)
if exist "runs\user\catalog.html" start "" "runs\user\catalog.html"
echo Done. Results: runs\user\  (catalog.html opened)
pause
