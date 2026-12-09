# Source before building on Windows with the GNU toolchain:  . ./env.sh
# Bevy's Windows deps use raw-dylib, which needs MinGW's dlltool + as.
MINGW_BIN=$(ls -d "$LOCALAPPDATA"/Microsoft/WinGet/Packages/BrechtSanders.WinLibs*/mingw64/bin 2>/dev/null | head -1)
[ -z "$MINGW_BIN" ] && MINGW_BIN=$(ls -d /c/Users/*/AppData/Local/Microsoft/WinGet/Packages/BrechtSanders.WinLibs*/mingw64/bin 2>/dev/null | head -1)
export PATH="$HOME/.cargo/bin:$MINGW_BIN:$PATH"
