#!/usr/bin/env bash
# Makes the certificates in this folder again. They protect nothing: the keys are
# public, and only the tests in ../with_a_hub.rs use them.
set -euo pipefail
cd "$(dirname "$0")"
# About 73 years.
days=26900
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT

authority() { # <name>
  openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$work/$1.key"
  openssl req -x509 -new -key "$work/$1.key" -subj "/CN=test authority $1" \
    -days "$days" \
    -addext "basicConstraints=critical,CA:TRUE,pathlen:0" \
    -addext "keyUsage=critical,keyCertSign,cRLSign" -out "$work/$1.pem"
  openssl x509 -in "$work/$1.pem" -outform DER -out "authority-$1.der"
}

server() { # <file> <authority> <name in the certificate>
  openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$work/$1.key"
  openssl req -new -key "$work/$1.key" -subj "/CN=$3" -out "$work/$1.csr"
  printf 'subjectAltName=DNS:%s\nextendedKeyUsage=serverAuth\n' "$3" >"$work/$1.ext"
  openssl x509 -req -in "$work/$1.csr" -CA "$work/$2.pem" -CAkey "$work/$2.key" \
    -days "$days" -extfile "$work/$1.ext" \
    -outform DER -out "$1.der"
  openssl pkcs8 -topk8 -nocrypt -in "$work/$1.key" -outform DER -out "$1.key.der"
}

authority a
authority b
server hub-a a tinytop-hub.internal
server hub-b b tinytop-hub.internal
server other-name-a a example.internal
