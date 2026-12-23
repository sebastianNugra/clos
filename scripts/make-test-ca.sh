#!/bin/sh
# Creates a certificate authority for the boot tests and a certificate for the
# servers that they imitate: make-test-ca.sh <directory>
# Only programs built with CLOS_TEST_ROOT trust it. The keys stay in <directory>.
set -eu

directory=$1
# Certificates are valid for 30 days. Renew them well before that.
if [ -n "$(find "$directory/server.pem" -mtime -20 2>/dev/null)" ]; then
    exit 0
fi
rm -rf "$directory"
mkdir -p "$directory"
cd "$directory"

new_key() {
    openssl genpkey -quiet -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1"
    chmod 600 "$1"
}

new_key root.key
openssl req -x509 -new -key root.key -days 30 -subj "/CN=CLOS test authority" \
    -addext "basicConstraints=critical,CA:TRUE" -outform DER -out root.der
new_key server.key
printf 'subjectAltName=DNS:api.anthropic.com,DNS:api.openai.com,DNS:page.example\n' > names
openssl req -new -key server.key -subj "/CN=CLOS test server" -out server.csr
openssl x509 -req -in server.csr -CA root.der -CAkey root.key -CAcreateserial -days 30 \
    -extfile names -out server.pem 2>/dev/null
rm -f server.csr names
echo "Created a certificate authority for tests"
