#!/bin/sh
# Arma, firma y notariza dist/lpac-<versión>-arm64.dmg, listo para publicar.
# Antes, una sola vez, hay que guardar las credenciales de Apple en el llavero:
#   xcrun notarytool store-credentials lpac
set -eu
cd "$(dirname "$0")/.."
profile=${LPAC_NOTARY_PROFILE:-lpac}
[ "$(uname -m)" = arm64 ] || { echo "Hay que armarla en un Mac con Apple Silicon." >&2; exit 1; }
if ! xcrun notarytool history --keychain-profile "$profile" >/dev/null; then
  echo "No se pudo entrar a Apple con el perfil «${profile}»." >&2
  echo "Si aún no existe: xcrun notarytool store-credentials $profile" >&2
  exit 1
fi

# `submit --wait` termina bien aunque Apple lo rechace: se mira el resultado.
notarize() {
  result=$(xcrun notarytool submit "$1" --keychain-profile "$profile" --wait --no-progress)
  echo "$result"
  case "$result" in
    *"status: Accepted"*) ;;
    *) echo "Apple no lo aceptó. El motivo: xcrun notarytool log <id> --keychain-profile $profile" >&2; exit 1 ;;
  esac
}

LPAC_RELEASE=1 ./scripts/bundle.sh
app="dist/lpac.app"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
dmg="dist/lpac-$version-arm64.dmg"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rm -f "$dmg"

# La app lleva su propio comprobante, para que abra sin internet.
ditto -c -k --keepParent "$app" "$work/lpac.zip"
notarize "$work/lpac.zip"
xcrun stapler staple "$app"

mkdir "$work/dmg"
ditto "$app" "$work/dmg/lpac.app"
ln -s /Applications "$work/dmg/Applications"
hdiutil create -quiet -volname lpac -srcfolder "$work/dmg" -fs HFS+ -format UDZO "$work/lpac.dmg"
identity=$(codesign -dvv "$app" 2>&1 | sed -n 's/^Authority=\(Developer ID Application.*\)/\1/p')
codesign --force --timestamp --sign "$identity" "$work/lpac.dmg"
notarize "$work/lpac.dmg"
xcrun stapler staple "$work/lpac.dmg"
spctl --assess --type execute --verbose "$app"
spctl --assess --type open --context context:primary-signature --verbose "$work/lpac.dmg"
mv "$work/lpac.dmg" "$dmg"
shasum -a 256 "$dmg"
