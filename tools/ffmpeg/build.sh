#!/usr/bin/env bash
# MDM's own ffmpeg for Windows (#2316): ffmpeg built with only what MDM uses
# (tools/ffmpeg/components.txt), in place of a general-purpose build ten times its size.
#
#   tools/ffmpeg/build.sh <win64|winarm64|win32> <out dir>
#
# On Linux (x86-64), with curl, make, nasm, meson, ninja, pkg-config, python3 and zip. Every
# source and the toolchain (llvm-mingw) is downloaded at a pinned version and checked against its
# SHA-256 below before anything is unpacked; a mismatch stops the build. ffmpeg is LGPL 2.1 or
# later here (no --enable-gpl), its libraries shared (ffmpeg.exe and ffprobe.exe share them) and
# every other library linked into them, so the zip needs nothing but Windows' own DLLs (checked
# at the end). The zip:
#
#   mdm-ffmpeg-<ffmpeg version>-<MDM_BUILD>-<target>.zip
#     bin/ ffmpeg.exe, ffprobe.exe, their DLLs, README.txt (versions, sources, configure line)
#          and each library's licence (LICENSE-*.txt)
#
# MDM installs its version as <ffmpeg's major.minor>.<MDM_BUILD> (9.1.20261203): MDM_BUILD is
# this recipe's date, raised whenever the recipe changes (a new MDM_BUILD is a new version MDM
# updates to). Run by .github/workflows/ffmpeg.yml, which tests the zip (tools/ffmpeg/test.py).
set -euo pipefail

TARGET=${1:?target: win64, winarm64 or win32}
OUT=$(mkdir -p "${2:?out dir}" && cd "$2" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${WORK:-$PWD/ffmpeg-build-$TARGET}
JOBS=${JOBS:-$(nproc)}

MDM_BUILD=20261203
FFMPEG_VERSION=9.1

# name|url|sha256
SOURCES=(
  "ffmpeg|https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz|1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433"
  "llvm-mingw|https://github.com/mstorsjo/llvm-mingw/releases/download/20261117/llvm-mingw-20261117-ucrt-ubuntu-22.04-x86_64.tar.xz|e7a15a49a2ea95e9f3d8a9d0cfabe5052a4b10fb4777cc54de5a8c27b64bb701"
  "zlib|https://github.com/madler/zlib/releases/download/v1.4/zlib-1.4.tar.gz|02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584"
  "lame|https://downloads.sourceforge.net/project/lame/lame/3.100/lame-3.100.tar.gz|ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e"
  "opus|https://downloads.xiph.org/releases/opus/opus-1.6.1.tar.gz|6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1"
  "libvpx|https://github.com/webmproject/libvpx/archive/refs/tags/v1.16.0.tar.gz|7a479a3c66b9f5d5542a4c6a1b7d3768a983b1e5c14c60a9396edc9b649e015c"
  "openh264|https://github.com/cisco/openh264/archive/refs/tags/v2.7.0.tar.gz|5178775c8b440073e70920e97d195efff721c0e56d0a78cc82c919e95d54924d"
  "dav1d|https://downloads.videolan.org/pub/videolan/dav1d/1.5.5/dav1d-1.5.5.tar.xz|ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e"
)

case "$TARGET" in
  win64) TRIPLE=x86_64-w64-mingw32; ARCH=x86_64; FAMILY=x86_64; VPX=x86_64-win64-gcc; H264=x86_64; VPX_AS=--as=nasm; OPUS= ;;
  # Opus can't ask Windows on ARM what the processor has: its NEON code always, as ARM64 has it.
  winarm64) TRIPLE=aarch64-w64-mingw32; ARCH=aarch64; FAMILY=aarch64; VPX=arm64-win64-gcc; H264=arm64; VPX_AS=; OPUS=--disable-rtcd ;;
  win32) TRIPLE=i686-w64-mingw32; ARCH=x86; FAMILY=x86; VPX=x86-win32-gcc; H264=i386; VPX_AS=--as=nasm; OPUS= ;;
  *) echo "unknown target $TARGET" >&2; exit 2 ;;
esac

mkdir -p "$WORK/dl" "$WORK/src"
PREFIX="$WORK/prefix"
mkdir -p "$PREFIX/include" "$PREFIX/lib/pkgconfig"

# Each source, downloaded once, checked, unpacked into src/<name>.
fetch() {
  local name=$1 url=$2 sum=$3 file="$WORK/dl/${2##*/}"
  if [ ! -f "$file" ]; then curl -fsSL --retry 3 -o "$file.tmp" "$url" && mv "$file.tmp" "$file"; fi
  echo "$sum  $file" | sha256sum -c --quiet - || { echo "$name: SHA-256 mismatch" >&2; rm -f "$file"; exit 1; }
  rm -rf "$WORK/src/$name" && mkdir -p "$WORK/src/$name"
  tar -xf "$file" -C "$WORK/src/$name" --strip-components=1
}
for s in "${SOURCES[@]}"; do IFS='|' read -r name url sum <<<"$s"; fetch "$name" "$url" "$sum"; done

export PATH="$WORK/src/llvm-mingw/bin:$PATH"
export CC=$TRIPLE-clang CXX=$TRIPLE-clang++ AR=llvm-ar RANLIB=llvm-ranlib NM=llvm-nm STRIP=llvm-strip
export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig" PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig"
# 32-bit: SSE2, which MDM's own 32-bit build needs already (Rust's i686 targets do); LAME's SSE
# code needs it.
SSE=; [ "$TARGET" = win32 ] && SSE="-msse2"
export CFLAGS="-O2 $SSE -I$PREFIX/include" CXXFLAGS="-O2 $SSE -I$PREFIX/include" LDFLAGS="-L$PREFIX/lib"
SYSROOT="$WORK/src/llvm-mingw/$TRIPLE/lib"

# zlib: its sources compiled as they are (PNG pictures, compressed MKV and MP4 headers).
( cd "$WORK/src/zlib"
  for c in adler32 compress crc32 deflate gzclose gzlib gzread gzwrite infback inffast inflate \
           inftrees trees uncompr zutil; do $CC $CFLAGS -c $c.c -o $c.o; done
  $AR rcs "$PREFIX/lib/libz.a" ./*.o
  cp zlib.h zconf.h "$PREFIX/include/" )

# LAME: MP3.
( cd "$WORK/src/lame"
  ./configure --host=$TRIPLE --prefix="$PREFIX" --disable-shared --enable-static \
    --disable-frontend --disable-decoder --disable-gtktest
  make -j"$JOBS" >/dev/null && make install >/dev/null )

# Opus.
( cd "$WORK/src/opus"
  ./configure --host=$TRIPLE --prefix="$PREFIX" --disable-shared --enable-static \
    --disable-doc --disable-extra-programs --disable-stack-protector $OPUS
  make -j"$JOBS" >/dev/null && make install >/dev/null )

# libvpx: the VP9 encoder only (ffmpeg decodes VP8 and VP9 itself).
( cd "$WORK/src/libvpx"
  CROSS=$TRIPLE- ./configure --target=$VPX --prefix="$PREFIX" --disable-shared --enable-static \
    --disable-examples --disable-tools --disable-docs --disable-unit-tests \
    --disable-vp8 --disable-vp9-decoder --enable-vp9-encoder $VPX_AS
  make -j"$JOBS" >/dev/null && make install >/dev/null )

# OpenH264: H.264 for an exact part in an MP4 (its ARM assembly is left out on Windows on ARM).
( cd "$WORK/src/openh264"
  asm=Yes; [ "$TARGET" = winarm64 ] && asm=No
  make -j"$JOBS" OS=mingw_nt ARCH=$H264 USE_ASM=$asm CC=$CC CXX=$CXX AR=$AR \
    PREFIX="$PREFIX" install-static >/dev/null )

# dav1d: AV1, for an exact part of an AV1 video.
cross="$WORK/cross-$TARGET.ini"
cat >"$cross" <<EOF
[binaries]
c = '$TRIPLE-clang'
cpp = '$TRIPLE-clang++'
ar = 'llvm-ar'
strip = 'llvm-strip'
windres = '$TRIPLE-windres'
nasm = 'nasm'
[host_machine]
system = 'windows'
cpu_family = '$FAMILY'
cpu = '$FAMILY'
endian = 'little'
EOF
( cd "$WORK/src/dav1d"
  meson setup build --cross-file "$cross" --prefix="$PREFIX" --libdir=lib --buildtype=release \
    --default-library=static -Denable_tools=false -Denable_tests=false >/dev/null
  ninja -C build install >/dev/null )

# The static libraries' own .pc files may name C++'s and pthreads' import libraries: linked
# from the toolchain's static archives instead (below), so no DLL of theirs is needed.
sed -i -E 's/ -l(stdc\+\+|c\+\+|pthread)\b//g' "$PREFIX"/lib/pkgconfig/*.pc

# ffmpeg: everything off, then the components MDM uses.
enable=()
while read -r kind name _; do
  case "$kind" in ''|'#'*) continue ;; esac
  enable+=("--enable-$kind=$name")
done <"$HERE/components.txt"

build="$WORK/src/ffmpeg/build"
mkdir -p "$build"
( cd "$build"
  ../configure --prefix="$WORK/ffmpeg" --enable-cross-compile --target-os=mingw32 --arch=$ARCH \
    --cross-prefix=$TRIPLE- --cc="$CC" --cxx="$CXX" --ar=llvm-ar --ranlib=llvm-ranlib \
    --nm=llvm-nm --strip=llvm-strip --windres=$TRIPLE-windres --pkg-config=pkg-config \
    --pkg-config-flags=--static --extra-cflags="-I$PREFIX/include" --extra-ldflags="-L$PREFIX/lib" \
    --extra-libs="$SYSROOT/libc++.a $SYSROOT/libunwind.a $SYSROOT/libwinpthread.a" \
    --disable-everything --disable-autodetect --disable-debug --disable-doc --disable-static \
    --enable-shared --disable-avdevice --disable-ffplay --enable-w32threads --enable-network \
    --enable-schannel --enable-zlib --enable-libmp3lame --enable-libopus --enable-libvpx \
    --enable-libopenh264 --enable-libdav1d \
    "${enable[@]}" >"$WORK/configure.txt" || { tail -n 40 ffbuild/config.log >&2; exit 1; }
  make -j"$JOBS" >/dev/null && make install >/dev/null )

# Every component asked for must be in (configure drops one whose library it couldn't find).
python3 - "$HERE/components.txt" "$build/config_components.h" <<'EOF'
import re, sys
wanted = [l.split()[:2] for l in open(sys.argv[1]) if l.strip() and not l.startswith("#")]
have = set(re.findall(r"#define CONFIG_(\w+) 1", open(sys.argv[2]).read()))
missing = [f"{k} {n}" for k, n in wanted if f"{n}_{k}".upper() not in have]
sys.exit("not built: " + ", ".join(missing) if missing else 0)
EOF

# The zip: bin/ with the programs, their DLLs, the notices.
name="mdm-ffmpeg-$FFMPEG_VERSION-$MDM_BUILD-$TARGET"
pack="$WORK/pack/$name"
rm -rf "$WORK/pack" && mkdir -p "$pack/bin"
cp "$WORK/ffmpeg/bin/"*.exe "$WORK/ffmpeg/bin/"*.dll "$pack/bin/"
$STRIP --strip-unneeded "$pack/bin/"*
src="$WORK/src"
cp "$src/ffmpeg/COPYING.LGPLv2.1" "$pack/bin/LICENSE-ffmpeg.txt"
cp "$src/lame/COPYING" "$pack/bin/LICENSE-lame.txt"
cp "$src/opus/COPYING" "$pack/bin/LICENSE-opus.txt"
cat "$src/libvpx/LICENSE" "$src/libvpx/PATENTS" >"$pack/bin/LICENSE-libvpx.txt"
cp "$src/openh264/LICENSE" "$pack/bin/LICENSE-openh264.txt"
cp "$src/dav1d/COPYING" "$pack/bin/LICENSE-dav1d.txt"
cp "$src/zlib/LICENSE" "$pack/bin/LICENSE-zlib.txt"
{
  echo "ffmpeg $FFMPEG_VERSION for Mister Download Manager ($TARGET, MDM build $MDM_BUILD)"
  echo "https://github.com/anefzaoui/misterdownloadmanager/tree/main/tools/ffmpeg"
  echo
  echo "FFmpeg is licensed under the GNU Lesser General Public License 2.1 or later"
  echo "(LICENSE-ffmpeg.txt); this build enables no GPL part. It contains LAME (LGPL),"
  echo "Opus, libvpx, OpenH264, dav1d (BSD) and zlib (zlib licence): LICENSE-*.txt."
  echo "OpenH264 here is built from its source, not Cisco's binary."
  echo
  echo "Sources (SHA-256):"
  for s in "${SOURCES[@]}"; do IFS='|' read -r n u h <<<"$s"; echo "  $u"; echo "    $h"; done
  echo
  echo "Configured with:"
  grep -o 'FFMPEG_CONFIGURATION "[^"]*"' "$build/config.h" | sed 's/^FFMPEG_CONFIGURATION //; s/"//g' | fold -s -w 100 | sed 's/^/  /'
} >"$pack/bin/README.txt"
sed -i 's/$/\r/' "$pack/bin/"*.txt

# Nothing but Windows' own DLLs and its own.
python3 - "$pack/bin" <<'EOF'
import pathlib, re, subprocess, sys
own = {p.name.lower() for p in pathlib.Path(sys.argv[1]).glob("*.dll")}
system = re.compile(r"(kernel32|user32|advapi32|bcrypt|ncrypt|crypt32|secur32|ws2_32|ole32|shell32|"
                    r"shlwapi|psapi|gdi32|api-ms-win-crt-[a-z0-9-]+|api-ms-win-core-[a-z0-9-]+)\.dll")
bad = []
for f in sorted(pathlib.Path(sys.argv[1]).glob("*.[ed][xl][el]")):
    out = subprocess.run(["llvm-readobj", "--coff-imports", str(f)], capture_output=True, text=True, check=True).stdout
    for dll in sorted({d.lower() for d in re.findall(r"Name: (\S+\.dll)", out, re.I)}):
        if dll not in own and not system.fullmatch(dll):
            bad.append(f"{f.name} needs {dll}")
sys.exit("\n".join(bad) if bad else 0)
EOF

( cd "$WORK/pack" && rm -f "$OUT/$name.zip" && zip -qr -X "$OUT/$name.zip" "$name" )
ls -l "$OUT/$name.zip"
du -b "$pack/bin"/* | sort -n
