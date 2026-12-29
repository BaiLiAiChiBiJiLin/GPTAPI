#!/bin/bash
# Upgrade an existing managed service. The digest must come from the local build.
set +x
set -Eeuo pipefail
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
umask 077
cd /
fail() { echo "GPT-API: $*" >&2; exit 1; }
[[ $EUID == 0 && $# == 3 && $1 =~ ^[0-9a-f]{64}$ && $2 =~ ^https://[0-9a-z.-]+:8443$ ]] || fail 'Expected SHA256 HTTPS_origin --check|--apply'
digest=$1
origin=$2
mode=$3
[[ $mode == --check || $mode == --apply ]] || fail 'Unknown operation'
host=$(printf '%s' "$origin" | cut -d/ -f3)
pkg="/www/wwwroot/gpt-api/gpt-api-$(printf %.12s "$digest").tar.gz"
config=/etc/gpt-api
vault=/etc/gpt-api-vault
master=$vault/master.key
secret=$config/secrets.env
db=/var/lib/gpt-api/baili.db
service=gpt-api.service
verify() { printf '%s  %s\n' "$digest" "$1" | sha256sum -c -; }
health() {
    curl --noproxy '*' -fsS --max-time 6 -H "Host: $host" -H 'X-Forwarded-Proto: https' http://127.0.0.1:9151/api/session
}
for f in "$pkg" "$db" "$secret" "$config/server.env" "$config/.managed"; do
    [[ -f $f && $(realpath -e "$f") == "$f" ]] || fail 'Missing or indirect team deployment file'
done
verify "$pkg"
grep -Fxq "BAILI_ORIGIN=$origin" "$config/server.env"
grep -Fxq 'BAILI_PORT=9151' "$config/server.env"
[[ $(stat -c %u:%a "$secret") == 0:600 && $(stat -c %u:%a "$config") == 0:700 ]] || fail 'Check private config ownership'
systemctl is-active --quiet "$service"
health | grep -q '"initialized":true' || fail 'Administrator is not initialized'
if grep -Eq 'GPT_API_OPENAI_(ADMIN_KEY_FILE|PROJECT_ID)' "$secret" "$config/server.env"; then
    fail 'OpenAI management appears configured, inspect manually before updating'
fi
if [[ -e $vault || -L $vault ]]; then
    [[ -d $vault && $(realpath -e "$vault") == "$vault" && $(stat -c %u:%G:%a "$vault") == 0:gpt-api:710 ]] || fail 'Unexpected vault directory permissions'
fi
if grep -q 'GPT_API_VAULT_KEY_FILE' "$config/server.env"; then fail 'Existing custom vault configuration'; fi
bound=0
if grep -q 'GPT_API_VAULT_KEY_FILE' "$secret"; then
    grep -Fxq "GPT_API_VAULT_KEY_FILE=$master" "$secret" || fail 'Non-standard vault path'
    bound=1
fi
if [[ $bound == 1 || -e $master || -L $master ]]; then
    [[ -f $master && ! -L $master && $(stat -c %U:%G:%a "$master") == gpt-api:gpt-api:600 ]] || fail 'Check original master key'
    grep -Eq '^[0-9a-fA-F]{64}$' "$master" || fail 'Invalid original master key'
fi
# No user rows or secrets are printed. Refuse to displace existing ciphertext.
python3 - "$db" "$bound" <<'PY'
import sqlite3,sys
con=sqlite3.connect('file:'+sys.argv[1]+'?mode=ro',uri=True)
def one(sql): return con.execute(sql).fetchone()[0]
if one("select count(*) from ledger where status in ('reserved','forwarded')"):
    sys.exit("Active requests, try a quiet period")
if one("select count(*) from sqlite_master where name='member_keys'") and one("select count(*) from member_keys") and sys.argv[2]!="1":
    sys.exit("Existing encrypted data, restore its original master key")
if one("pragma quick_check")!="ok": sys.exit("SQLite health check failed")
print("SQLite OK, no active requests")
PY
echo 'Team service preflight OK'
[[ $mode == --apply ]] || exit 0
work=$(mktemp -d /root/gpt-api-update.XXXXXXXX)
cd "$work"
install -o root -g root -m 0600 "$pkg" app.tar.gz
verify app.tar.gz
tar --no-same-owner -xzf app.tar.gz
bash ./install.sh --check "$origin" 9151
echo "Release directory $work"
if [[ $bound == 0 ]]; then
    if [[ ! -d $vault ]]; then install -d -o root -g gpt-api -m 0710 "$vault"; fi
    if [[ ! -e $master ]]; then
        tempkey=$(mktemp "$vault/.new.XXXXXXXX")
        openssl rand -hex 32 > "$tempkey"
        [[ $(stat -c %s "$tempkey") == 65 ]]
        chmod 0600 "$tempkey"
        chown gpt-api:gpt-api "$tempkey"
        mv -nT "$tempkey" "$master"
        [[ ! -e $tempkey ]] || fail 'Master key created concurrently'
    fi
    cfg=$(mktemp "$config/.vault.XXXXXXXX")
    cat "$secret" > "$cfg"
    printf '\nGPT_API_VAULT_KEY_FILE=%s\n' "$master" >> "$cfg"
    chmod 0600 "$cfg"
    mv -T "$cfg" "$secret"
fi
# install.sh takes the offline backup before replacing the binary or migrating.
if ! cmp -s ./gpt-api-server /opt/gpt-api/gpt-api-server; then
    bash ./install.sh --update
elif [[ $bound == 0 ]]; then
    bash ./install.sh --backup
fi
systemctl is-active --quiet "$service"
health | grep -q '"openai_admin":false'
health | grep -q '"initialized":true'
python3 - "$db" <<'PY'
import sqlite3,sys
con=sqlite3.connect('file:'+sys.argv[1]+'?mode=ro',uri=True)
if con.execute("select count(*) from sqlite_master where type='table' and name in ('openai_key_audit','member_keys')").fetchone()[0]!=2:
    sys.exit("Migration incomplete")
if con.execute("pragma quick_check").fetchone()[0]!="ok": sys.exit("SQLite health check failed")
print("Employee vault ready, schema and administrator OK. OpenAI Admin Key feature off.")
PY
