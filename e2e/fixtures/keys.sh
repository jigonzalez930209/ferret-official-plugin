#!/usr/bin/env bash
# Makes the samples of official-cert again: bash keys.sh
# Needs OpenSSL, GnuPG and OpenSSH. The private keys are thrown away, but for that of
# `sample.p12`, whose password is `kiwi`, and that of `sample.pfx`, which has none.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
name="/CN=ferret-test/O=Kiwi"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout ca.key -out ca.pem \
    -days 36500 -subj "$name" -addext "subjectAltName=DNS:example.com" 2>/dev/null
openssl req -new -newkey rsa:1024 -nodes -keyout weak.key -out "$here/sample.csr" -subj "$name" \
    -addext "subjectAltName=DNS:kiwi.example" 2>/dev/null
openssl pkcs12 -export -inkey ca.key -in ca.pem -passout pass:kiwi -out "$here/sample.p12"
openssl pkcs12 -export -legacy -inkey ca.key -in ca.pem -passout pass: -out "$here/sample.pfx"
touch index.txt
echo 01 >number
printf '[ca]\ndefault_ca=d\n[d]\ndatabase=index.txt\ncrlnumber=number\ndefault_md=sha256\ndefault_crl_days=36500\nunique_subject=no\n' >ca.conf
openssl x509 -req -in "$here/sample.csr" -CA ca.pem -CAkey ca.key -set_serial 0x0A1B2C -days 36500 -out lost.pem 2>/dev/null
openssl ca -config ca.conf -keyfile ca.key -cert ca.pem -revoke lost.pem 2>/dev/null
openssl ca -config ca.conf -keyfile ca.key -cert ca.pem -gencrl -out list.pem 2>/dev/null
openssl crl -in list.pem -outform DER -out "$here/sample.crl"
ssh-keygen -q -t ed25519 -N "" -C "ana@ferret-test" -f ssh
cp ssh.pub "$here/sample.pub"
export GNUPGHOME=$tmp/gpg
mkdir -m 700 gpg
gpg --batch --quiet --passphrase "" --quick-generate-key "Ana Kiwi (ferret-test) <ana@example.com>" rsa2048 sign,cert 50y 2>/dev/null
gpg --batch --quiet --passphrase "" --quick-add-key "$(gpg --list-keys --with-colons 2>/dev/null | awk -F: '/^fpr/{print $10; exit}')" rsa2048 encr 1y 2>/dev/null
gpg --armor --export >"$here/sample.asc" 2>/dev/null
gpg --export >"$here/sample.gpg" 2>/dev/null
cp "$here/sample.gpg" "$here/sample.pgp"
chmod 644 "$here"/sample.{csr,crl,p12,pfx,pub,asc,gpg,pgp}
gpg --list-keys --with-subkey-fingerprint 2>/dev/null
ssh-keygen -lf ssh.pub
gpgconf --kill all
