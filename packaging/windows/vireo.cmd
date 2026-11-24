@echo off
rem Opens Vireo from a terminal: vireo [file or folder]
rem The installer puts this folder on the PATH. Vireo runs on its own, so the
rem terminal is free at once.
start "" "%~dp0..\vireo.exe" %*
