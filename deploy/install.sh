#!/usr/bin/env bash
# GPT-API standalone service for systemd. Never changes Nginx or firewall rules.
set +x
set -Eeuo pipefail
umask 077
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
export LC_ALL=C

here=$(cd -P -- "$(dirname -- "$0")" && pwd -P)
app=/opt/gpt-api
conf=/etc/gpt-api
data=/var/lib/gpt-api
backups=/var/backups/gpt-api
unit=/etc/systemd/system/gpt-api.service
name=gpt-api.service

die() { echo "GPT-API: $*" >&2; exit 1; }
usage() {
    cat <<'USAGE'
First install: sudo ./install.sh https://chat.example.com [9151]
Validate only: ./install.sh --check https://192.0.2.10:8443 [9151]
Maintenance:   sudo ./install.sh --update
               sudo ./install.sh --backup
               sudo ./install.sh --rollback SNAPSHOT_NAME
USAGE
}

validate_origin() {
    local address=$1 local_port=$2 host external label octet
    [[ $local_port =~ ^[1-9][0-9]{3,4}$ ]] && (( local_port >= 1024 && local_port <= 65535 )) ||
        die "Choose a loopback port between 1024 and 65535."
    [[ $address =~ ^https://([a-z0-9.-]+)(:([1-9][0-9]{0,4}))?$ ]] ||
        die "Use a lowercase HTTPS origin without a path, credentials or trailing slash."
    host=${BASH_REMATCH[1]}
    external=${BASH_REMATCH[3]:-443}
    [[ $address != *:443 ]] && (( external <= 65535 && external != local_port )) ||
        die "Omit :443 and choose different external and loopback ports."
    if [[ $host =~ ^[0-9.]+$ ]]; then
        [[ $host =~ ^[0-9]+(\.[0-9]+){3}$ && $host != 127.* && $host != 0.* && $external != 443 ]] ||
            die "Use a non-loopback IPv4 address with a dedicated HTTPS port."
        IFS=. read -ra octets <<< "$host"
        for octet in "${octets[@]}"; do
            [[ $octet =~ ^(0|[1-9][0-9]{0,2})$ ]] && (( octet < 256 )) || die "Invalid IPv4 address."
        done
    else
        [[ $host == *.* && $host != *. && $host != *..* && ${#host} -le 253 ]] ||
            die "Use a fully qualified domain name."
        IFS=. read -ra labels <<< "$host"
        for label in "${labels[@]}"; do
            [[ $label =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "Invalid domain label."
        done
    fi
}

check_package() {
    for file in gpt-api-server gpt-api.service; do
        [[ -f "$here/$file" && ! -L "$here/$file" && -s "$here/$file" ]] || die "Missing $file."
    done
    [[ $(od -An -tx1 -N6 "$here/gpt-api-server" | tr -d ' \n') == 7f454c460201 ]] ||
        die "Not a Linux ELF64 binary."
    [[ $(od -An -tx1 -j18 -N2 "$here/gpt-api-server" | tr -d ' \n') == 3e00 ]] ||
        die "Not an x86_64 binary."
}

health() {
    local i
    for i in {1..20}; do
        if systemctl is-active --quiet "$name" &&
            curl --noproxy '*' -fs --max-time 3 -H "Host: ${origin#https://}" \
                -H 'X-Forwarded-Proto: https' "http://127.0.0.1:$port/api/session" |
            grep -q '"instance_id"'; then
            echo "GPT-API is listening at 127.0.0.1:$port."
            return 0
        fi
        sleep 1
    done
    die "Health check failed. Inspect systemctl status $name. Check the snapshot before restoring."
}

load_config() {
    [[ -f $conf/.managed && -f $conf/server.env && -f $conf/secrets.env &&
        -d $data && ! -L $data && -f $app/gpt-api-server && -f $unit ]] ||
        die "Not a managed GPT-API installation."
    origin=$(sed -n 's/^BAILI_ORIGIN=//p' "$conf/server.env")
    port=$(sed -n 's/^BAILI_PORT=//p' "$conf/server.env")
    validate_origin "$origin" "$port"
    [[ $(sed -n 's/^BAILI_DATA_DIR=//p' "$conf/server.env") == "$data" ]] ||
        die "Custom data directory detected. Back up that installation manually."
}

write_config() {
    install -d -o root -g root -m 0700 "$conf" "$backups"
    install -d -o root -g root -m 0755 "$app"
    install -d -o gpt-api -g gpt-api -m 0700 "$data"
    printf 'BAILI_ORIGIN=%s\nBAILI_PORT=%s\nBAILI_DATA_DIR=%s\n' "$origin" "$port" "$data" > "$conf/server.env"
    # Keep the one-time secret out of arguments, terminal output and journal.
    { printf 'GPT_API_SETUP_CODE='; openssl rand -hex 24; } > "$conf/secrets.env"
    grep -Eq '^GPT_API_SETUP_CODE=[0-9a-f]{48}$' "$conf/secrets.env" || die "Cannot generate setup code."
    chmod 0600 "$conf/server.env" "$conf/secrets.env"
    touch "$conf/.managed"
}

install_release() {
    local source_dir=$1
    install -o root -g root -m 0755 "$source_dir/gpt-api-server" "$app/gpt-api-server"
    install -o root -g root -m 0644 "$source_dir/gpt-api.service" "$unit"
    systemctl daemon-reload
}

snapshot() {
    local stamp
    stamp=$(date -u +%Y%m%dT%H%M%SZ)
    saved=$(mktemp -d "$backups/snapshot-$stamp-XXXXXX")
    systemctl stop "$name"
    # No live database copy. Include every WAL/SHM sidecar in the same snapshot.
    if ! cp -a -- "$data" "$saved/data" ||
        ! cp -p -- "$app/gpt-api-server" "$unit" "$conf/server.env" "$saved/" ||
        ! touch "$saved/complete"; then
        if (( active )); then systemctl start "$name"; fi
        die "Snapshot failed; no release files changed. Inspect $saved."
    fi
    echo "Offline snapshot: $saved"
}

case ${1:-} in
    --help|-h) usage; exit 0 ;;
    --check)
        [[ $# == 2 || $# == 3 ]] || die "Specify HTTPS origin and optional backend port."
        validate_origin "$2" "${3:-9151}"
        check_package
        echo "Origin syntax and local package checked. No service or network changes."
        exit 0 ;;
    --backup|--update) [[ $# == 1 ]] || die "No arguments expected." ;;
    --rollback)
        [[ $# == 2 && $2 =~ ^snapshot-[0-9]{8}T[0-9]{6}Z-[a-zA-Z0-9]{6}$ ]] ||
            die "Pass one snapshot name, not a path." ;;
    https://*)
        [[ $# == 1 || $# == 2 ]] || die "Specify HTTPS origin and optional backend port."
        origin=$1
        port=${2:-9151}
        validate_origin "$origin" "$port" ;;
    *) usage; exit 1 ;;
esac

(( EUID == 0 )) || die "Use sudo to manage the service."
[[ $(uname -sm) == 'Linux x86_64' && -d /run/systemd/system ]] || die "Requires Linux x86_64 and systemd."
for cmd in curl openssl systemctl useradd getent flock ss; do
    command -v "$cmd" >/dev/null || die "Missing program: $cmd."
done
exec 9>/run/gpt-api-deploy.lock
flock -n 9 || die "Another deployment is in progress."
for path in "$app" "$unit" "$conf" "$data" "$backups"; do
    [[ ! -L $path ]] || die "Refusing symlink: $path."
done

active=0
if systemctl is-active --quiet "$name"; then active=1; fi
case $1 in
    https://*)
        check_package
        for path in "$app" "$unit" "$conf" "$data" "$backups"; do
            [[ ! -e $path ]] || die "$path exists. Check the old installation before using --update."
        done
        [[ $(systemctl show -p LoadState --value "$name") == not-found ]] || die "Service already exists."
        if getent passwd gpt-api >/dev/null || getent group gpt-api >/dev/null; then
            die "The user or group gpt-api is already in use."
        fi
        listeners=$(ss -H -ltn "sport = :$port")
        [[ -z $listeners ]] || die "Port $port is in use. Choose another loopback port."
        useradd --system --user-group --no-create-home --home-dir "$data" --shell /usr/sbin/nologin gpt-api
        write_config
        install_release "$here"
        systemctl enable --now "$name"
        health
        echo "Finish TLS setup separately for $origin. The one-time code is stored in $conf/secrets.env (root only)."
        ;;
    --backup|--update)
        load_config
        if [[ $1 == --update ]]; then check_package; fi
        snapshot
        if [[ $1 == --update ]]; then install_release "$here"; fi
        if (( active )); then systemctl start "$name"; health; fi
        ;;
    --rollback)
        load_config
        previous=$backups/$2
        [[ ! -L $previous && -d $previous/data && -f $previous/complete &&
            -f $previous/gpt-api-server && -f $previous/gpt-api.service &&
            -f $previous/server.env && $(stat -c '%u:%a' "$previous") == '0:700' ]] ||
            die "Unknown or incomplete snapshot."
        snapshot
        # Leave the old tree intact. Do not merge sidecars from separate versions.
        standby=$(mktemp -d /var/lib/gpt-api-rollback-XXXXXX)
        cp -a -- "$previous/data" "$standby/recovered"
        mv -T -- "$data" "$standby/before"
        mv -T -- "$standby/recovered" "$data"
        install -o root -g root -m 0600 "$previous/server.env" "$conf/server.env"
        install_release "$previous"
        load_config
        echo "Pre-rollback data also retained in $standby/before."
        systemctl start "$name"
        health
        ;;
esac
