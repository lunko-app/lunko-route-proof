@echo off
rem One command from a fresh copy. It needs Rust and nothing else.
rem   prove                                            builds the three programs and proves their road
rem   prove -- paid <operation> <to> <amount> <coin>   the same, about a question of your own
rem   prove build                                      only builds them, into target\release
rem   prove test                                       runs the tests, all without the network
rem Everything but the two last words goes on to `route-proof run`.
setlocal
cd /d "%~dp0"
where cargo >nul 2>nul
if errorlevel 1 (
  echo Rust is not here yet. Take it from https://rustup.rs and start this once more.
  exit /b 2
)
rem Some libraries of Nym 4.0.0 cannot be built into a folder whose path is written with the slashes of Windows.
set "road=%~dp0vendor/target"
set "road=%road:\=/%"
if /i "%~1"=="test" goto test
echo Building the programs. The one that goes through the mixnet takes hundreds of libraries: give it time.
cargo build --release --locked --target-dir target
if errorlevel 1 exit /b 2
cargo build --release --locked --target-dir "%road%" --manifest-path vendor\Cargo.toml -p lunko-nym-process
if errorlevel 1 exit /b 2
copy /y vendor\target\release\lunko-nym.exe target\release\ >nul
if errorlevel 1 exit /b 2
if /i "%~1"=="build" exit /b 0
rem Without its number `exit /b` would say 0 to `cmd /c`, whatever the proof has said.
target\release\route-proof.exe run %*
exit /b %errorlevel%

:test
cargo test --release --locked --no-fail-fast --target-dir target
if errorlevel 1 exit /b 1
rem One test reads the list of libraries of every system, and a build for Windows alone has not taken them all.
cargo fetch --locked --manifest-path vendor\Cargo.toml
if errorlevel 1 exit /b 1
cargo test --release --locked --no-fail-fast --target-dir "%road%" --manifest-path vendor\Cargo.toml -p lunko-nym-process -p lunko-nym-vendor
