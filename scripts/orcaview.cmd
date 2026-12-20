@echo off
rem Launch ORCAview from Windows. The binary is built and installed inside WSL
rem (`make install` there, see README.md) and the window appears through WSLg.
rem
rem Usage:  scripts\orcaview.cmd [path\to\file]
rem Windows-style paths are accepted (C:\dir\file.xyz or ..\file.xyz); relative paths
rem are resolved from the repository root.
cd /d "%~dp0.."
rem Every argument is re-quoted: wsl.exe hands its command line to a Linux shell, which
rem would otherwise strip the backslashes from unquoted Windows paths.
set "ARGS="
:collect
if "%~1"=="" goto launch
set "ARGS=%ARGS% "%~1""
shift
goto collect
:launch
wsl.exe -- "$HOME/.local/bin/orcaview-app" %ARGS%
