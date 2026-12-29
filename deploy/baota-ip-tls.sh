#!/bin/bash
# Optional one-host installer. Run from a trusted root-only copy after installing GPT-API.
# --check makes no configuration changes, ACME requests, or external HTTP requests.
# --apply may prompt for Certbot registration. No package installation or firewall changes.
set +x
set -Eeuo pipefail
umask 077
export LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin:/usr/local/bin:/snap/bin
export PYTHONDONTWRITEBYTECODE=1
cd /

ip=203.0.113.10
origin=https://$ip:8443
web=/www/wwwroot/example-site
apache=/www/server/apache/bin/apachectl
sites=/www/server/panel/vhost/apache
site=$sites/gpt-api-ip-8443.conf
state=/var/lib/gpt-api-acme
validation=$state/validation
alias_dir=/www/wwwroot/example-acme
prod=$state/prod
leaf=$prod/config/live/gpt-api-ip
hook=$state/reload-apache
unit=gpt-api-ip-renew
units=/etc/systemd/system

die() { echo "GPT-API TLS: $*" >&2; exit 1; }
[[ $# == 1 && ( $1 == --check || $1 == --apply ) ]] || die 'Use --check or --apply.'
[[ $EUID == 0 && -d /run/systemd/system ]] || die 'Run as root on the systemd host.'
mode=$1
for tool in curl openssl ss stat grep awk sed cmp sha256sum systemctl flock realpath readlink; do
    command -v "$tool" >/dev/null || die "Missing: $tool"
done

# Never execute a writable helper or publish into an untrusted configuration directory.
trusted() {
    local p perm
    p=$(realpath -e "$1") || die "Missing path: $1"
    while [[ $p != / ]]; do
        perm=$(stat -c %a "$p")
        [[ $(stat -c %u "$p") == 0 ]] && (( (8#$perm & 022) == 0 )) ||
            die "Check root ownership and write permissions: $p"
        p=$(dirname "$p")
    done
}
[[ -x $apache && -d $sites && -d $web && ! -L $sites ]] || die 'Unexpected BaoTa layout.'
trusted "$apache"
trusted "$sites"
trusted "$units"
trusted /var/lib
if [[ -e $state || -L $state ]]; then
    [[ ! -L $state && -d $state && $(stat -c %u:%a "$state") == 0:700 ]] ||
        die "Expected a private root directory: $state"
fi
if [[ $mode == --apply ]]; then
    exec 9>/run/gpt-api-tls.lock
    flock -n 9 || die 'Another TLS install is running.'
fi

vhost() {
    cat <<EOF
# Managed by GPT-API. This listener is reserved for one HTTPS site.
Listen 8443 https
<VirtualHost *:8443>
    ServerName $ip:8443
    SSLEngine On
    SSLCertificateFile "$leaf/fullchain.pem"
    SSLCertificateKeyFile "$leaf/privkey.pem"
    SSLProtocol all -SSLv3 -TLSv1 -TLSv1.1
    Protocols http/1.1
    TraceEnable Off
    ErrorLog /dev/null
    CustomLog /dev/null "%>s"
    ProxyRequests Off
    ProxyPassInherit Off
    ProxyPreserveHost On
    RequestHeader set X-Forwarded-Proto "https"
    RequestHeader unset X-Forwarded-Host
    RequestHeader unset Forwarded
    SetEnv no-gzip 1
    SetEnv no-brotli 1
    SetEnv proxy-sendchunked 1
    <IfModule mod_cache.c>
        CacheDisable "/"
    </IfModule>
    <Location "/">
        Require expr "req('Host') == '$ip:8443'"
        LimitRequestBody 16777216
    </Location>
    ProxyPass "/" "http://127.0.0.1:9151/" connectiontimeout=5 timeout=420
    ProxyPassReverse "/" "http://127.0.0.1:9151/"
</VirtualHost>
EOF
}

reload_hook() {
    cat <<EOF
#!/bin/bash
set -eu
[[ \${RENEWED_LINEAGE:-} == '$leaf' ]] || exit 1
'$apache' -t
'$apache' graceful
EOF
}

renew_service() {
    cat <<EOF
[Unit]
Description=Renew GPT-API IP certificate
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
UMask=0077
ExecStart=$certbot renew --quiet --non-interactive --cert-name gpt-api-ip --config $state/cli.ini --config-dir $prod/config --work-dir $prod/work --logs-dir $prod/logs --no-directory-hooks --deploy-hook $hook
EOF
}

renew_timer() {
    cat <<EOF
[Unit]
Description=Check GPT-API IP certificate every six hours

[Timer]
OnCalendar=*-*-* 00,06,12,18:00:00
RandomizedDelaySec=20min
Persistent=true

[Install]
WantedBy=timers.target
EOF
}
blank_ini() { echo '# Isolated Certbot configuration for GPT-API.'; }

# Refuse any unmanaged file. Even an existing symlink to the right contents is rejected.
review() {
    local path=$1 writer=$2
    if [[ -e $path || -L $path ]]; then
        [[ -f $path && ! -L $path ]] || die "Unexpected entry: $path"
        trusted "$path"
        cmp -s "$path" <("$writer") || die "Will not replace $path"
    fi
}

get() { curl -q --noproxy '*' --max-time 8 -fsS "$@"; }
old_page() { get -H "Host: $ip" http://127.0.0.1/ | sha256sum; }
backend_id() {
    local json
    json=$(get -H "Host: $ip:8443" -H 'X-Forwarded-Proto: https' http://127.0.0.1:9151/api/session) ||
        return 1
    grep -Eq '"(initialized|setup_code_required)":true' <<<"$json" || return 1
    sed -n 's/.*"instance_id":"\([a-fA-F0-9-]\+\)".*/\1/p' <<<"$json"
}
online() {
    get --connect-to "$ip:8443:127.0.0.1:8443" "$origin/api/session" |
        grep -Fq "\"instance_id\":\"$instance\""
}
valid_cert() {
    [[ -s $leaf/privkey.pem && -s $leaf/fullchain.pem && -s $leaf/cert.pem && -s $leaf/chain.pem ]] &&
        openssl verify -purpose sslserver -verify_ip "$ip" -untrusted "$leaf/chain.pem" "$leaf/cert.pem" >/dev/null 2>&1 &&
        openssl x509 -in "$leaf/fullchain.pem" -checkend 0 -noout >/dev/null 2>&1
}

# Read the original vhost and its active Include subtree. Apache's DUMP_INCLUDES
# indents nested files. Do not apply an unrelated site's Alias to this IP.
select_webroot() {
    local kind
    local -a files
    mapfile -t files < <(awk -v site="$old_site" '
        match($0,/^[[:space:]]*\([^)]*\)[[:space:]]+\//) {
            path=substr($0,RLENGTH)
            depth=index($0,"(")
            if (depth <= level) level=0
            if (path==site) level=depth
            if (level) print path
        }' <<<"$includes")
    [[ ${files[0]:-} == "$old_site" ]] || die 'Cannot inspect HTTP validation mapping.'
    kind=$(awk -v target="$alias_dir" '
        /^[[:space:]]*#/ {next}
        { directive=tolower($1) }
        directive ~ /^(alias|scriptalias|aliasmatch|scriptaliasmatch|redirect|redirectmatch|proxypass|proxypassmatch)$/ {
            if (NF < 3) exit 1
            gsub(/["\047]/,"",$2)
            gsub(/["\047]/,"",$3)
            if (directive=="alias" && $2=="/.well-known/" && $3==target"/" && NF==3) {
                if (++aliases > 1) exit 1
            } else if ($2=="/" || $0 ~ /well-known/ || directive ~ /match$/) exit 1
        }
        END {print aliases ? "alias" : "direct"}' "${files[@]}") ||
        die 'Unexpected or ambiguous ACME mapping in the HTTP site.'
    if [[ $kind == alias ]]; then
        webroot=$validation
        challenge_dir=$alias_dir
    else
        webroot=$web
        challenge_dir=$web/.well-known
    fi
    echo "HTTP-01 webroot: $webroot"
}

# Only the private bridge may be a link. Reject dangling links, linked parent
# directories, alternate Alias targets and redirections of acme-challenge itself.
check_webroot() {
    local dir link=$validation/.well-known
    [[ -d $web && $(realpath -e "$web") == "$web" ]] || die 'Unexpected DocumentRoot path.'
    if [[ $webroot == "$validation" ]]; then
        [[ -d $alias_dir ]] || die "Missing Alias directory: $alias_dir"
        if [[ -e $validation || -L $validation ]]; then
            [[ ! -L $validation && -d $validation && $(stat -c %u:%a "$validation") == 0:700 ]] ||
                die "Expected a private root directory: $validation"
        fi
        if [[ -e $link || -L $link ]]; then
            [[ -L $link && $(stat -c %u "$link") == 0 && $(readlink "$link") == "$alias_dir" &&
                $(realpath -e "$link") == "$alias_dir" ]] || die 'Unexpected validation link.'
        fi
    fi
    for dir in "$challenge_dir" "$challenge_dir/acme-challenge"; do
        if [[ -e $dir || -L $dir ]]; then
            [[ ! -L $dir && -d $dir && $(realpath -e "$dir") == "$dir" ]] ||
                die "Unexpected challenge directory: $dir"
        fi
    done
}

# Confirm the running server, the active include pattern, and the existing HTTP site.
"$apache" -t
mapping=$("$apache" -S 2>&1) || die 'Cannot inspect Apache virtual hosts.'
includes=$("$apache" -t -D DUMP_INCLUDES 2>&1) || die 'Cannot inspect Apache includes.'
modules=$("$apache" -M 2>&1) || die 'Cannot inspect Apache modules.'
for mod in ssl proxy proxy_http headers env authz_core log_config; do
    grep -Eq "^[[:space:]]*${mod}_module[[:space:]]" <<<"$modules" || die "Missing Apache module: $mod"
done
glob=0
old_site=
while IFS= read -r file; do
    [[ -f $file ]] || continue
    if awk -v dir="$sites" '
        tolower($1) ~ /^include(optional)?$/ {
            gsub(/"/,"",$2)
            if ($2==dir"/*.conf" || $2==dir"/*") ok=1
        } END {exit !ok}' "$file"; then glob=1; fi
    if [[ $file == "$sites/"*.conf ]] &&
        grep -Fq "($file:" <<<"$mapping" &&
        grep -Eiq '^[[:space:]]*<VirtualHost[[:space:]]+[^>]*:80([[:space:]]|>)' "$file" &&
        grep -Eiq '^[[:space:]]*DocumentRoot[[:space:]]+"?/www/wwwroot/example-site/?"?([[:space:]]|$)' "$file"; then
        [[ -z $old_site || $old_site == "$file" ]] || die 'Multiple HTTP sites use this DocumentRoot.'
        old_site=$file
    fi
done < <(sed -nE 's@^[[:space:]]*\([^)]*\)[[:space:]]+(/.*)$@\1@p' <<<"$includes")
[[ $glob == 1 && -n $old_site ]] || die 'Cannot verify active Apache *.conf includes and the original :80 webroot.'
select_webroot
check_webroot
before=$(old_page) || die 'The original HTTP page is unavailable.'
systemctl is-active --quiet gpt-api.service || die 'Install and start gpt-api.service first.'
grep -Fxq "BAILI_ORIGIN=$origin" /etc/gpt-api/server.env &&
    grep -Fxq 'BAILI_PORT=9151' /etc/gpt-api/server.env || die 'Gateway origin or port mismatch.'
instance=$(backend_id) && [[ -n $instance ]] || die 'Gateway or administrator setup protection unavailable.'
review "$site" vhost
occupied=$(ss -H -ltn 'sport = :8443')
if [[ -f $site ]]; then
    grep -Fq "($site:" <<<"$mapping" && [[ -n $occupied ]] || die 'Existing managed site is not active.'
else
    [[ -z $occupied && $mapping != *:8443* ]] || die 'Port 8443 is already allocated.'
fi
echo 'Apache includes, HTTP site, gateway and port checked.'

certbot=
for bin in /opt/certbot/bin/certbot /snap/bin/certbot /usr/local/bin/certbot /usr/bin/certbot; do
    [[ -x $bin ]] || continue
    trusted "$bin"
    version=$("$bin" --version 2>&1) || continue
    if [[ $version =~ certbot[[:space:]]+([0-9]+)\.([0-9]+) ]] &&
        (( BASH_REMATCH[1] > 5 || (BASH_REMATCH[1] == 5 && BASH_REMATCH[2] >= 4) )); then
        certbot=$bin
        break
    fi
done
[[ -n $certbot ]] || die 'Certbot 5.4+ required for IP webroot support. Nothing installed.'
review "$state/cli.ini" blank_ini
review "$hook" reload_hook
review "$units/$unit.service" renew_service
review "$units/$unit.timer" renew_timer
for ext in timer service; do
    if [[ ! -f $units/$unit.$ext ]]; then
        [[ $(systemctl show -p LoadState --value "$unit.$ext") == not-found ]] ||
            die "Unit already allocated: $unit.$ext"
    fi
done
if valid_cert; then
    [[ -f $prod/config/renewal/gpt-api-ip.conf ]] || die 'Valid certificate lacks renewal configuration.'
    echo 'Existing managed IP certificate is valid.'
else
    echo 'A certificate is required. Issuance depends on public HTTP-01 reachability.'
fi
if [[ $mode == --check ]]; then
    if [[ -f $site ]]; then online || die 'Existing HTTPS site failed local verification.'; fi
    echo 'Read-only checks passed. No ACME request or configuration change.'
    exit 0
fi

# Publish with hard links, never overwrite. Retain the temporary names until commit
# so rollback can verify inode identity and leave unrelated files alone.
temps=()
targets=()
attempted_reload=0
timer_changed=0
cleanup() {
    local rc=$? i
    trap - EXIT INT TERM HUP
    set +e
    if (( rc != 0 )); then
        if (( timer_changed )); then systemctl disable --now "$unit.timer"; fi
        for i in "${!temps[@]}"; do
            if [[ ${temps[i]} -ef ${targets[i]} && ! -L ${targets[i]} ]]; then
                rm -f -- "${targets[i]}"
            fi
        done
        if (( attempted_reload )); then
            "$apache" -t && "$apache" graceful || echo 'URGENT: inspect Apache rollback.' >&2
        fi
        systemctl daemon-reload
        [[ $(old_page) == "$before" ]] || echo 'URGENT: verify the original HTTP site.' >&2
        echo 'Setup failed. Check Apache and the timer. Private ACME state retained.' >&2
    fi
    for i in "${temps[@]}"; do rm -f -- "$i"; done
    exit "$rc"
}
publish() {
    local path=$1 writer=$2 perm=$3 tmp
    review "$path" "$writer"
    [[ ! -f $path ]] || return 0
    tmp=$(mktemp "$(dirname "$path")/.gpt-api-XXXXXXXX")
    temps+=("$tmp")
    targets+=("$path")
    "$writer" > "$tmp"
    chmod "$perm" "$tmp"
    ln -T -- "$tmp" "$path"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
[[ -d $state ]] || mkdir -m 0700 "$state"
if [[ $webroot == "$validation" ]]; then
    [[ -d $validation ]] || mkdir -m 0700 "$validation"
    [[ -L $validation/.well-known ]] || ln -sT -- "$alias_dir" "$validation/.well-known"
fi
check_webroot
publish "$state/cli.ini" blank_ini 0600
cert() {
    local dir=$1
    shift
    "$certbot" "$@" --config "$state/cli.ini" --config-dir "$dir/config" \
        --work-dir "$dir/work" --logs-dir "$dir/logs" --no-directory-hooks
}
issued=0
if ! valid_cert; then
    args=(certonly --preferred-profile shortlived --webroot --webroot-path "$webroot" --ip-address "$ip" --cert-name gpt-api-ip)
    for dir in "$state/staging" "$prod"; do
        [[ ! -L $dir ]] || die 'Unexpected symlink in ACME directory.'
        [[ -d $dir ]] || mkdir -m 0700 "$dir"
    done
    cert "$state/staging" "${args[@]}" --staging
    check_webroot
    cert "$prod" "${args[@]}"
    valid_cert || die 'The new certificate failed IP, trust or expiry checks.'
    issued=1
fi
[[ -s $prod/config/renewal/gpt-api-ip.conf ]] || die 'Missing Certbot renewal profile.'
publish "$hook" reload_hook 0700
publish "$units/$unit.service" renew_service 0644
publish "$units/$unit.timer" renew_timer 0644
added_site=0
if [[ ! -f $site ]]; then
    occupied=$(ss -H -ltn 'sport = :8443')
    [[ -z $occupied ]] || die 'Port 8443 became busy.'
    publish "$site" vhost 0644
    added_site=1
fi
if (( added_site || issued )); then
    "$apache" -t
    after=$("$apache" -S 2>&1)
    grep -Fq "($site:" <<<"$after" && grep -Fq "($old_site:" <<<"$after" ||
        die 'New or prior virtual host is missing.'
    attempted_reload=$added_site
    "$apache" graceful
fi
for i in {1..10}; do
    if online 2>/dev/null; then break; fi
    sleep 1
done
online || die 'Local HTTPS certificate or gateway verification failed.'
[[ $(old_page) == "$before" ]] || die 'Original HTTP response changed.'
systemctl daemon-reload
if ! systemctl is-enabled --quiet "$unit.timer"; then
    timer_changed=1
    systemctl enable --now "$unit.timer"
else
    systemctl start "$unit.timer"
fi
systemctl is-active --quiet "$unit.timer" && systemctl is-enabled --quiet "$unit.timer" ||
    die 'Renewal timer is unavailable.'
echo "Verified locally: $origin and original HTTP site. Renewal timer enabled. Firewall unchanged."
