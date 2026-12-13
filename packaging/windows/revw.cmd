@echo off
:: reviewable-cli-managed
:: schema: 2
:: target: %~dp0..\reviewable.exe
setlocal EnableExtensions

for %%I in ("%~dp0..\reviewable.exe") do set "TARGET_BIN=%%~fI"
set "WAIT_MODE=0"
set "TARGET_ARG="
set "END_OPTS=0"

:parse_args
if "%~1"=="" goto done_args
if "%END_OPTS%"=="1" goto positional
if "%~1"=="--" (
  set "END_OPTS=1"
  shift
  goto parse_args
)
if /I "%~1"=="-h" goto show_help
if /I "%~1"=="--help" goto show_help
if /I "%~1"=="-?" goto show_help
if "%~1"=="-V" goto show_version
if /I "%~1"=="--version" goto show_version
if /I "%~1"=="-w" (
  set "WAIT_MODE=1"
  shift
  goto parse_args
)
if /I "%~1"=="--wait" (
  set "WAIT_MODE=1"
  shift
  goto parse_args
)
set "FIRST_ARG=%~1"
if "%FIRST_ARG:~0,1%"=="-" goto unknown_opt

:positional
if defined TARGET_ARG (
  echo revw: expected at most one path argument 1>&2
  exit /b 2
)
set "TARGET_ARG=%~f1"
shift
goto parse_args

:done_args
if not defined TARGET_ARG set "TARGET_ARG=%CD%"
if "%TARGET_ARG:~-1%"=="\" set "TARGET_ARG=%TARGET_ARG%."
if not exist "%TARGET_BIN%" (
  echo revw: Reviewable executable not found at "%TARGET_BIN%" 1>&2
  echo Open Reviewable and reinstall the revw CLI command. 1>&2
  exit /b 1
)
if "%WAIT_MODE%"=="1" goto run_wait
"%TARGET_BIN%" --open-detached -- "%TARGET_ARG%"
exit /b %ERRORLEVEL%

:run_wait
"%TARGET_BIN%" -- "%TARGET_ARG%"
exit /b %ERRORLEVEL%

:unknown_opt
setlocal EnableDelayedExpansion
echo revw: unknown option: !FIRST_ARG! 1>&2
echo Run 'revw --help' for usage. 1>&2
exit /b 2

:show_help
echo Usage: revw [OPTIONS] [PATH]
echo.
echo Open Reviewable in the current folder, or at PATH.
echo.
echo Options:
echo   -w, --wait       Wait for the Reviewable window to close
echo   -h, --help       Show this help message
echo   -V, --version    Show version information
exit /b 0

:show_version
echo revw (Reviewable)
exit /b 0
