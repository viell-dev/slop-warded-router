# shellcheck shell=bash
# Reads Warded's entry in the crates.io sparse index. release-index.sh and pages-resolve.sh source
# this file; each decides how to retry and what the entry must show.

# read_index <file> <user agent> <curl retries>
# Writes the response body to the file and prints the HTTP status. Fails when curl cannot complete
# the request within its retries.
read_index() {
    curl --silent --show-error --connect-timeout 10 --max-time 30 --retry "$3" \
        --user-agent "$2" --header 'Cache-Control: no-cache' \
        --output "$1" --write-out '%{http_code}' https://index.crates.io/wa/rd/warded
}
