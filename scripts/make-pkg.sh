#!/usr/bin/env bash
# Builds a universal (Apple Silicon + Intel) macOS installer for ALIAS FILTER:
#   target/pkg/ALIAS FILTER-<version>-universal.pkg
# It installs only the plugins:
#   /Library/Audio/Plug-Ins/VST3/ALIAS FILTER.vst3
#   /Library/Audio/Plug-Ins/CLAP/ALIAS FILTER.clap
#   /Library/Audio/Plug-Ins/Components/ALIAS FILTER.component (AU, for Logic Pro and GarageBand)
# No standalone app.
#
# Made from COIL's scripts/make-pkg.sh (signed). Builds only: nothing is published.
#
# Usage: scripts/make-pkg.sh [--skip-build]
#
# Signing (scripts/sign.sh): with the Developer ID certificates in the keychain, the plugins and the
# package are signed, and the package is notarized and stapled, so macOS opens it without warnings.
# SKL_NO_NOTARIZE=1 signs without notarizing (quick tests); SKL_UNSIGNED=1 is the old ad-hoc build.
# Files installed from a .pkg don't get the download quarantine flag either way.
set -euo pipefail

cd "$(dirname "$0")/.."
source scripts/sign.sh

NAME="ALIAS FILTER"
BUNDLE="ALIAS FILTER"
PKG_ID="com.spacekidlabs.aliasfilter.pkg"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
OUT_DIR="target/pkg"
STAGE="$OUT_DIR/stage"
RES="$OUT_DIR/resources"
PKG_NAME="ALIAS FILTER-$VERSION-universal.pkg"
AU="ALIAS FILTER.component"

MIN_MACOS="11.0"

if [[ "${1:-}" != "--skip-build" ]]; then
  MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS" cargo xtask bundle-universal alias-filter --release --locked
fi

rm -rf "$OUT_DIR"
mkdir -p "$STAGE/Library/Audio/Plug-Ins/VST3" "$STAGE/Library/Audio/Plug-Ins/CLAP" "$STAGE/Library/Audio/Plug-Ins/Components" "$RES"
cp -R "target/bundled/$BUNDLE.vst3" "$STAGE/Library/Audio/Plug-Ins/VST3/"
cp -R "target/bundled/$BUNDLE.clap" "$STAGE/Library/Audio/Plug-Ins/CLAP/"
scripts/bundle-au.py "target/bundled/$BUNDLE.clap/Contents/MacOS/$BUNDLE" "$STAGE/Library/Audio/Plug-Ins/Components/$AU"

for bundle in "$STAGE/Library/Audio/Plug-Ins/VST3/$BUNDLE.vst3" "$STAGE/Library/Audio/Plug-Ins/CLAP/$BUNDLE.clap" "$STAGE/Library/Audio/Plug-Ins/Components/$AU"; do
  bin="$bundle/Contents/MacOS/$BUNDLE"
  # Both architectures must be present, or Intel (or Apple Silicon) users get a plugin that won't load.
  archs="$(lipo -archs "$bin")"
  [[ "$archs" == *arm64* && "$archs" == *x86_64* ]] || { echo "error: $bin has only: $archs (run without --skip-build)" >&2; exit 1; }

  # nih-plug's bundler writes 1.0.0 into Info.plist and sets no minimum macOS.
  plist="$bundle/Contents/Info.plist"
  /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" "$plist"
  /usr/libexec/PlistBuddy -c "Set :CFBundleVersion $VERSION" "$plist"
  plutil -replace LSMinimumSystemVersion -string "$MIN_MACOS" "$plist"
  xattr -cr "$bundle"
  skl_sign_bundle "$bundle"
done

# Without this, Installer may "relocate" the plugins to wherever an older copy
# with the same bundle ID lives (for example ~/Library or target/bundled), and may skip
# reinstalling the same or an older version.
pkgbuild --analyze --root "$STAGE" "$OUT_DIR/components.plist" >/dev/null
i=0
while /usr/libexec/PlistBuddy -c "Print :$i" "$OUT_DIR/components.plist" >/dev/null 2>&1; do
  plutil -replace "$i.BundleIsRelocatable" -bool NO "$OUT_DIR/components.plist"
  plutil -replace "$i.BundleIsVersionChecked" -bool NO "$OUT_DIR/components.plist"
  i=$((i + 1))
done

# Every installer replaces the old version (rule 3591c5abc88a): after installing into /Library,
# remove this plugin's own older bundles from the user's ~/Library/Audio/Plug-Ins (test builds,
# hand copies) so a DAW can't load the old one, then make macOS re-read its AU list. The names
# are the ones this package installs, so nothing else is touched.
SCRIPTS="$OUT_DIR/scripts"
rm -rf "$SCRIPTS"
mkdir -p "$SCRIPTS"
{
  echo '#!/bin/sh'
  echo 'user=$(stat -f %Su /dev/console 2>/dev/null)'
  echo 'if [ -n "$user" ] && [ "$user" != "root" ]; then'
  echo '  home=$(dscl . -read "/Users/$user" NFSHomeDirectory 2>/dev/null | awk '"'"'{print $2}'"'"')'
  echo '  if [ -n "$home" ] && [ -d "$home/Library/Audio/Plug-Ins" ]; then'
  (cd "$STAGE/Library/Audio/Plug-Ins" && find . -mindepth 2 -maxdepth 2 \( -name '*.vst3' -o -name '*.clap' -o -name '*.component' -o -name '*.vst' \)) |
    sed 's|^\./||' | while IFS= read -r rel; do
      printf '    rm -rf "$home/Library/Audio/Plug-Ins/%s"\n' "$rel"
    done
  echo '  fi'
  echo 'fi'
  echo 'killall -9 AudioComponentRegistrar >/dev/null 2>&1 || true'
  echo 'exit 0'
} > "$SCRIPTS/postinstall"
chmod +x "$SCRIPTS/postinstall"

pkgbuild \
  --root "$STAGE" \
  --component-plist "$OUT_DIR/components.plist" \
  --identifier "$PKG_ID.plugins" \
  --version "$VERSION" \
  --install-location / \
  --scripts "$SCRIPTS" \
  "$OUT_DIR/plugins.pkg" >/dev/null

sed "s/@VERSION@/$VERSION/g" scripts/pkg/welcome.html > "$RES/welcome.html"

cat > "$OUT_DIR/distribution.xml" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
  <title>$NAME $VERSION</title>
  <welcome file="welcome.html" mime-type="text/html"/>
  <options customize="never" require-scripts="false" hostArchitectures="arm64,x86_64"/>
  <domains enable_localSystem="true" enable_anywhere="false" enable_currentUserHome="false"/>
  <volume-check>
    <allowed-os-versions><os-version min="$MIN_MACOS"/></allowed-os-versions>
  </volume-check>
  <choices-outline>
    <line choice="plugins"/>
  </choices-outline>
  <choice id="plugins" title="$NAME (VST3 + CLAP + AU)">
    <pkg-ref id="$PKG_ID.plugins"/>
  </choice>
  <pkg-ref id="$PKG_ID.plugins" version="$VERSION" onConclusion="none">plugins.pkg</pkg-ref>
</installer-gui-script>
EOF

productbuild \
  ${SKL_PKG_SIGN[@]+"${SKL_PKG_SIGN[@]}"} \
  --distribution "$OUT_DIR/distribution.xml" \
  --resources "$RES" \
  --package-path "$OUT_DIR" \
  --identifier "$PKG_ID" \
  --version "$VERSION" \
  "$OUT_DIR/$PKG_NAME" >/dev/null

rm -rf "$STAGE" "$RES" "$OUT_DIR/plugins.pkg" "$OUT_DIR/components.plist" "$OUT_DIR/distribution.xml"
skl_notarize "$OUT_DIR/$PKG_NAME"
echo "Created $OUT_DIR/$PKG_NAME"
