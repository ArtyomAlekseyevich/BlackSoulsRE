#!/usr/bin/env bash
# Builds the release binaries and packs them with the Ruby library they need,
# so players can unpack and run without installing anything.
#
#   scripts/package.sh <version>      e.g. scripts/package.sh v0.1.0
#
# Linux gives dist/BlackSoulsRE-<version>-linux-x86_64.tar.gz,
# Windows (Git Bash) gives dist/BlackSoulsRE-<version>-windows-x86_64.zip.
# Needs Ruby 3.4 with development headers, as the normal build does.
set -euo pipefail

version="${1:-dev}"
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

case "$(uname -s)" in
    Linux) os=linux ;;
    MINGW* | MSYS* | CYGWIN*) os=windows ;;
    *) echo "unsupported system: $(uname -s)" >&2; exit 1 ;;
esac

name="BlackSoulsRE-$version-$os-x86_64"
stage="dist/$name"
bins=(rgx-launcher rgx-player rgx-editor rgx-run rgx-extract)

if [ "$os" = linux ]; then
    # Look for libruby and friends in lib/ beside the binaries. DT_RPATH
    # (not RUNPATH) so libruby's own dependencies are found there too.
    export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-rpath,\$ORIGIN/lib -C link-arg=-Wl,--disable-new-dtags"
fi
cargo build --release --locked $(printf -- '--bin %s ' "${bins[@]}")

rm -rf "$stage"
mkdir -p "$stage"
exe=""
[ "$os" = windows ] && exe=".exe"
for b in "${bins[@]}"; do
    cp "target/release/$b$exe" "$stage/"
done

if [ "$os" = linux ]; then
    # Every shared library the binaries load, except the ones every desktop
    # Linux has (and must use its own copy of: libc, graphics, sound, input).
    mkdir -p "$stage/lib"
    system='^(linux-vdso|ld-linux.*|libc|libm|libdl|libpthread|librt|libgcc_s|libstdc\+\+|libasound|libudev|libX.*|libxcb.*|libwayland.*|libGL.*|libEGL|libvulkan|libdbus-1)\.so'
    for b in "${bins[@]}"; do
        ldd "$stage/$b" | awk '$1 !~ /^\// && /=> \// { print $1, $3 }'
    done | sort -u | while read -r soname path; do
        if ! [[ "$soname" =~ $system ]]; then
            cp -L "$path" "$stage/lib/$soname"
        fi
    done
    # Make sure every bundled library resolves to the bundled copy.
    for b in "${bins[@]}"; do
        if ldd "$stage/$b" | grep -q "not found" ||
            ldd "$stage/$b" | grep -F "$(ls "$stage/lib")" | grep -vq "$stage/lib/"; then
            echo "$b: missing libraries" >&2
            ldd "$stage/$b" >&2
            exit 1
        fi
    done
else
    # Windows looks for DLLs beside the .exe. Follow the imports of the
    # programs (and of Ruby's encoding libraries, copied below) and copy
    # every DLL that comes from Ruby or its MSYS2 toolchain rather than
    # from Windows itself, repeating until nothing new turns up.
    rubybin="$(ruby -e 'print RbConfig::CONFIG["bindir"]')"
    # The Ruby DLL's embedded manifest names a side-by-side assembly,
    # ruby_builtin_dlls: that folder, with its .manifest, must sit beside
    # it or Windows refuses to start the program (0xC0150002).
    if [ -d "$rubybin/ruby_builtin_dlls" ]; then
        cp -r "$rubybin/ruby_builtin_dlls" "$stage/"
    fi
    search=("$rubybin")
    if [ -n "${RI_DEVKIT:-}" ]; then
        search+=("$(cygpath -u "$RI_DEVKIT")/ucrt64/bin")
    fi
    archdir="$(ruby -e 'print RbConfig::CONFIG["rubyarchdir"]')"
    pending=("$stage"/*.exe $(find "$archdir/enc" -name '*.so'))
    declare -A seen=()
    while [ ${#pending[@]} -gt 0 ]; do
        file="${pending[0]}"
        pending=("${pending[@]:1}")
        for dll in $(objdump -p "$file" | awk '/DLL Name:/ { print $3 }'); do
            key="${dll,,}"
            [ -n "${seen[$key]:-}" ] && continue
            seen[$key]=1
            [ -f "$stage/ruby_builtin_dlls/$dll" ] && continue
            for dir in "${search[@]}"; do
                if [ -f "$dir/$dll" ]; then
                    cp "$dir/$dll" "$stage/"
                    pending+=("$stage/$dll")
                    break
                fi
            done
        done
    done
    # Anything else imported should come with Windows. The shader compiler
    # (d3dcompiler_47.dll) is missing from some editions, so a copy from the
    # Windows SDK's redistributables goes along when it is.
    sdk_redist="$(ls -d "/c/Program Files (x86)/Windows Kits/10/Redist/D3D/x64" 2>/dev/null || true)"
    for dll in "${!seen[@]}"; do
        [[ "$dll" == api-ms-* || -f "$stage/$dll" ]] && continue
        if ! ls /c/Windows/System32 | grep -qix "$dll"; then
            if [ -n "$sdk_redist" ] && [ -f "$sdk_redist/$dll" ]; then
                cp "$sdk_redist/$dll" "$stage/"
            else
                echo "warning: $dll is imported but neither bundled nor part of this Windows" >&2
            fi
        fi
    done
    if [ ! -f "$stage/d3dcompiler_47.dll" ] && [ -n "$sdk_redist" ]; then
        cp "$sdk_redist/d3dcompiler_47.dll" "$stage/"
    fi
    echo "bundled DLLs:" "$stage"/*.dll
fi

# Ruby's encoding tables; without them not even UTF-8 is known. The
# programs point Ruby here at start (rgx_runtime::use_bundled_ruby).
archdir="$(ruby -e 'print RbConfig::CONFIG["rubyarchdir"]')"
mkdir -p "$stage/ruby"
cp -r "$archdir/enc" "$stage/ruby/"

# The mods made for this project, and how to get started.
mkdir -p "$stage/mods"
cp -r mods/lighting mods/rebrand mods/battle_ui "$stage/mods/"
cp LICENSE "$stage/"
cp packaging/README.txt "$stage/README.txt"
# For a desktop shortcut to rgx-launcher.
cp packaging/rgx-launcher.png "$stage/"

cd dist
if [ "$os" = linux ]; then
    tar -czf "$name.tar.gz" "$name"
    echo "dist/$name.tar.gz"
else
    if command -v 7z >/dev/null; then
        7z a -tzip -bso0 "$name.zip" "$name"
    else
        powershell -NoProfile -Command "Compress-Archive -Path '$name' -DestinationPath '$name.zip' -Force"
    fi
    echo "dist/$name.zip"
fi
