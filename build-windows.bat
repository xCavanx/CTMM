@echo off
rem Builds dist\CTMM.exe. Needs Rust from https://rustup.rs
cd /d "%~dp0"
cargo build --release || goto :fail
if not exist dist mkdir dist
copy /y target\release\CTMM.exe dist\ >nul
echo Built dist\CTMM.exe
pause
exit /b 0
:fail
echo Build failed.
pause
exit /b 1
