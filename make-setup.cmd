@echo off
rem Builds everything and packs it into one file to give away: SlabSetup.exe
cd /d "%~dp0"
rem Keeps this PC's folder names out of the programs. RUSTFLAGS replaces the flags in .cargo\config.toml, so they are here again.
rem shortcut: not when the user folder has a space in it, use CARGO_ENCODED_RUSTFLAGS if someone like that makes releases
if "%USERPROFILE: =%"=="%USERPROFILE%" set "RUSTFLAGS=-C target-feature=+crt-static --remap-path-prefix=%USERPROFILE%=~"
rem The same for the C code of the script engine, which is made anew because cargo does not notice this setting.
set CL=/d1trimfile:"%CD%"
cargo clean --release -p rquickjs-sys || exit /b 1
cargo build --release || exit /b 1
if not exist target\dist mkdir target\dist
copy /y target\release\slab.exe target\dist >nul || exit /b 1
copy /y target\release\slab-steam.exe target\dist >nul || exit /b 1
for /d %%d in (target\release\build\steamworks-sys-*) do if exist "%%d\out\steam_api64.dll" copy /y "%%d\out\steam_api64.dll" target\dist >nul
powershell -NoProfile -Command "foreach($f in 'slab.exe','slab-steam.exe'){$b=[IO.File]::ReadAllBytes('target\dist\'+$f);foreach($e in 'ASCII','Unicode'){$t=[Text.Encoding]::$e.GetString($b)+[Text.Encoding]::$e.GetString($b,1,$b.Length-1);if($t.IndexOf($env:USERPROFILE,[StringComparison]::OrdinalIgnoreCase) -ge 0){Write-Host 'This PC''s folder names are in' $f;exit 1}}}" || exit /b 1
start "" /b /wait target\dist\slab.exe --pack "%~dp0SlabSetup.exe" || exit /b 1
echo Done: %~dp0SlabSetup.exe
