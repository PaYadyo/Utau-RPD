@echo off
chcp 65001 >nul
set "LNK=%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\UtauDiscordRPC.lnk"
if exist "%LNK%" (
    del /f /q "%LNK%"
    echo ลบ Auto-Start เรียบร้อยแล้ว
) else (
    echo ไม่พบทางลัด Auto-Start
)
pause
