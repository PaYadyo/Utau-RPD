@echo off
chcp 65001 >nul
cd /d "%~dp0"
if exist "utau-rpc.pid" (
    set /p RPCPID=<utau-rpc.pid
    echo กำลังหยุด Utau Discord RPC (PID %RPCPID%)...
    taskkill /PID %RPCPID% /T /F >nul 2>&1
    del /f /q utau-rpc.pid >nul 2>&1
    echo หยุดทำงานเรียบร้อยแล้ว
) else (
    echo ไม่พบ Utau Discord RPC ที่กำลังทำงานอยู่
)
pause
