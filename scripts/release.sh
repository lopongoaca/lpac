#!/bin/sh
# Arma, firma y notariza dist/lpac-<versión>-arm64.zip, listo para publicar.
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
LPAC_RELEASE=1 ./scripts/bundle.sh
app="dist/lpac.app"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
zip="dist/lpac-$version-arm64.zip"
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
# `submit --wait` termina bien aunque Apple la rechace: se mira el resultado.
result=$(xcrun notarytool submit "$zip" --keychain-profile "$profile" --wait)
echo "$result"
case "$result" in
  *"status: Accepted"*) ;;
  *) echo "Apple no la aceptó. El motivo: xcrun notarytool log <id> --keychain-profile $profile" >&2; rm -f "$zip"; exit 1 ;;
esac
# El comprobante se pega a la app, y el zip se rehace con él.
xcrun stapler staple "$app"
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
spctl --assess --type execute --verbose "$app"
shasum -a 256 "$zip"
