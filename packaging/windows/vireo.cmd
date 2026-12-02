@echo off
rem Opens Vireo from a terminal: vireo [file or folder or web address]
rem The installer puts this folder on the PATH. Vireo runs on its own, so the
rem terminal is free at once. The commands that only answer (the version,
rem `vireo ext` and `vireo update`) are run in place instead, so that their answer is printed
rem before the next prompt and can be read by a script.
if /i "%~1"=="--version" goto answer
if /i "%~1"=="-V" goto answer
if /i "%~1"=="ext" goto answer
if /i "%~1"=="update" goto answer
start "" "%~dp0..\vireo.exe" %*
exit /b 0
:answer
"%~dp0..\vireo.exe" %*
exit /b %errorlevel%
