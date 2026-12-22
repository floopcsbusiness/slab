@echo off
rem Builds everything and packs it into one file to give away: SlabSetup.exe
cd /d "%~dp0"
rem Keeps this PC's folder names out of the programs. RUSTFLAGS replaces the flags in .cargo\config.toml, so they are here again.
rem shortcut: not when the user folder has a space in it, use CARGO_ENCODED_RUSTFLAGS if someone like that makes releases
if "%USERPROFILE: =%"=="%USERPROFILE%" set "RUSTFLAGS=-C target-feature=+crt-static --remap-path-prefix=%USERPROFILE%=~"
cargo build --release || exit /b 1
if not exist target\dist mkdir target\dist
copy /y target\release\slab.exe target\dist >nul || exit /b 1
copy /y target\release\slab-steam.exe target\dist >nul || exit /b 1
for /d %%d in (target\release\build\steamworks-sys-*) do if exist "%%d\out\steam_api64.dll" copy /y "%%d\out\steam_api64.dll" target\dist >nul
start "" /b /wait target\dist\slab.exe --pack "%~dp0SlabSetup.exe" || exit /b 1
echo Done: %~dp0SlabSetup.exe
