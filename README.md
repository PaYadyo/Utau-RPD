# Utau Discord Rich Presence (`PaYadyo/Utau-RPD`)

Discord Rich Presence แบบ **Native (Rust + Win32 + WinRT + WinHTTP)** สำหรับแอป **Utau** (`C:\Program Files\Utau\pake-utau.exe` / `https://utau.link/`) บน Windows — **กิน RAM เพียง ~3 MB**, ไม่ต้องลง Node.js / PowerShell / .NET, มาพร้อมตัวติดตั้ง **`.msi`**, รันพื้นหลังใน **System Tray**, และ **ตรวจสอบอัปเดตออนไลน์อัตโนมัติ** จาก GitHub Releases!

## ฟีเจอร์หลัก
- **ประหยัด RAM สุดขีด (~3 MB Private RAM)**: โปรเซสเดียวแบบ Native และพักโหมดประหยัดพลังงานอัตโนมัติเมื่อไม่ได้เปิด Utau
- **Online Auto-Update Check**: เช็คเวอร์ชันใหม่จาก [GitHub Releases](https://github.com/PaYadyo/Utau-RPD/releases) อัตโนมัติหลังเปิดเครื่องและทุก 6 ชม. (หรือคลิกขวาที่ไอคอน Tray → **Check for Updates**) พร้อมดาวน์โหลดและอัปเดต `.msi` ในคลิกเดียว
- **ขึ้นไอคอน Utau ในห้อง VC** (โหมด `Playing`) พร้อมรูปปกเพลง + ไอคอนเว็บ Utau มุมขวาล่าง
- **ตรวจจับครบทุกโหมดของ Utau**:
  - **ร้องเพลง (`Singing ...`)**: รองรับทั้ง SMTC ปกติ และโหมดปรับคีย์ `KS-12` (Web Audio API) พร้อมปกเพลงและเวลาเพลง
  - **Mapping (`Mapping ...` / `Mapping on Utau`)**: รองรับหน้า Map Editor (`/karaoke/editor/<id>` และ `?create=1`) พร้อมชื่อเพลง ปกเพลง และจับเวลา
  - **Studio (`Studio: ...` / `In Studio`)**: รองรับหน้า Studio (`?studio=1`, `tab=covers`) และหน้าอัด/มิกซ์เพลง (`?project=...`) พร้อมตรวจสอบลิงก์ปกเพลงอัตโนมัติ (ไม่ขึ้นรูปเสีย 404)
  - **เลือกเพลง (`กำลังเลือกเพลง`)**: แสดงไอคอนเว็บ `https://utau.link/karaoke/icon.png`
- **อยู่สูงกว่า Agy code อัตโนมัติ**: พัก Agy RPC ชั่วคราวระหว่างเปิด Utau และคืนค่าอัตโนมัติเมื่อปิด Utau
- **Auto-Run Startup**: รันพื้นหลังใน System Tray อัตโนมัติทุกครั้งที่เปิด Windows และถอนการติดตั้งได้สะอาดผ่าน Settings → Installed Apps

---

## วิธีติดตั้ง (สำหรับผู้ใช้งานทั่วไป)
1. ดาวน์โหลดไฟล์ **`UtauDiscordRPC-vX.Y.Z.msi`** จากหน้า [Releases](https://github.com/PaYadyo/Utau-RPD/releases/latest)
2. ดับเบิลคลิกติดตั้ง — แอปจะเริ่มทำงานพื้นหลังใน **System Tray** ให้อัตโนมัติทันที
3. คลิกขวาที่ไอคอน Utau มุมขวาล่างเพื่อ **Open Utau**, **Edit Config**, **View Log**, **Check for Updates**, **Restart RPC**, หรือ **Exit**

---

## วิธีปล่อยอัปเดต Public ใหม่ (สำหรับเจ้าของ Repo)
1. แก้เลขเวอร์ชันใน `native/Cargo.toml` (เช่น `2.2.0`)
2. Commit แล้วสร้าง tag + push:
   ```powershell
   git add .
   git commit -m "Release v2.2.0"
   git tag v2.2.0
   git push origin main --tags
   ```
3. GitHub Actions จะบิลด์ไฟล์ `.msi` ใหม่และปล่อย **Public Release** ให้อัตโนมัติ คนที่ติดตั้งไว้แล้วจะได้รับแจ้งเตือนอัปเดตในแอปทันที!

## บิลด์ `.msi` ในเครื่อง
```powershell
.\installer\build-msi.ps1
```
