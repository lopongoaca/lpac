#!/bin/sh
# Compila y arma "dist/lpac.app".
set -eu
cd "$(dirname "$0")/.."
cargo build --release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app="dist/lpac.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/lpac "$app/Contents/MacOS/"
cp assets/icon.icns "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>lpac</string>
<key>CFBundleDisplayName</key><string>lpac</string>
<key>NSHumanReadableCopyright</key><string>Consola, notas y agentes de IA en un solo lugar.
© 2026 elepea</string>
<!-- El identificador original: de él dependen los permisos de macOS. -->
<key>CFBundleIdentifier</key><string>com.lopongoaca.elepe-console</string>
<key>CFBundleExecutable</key><string>lpac</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
# Con una identidad fija macOS reconoce cada versión como la misma app y conserva
# sus permisos. ELEPE_SIGN elige otra; "-" firma sin identidad.
identity=${ELEPE_SIGN:-$(security find-identity -v -p codesigning | awk '/Developer ID Application/ {print $2; exit}')}
if [ -z "$identity" ]; then
  echo "Aviso: no hay certificado Developer ID; se firma sin identidad y los permisos no se conservarán." >&2
  identity=-
fi
codesign --force --timestamp=none --sign "$identity" "$app"
echo "Listo: $app"
