@echo off
chcp 65001 >nul
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$s = (New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Startup') + '\UtauDiscordRPC.lnk'); ^
   $s.TargetPath = 'wscript.exe'; ^
   $s.Arguments = '\"' + (Resolve-Path 'start-background.vbs').Path + '\"'; ^
   $s.WorkingDirectory = (Get-Location).Path; ^
   $s.IconLocation = 'C:\Program Files\Utau\png\utau_256.ico,0'; ^
   $s.Description = 'Utau Discord Rich Presence (Background)'; ^
   $s.Save();"
echo.
echo ติดตั้ง Auto-Start เรียบร้อยแล้ว!
echo Utau Discord RPC จะรันแบบซ่อนพื้นหลังอัตโนมัติทุกครั้งที่เปิดเครื่อง
echo.
pause
