@echo off
chcp 65001 >nul
cd /d "%~dp0"
title Utau Discord Rich Presence
node src\index.js %*
pause
