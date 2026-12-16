@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
title Insta360 X4 compatibility check
echo.
echo   X4  /  USB compatibility check for Tom
echo.
echo   Advanced tests. Close camera apps. Turn on ONE idle X4.
echo   For the first check use Start X4 Check.exe in the parent folder.
echo   For these advanced tests connect USB and select Control with Android.
echo.
echo   Before you start
echo   Local reports include USB identifiers that may contain a serial number,
echo   driver details, firmware, modes, settings, file counts and test results.
echo   The optional photo stays on your card. If you share the original,
echo   it can reveal your surroundings, time, location and camera identifiers.
echo   Nothing is uploaded. Review the files before sending them to Josh.
echo.
echo   R   Read-only check - start here
echo   P   Read checks plus five seconds of preview packet counts
echo   F   Read checks plus ONE photo, with confirmation
echo   D   Windows USB details only
echo   Q   Quit
choice /c RPFDQ /n /m "Choose R, P, F, D or Q: "
if errorlevel 5 goto end
if errorlevel 4 goto details
if errorlevel 3 goto photo
if errorlevel 2 goto preview
if errorlevel 1 goto read
goto end
:photo
echo Use 360 Single Photo, PureShot, timer and HDR off. Aim at a suitable scene.
choice /c NY /n /m "Take one real photo on the card? [N/Y] "
if errorlevel 3 goto end
if not errorlevel 2 goto end
set "mode=--photo"
goto run
:preview
set "mode=--preview"
goto run
:read
set "mode=--read"
goto run
:details
set "mode=details"
:run
if not exist "Reports\" mkdir Reports
cd /d "Reports" || goto failed
echo Checking Windows USB driver information...
powershell.exe -NoProfile -NonInteractive -Command "$ErrorActionPreference='Stop'; $d=@(Get-CimInstance Win32_PnPEntity -Filter 'Present=True' | Where-Object { $_.PNPDeviceID -match '^USB\\VID_(2E1A|4255)' -or ($_.PNPDeviceID -like 'USB\*' -and $_.Name -match 'Insta360') } | Select-Object Name,PNPDeviceID,Service,Status,ConfigManagerErrorCode); $p='USB-'+[guid]::NewGuid().ToString('N')+'.json'; @{devices=$d;utc=[datetime]::UtcNow.ToString('o')} | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 -LiteralPath $p; Write-Host $d.Count 'matching USB entries' "
if errorlevel 1 echo Windows USB details unavailable. Tell Josh if this is the only result.
if "%mode%"=="details" goto done
if not exist "..\x4check.exe" goto failed
echo Allow up to a few minutes. Keep the camera connected.
"..\x4check.exe" %mode%
if errorlevel 1 echo Incomplete check. Partial reports are useful. Check the card before retrying a photo.
:done
echo Review the new files in Reports and send them to Josh with your USB menu wording.
echo If Windows blocks access, stop here. Do not replace drivers.
goto wait
:failed
echo Extract the entire ZIP to a writable folder. If Windows blocked a file, tell Josh.
:wait
pause
:end
popd
endlocal
