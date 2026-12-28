#!/usr/bin/env bash
# Makes the samples of official-package again: bash packages.sh
# Needs squashfs-tools, GCC, Flatpak, and Docker for msitools.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"

mkdir -p app/usr/bin app/usr/share
printf '[Desktop Entry]\nType=Application\nName=Kiwi\nName[es]=Kiwi verde\nComment=A green fruit\nExec=kiwi %%f\nIcon=kiwi\nCategories=Utility;\nX-AppImage-Version=1.2.3\n' >app/kiwi.desktop
cp "$here/sample.png" app/kiwi.png
ln -s kiwi.png app/.DirIcon
printf '#!/bin/sh\necho kiwi\n' >app/usr/bin/kiwi
for i in $(seq 300); do echo "kiwi $i" >"app/usr/share/kiwi-$i.txt"; done
head -c 300000 /dev/zero | tr '\0' k >app/usr/share/big.txt
echo 'int main(void) { return 0; }' >main.c
gcc -s -o runtime main.c
mksquashfs app app.squashfs -comp zstd -quiet -noappend -all-root >/dev/null
cat runtime app.squashfs >"$here/sample.appimage"
for comp in gzip xz; do mksquashfs app "$here/../../crates/ferret-plugin-package/tests/$comp.squashfs" -comp $comp -quiet -noappend -all-root >/dev/null; done

mkdir -p snap/meta
printf 'name: kiwi\nversion: "1.2"\nsummary: A green fruit\ndescription: |\n  It is green.\n  And good.\nconfinement: strict\nbase: core24\napps:\n  kiwi:\n    command: kiwi\n    plugs: [home, network]\n' >snap/meta/snap.yaml
mksquashfs snap "$here/sample.snap" -comp xz -quiet -noappend -all-root >/dev/null

mkdir -p pak/files/bin pak/export
printf '[Application]\nname=org.example.Kiwi\nruntime=org.freedesktop.Platform/x86_64/24.08\nsdk=org.freedesktop.Sdk/x86_64/24.08\ncommand=kiwi\n\n[Context]\nshared=network;\nsockets=wayland;\nfilesystems=home;\n' >pak/metadata
cp app/usr/bin/kiwi pak/files/bin/kiwi
flatpak build-export repo pak stable >/dev/null 2>&1
flatpak build-bundle repo "$here/sample.flatpak" org.example.Kiwi stable >/dev/null 2>&1

cat >kiwi.wxs <<'X'
<?xml version="1.0"?>
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Product Id="*" Name="Kiwi" Version="1.2.3" Manufacturer="Ana" Language="1033" UpgradeCode="5f3b1f1a-6d0c-4c0e-9a57-0a5b1b4f3c11">
    <Package InstallerVersion="200" Compressed="yes" Description="A green fruit" InstallScope="perMachine"/>
    <Media Id="1" Cabinet="kiwi.cab" EmbedCab="yes"/>
    <Directory Id="TARGETDIR" Name="SourceDir"><Directory Id="ProgramFilesFolder"><Directory Id="KIWI" Name="Kiwi Fruit">
      <Component Id="One" Guid="7d0c0f2e-3a5c-4a39-8d1c-6b8f6d0c9a01"><File Id="kiwi.txt" Name="kiwi.txt" Source="kiwi.txt" KeyPath="yes"/></Component>
    </Directory></Directory></Directory>
    <Feature Id="All" Level="1"><ComponentRef Id="One"/></Feature>
  </Product>
</Wix>
X
echo "The kiwi is green" >kiwi.txt
docker run --rm -v "$tmp:/w" -w /w ubuntu:24.04 sh -c "apt-get -qq update >/dev/null 2>&1; apt-get -qq install -y wixl >/dev/null 2>&1; wixl -o kiwi.msi kiwi.wxs; chown $(id -u):$(id -g) kiwi.msi"
cp kiwi.msi "$here/sample.msi"

mkdir -p kiwi-1.2.3/src
printf '[package]\nedition = "2024"\nname = "kiwi"\nversion = "1.2.3"\nauthors = ["Ana"]\ndescription = "A green fruit"\nlicense = "MIT"\nrust-version = "1.85"\n\n[dependencies.serde]\nversion = "1"\n' >kiwi-1.2.3/Cargo.toml
echo '//! Kiwi' >kiwi-1.2.3/src/lib.rs
tar --owner=0 --group=0 -czf "$here/sample.crate" kiwi-1.2.3
chmod 644 "$here"/sample.{appimage,snap,flatpak,msi,crate}
