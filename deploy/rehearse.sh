#!/usr/bin/env bash
# Runs an image as the server does, behind Caddy with auth.caddy, and looks at it from inside and
# outside the trusted networks, on its own address and on a website's. For CI, whose machine is
# thrown away afterwards: it takes the server's own folders under /srv.
# usage: deploy/rehearse.sh <image>
set -euo pipefail
cd "$(dirname "$0")"

caddy=caddy:2.11.9-alpine
site=auth.nymphilia.com

say() { printf '\n%s\n' "$*"; }
fail() {
  say "FAILED: $*"
  docker logs --tail 40 auth || true
  docker logs --tail 40 caddy 2>&1 | cut -c1-400 || true
  exit 1
}

say 'The same files in the same places'
sudo install -d -o 1000 -g 1000 -m 700 /srv/auth/data
sudo install -d /srv/proxy/conf
sudo cp compose.yml /srv/auth/
sudo cp auth.caddy /srv/proxy/conf/
sudo cp auth-networks.example.caddy /srv/proxy/conf/auth-networks.caddy
openssl rand -hex 32 | tr -d '\n' | sudo tee /srv/proxy/conf/auth-network.key > /dev/null
sudo chown 1000:1000 /srv/proxy/conf/auth-network.key
sudo chmod 400 /srv/proxy/conf/auth-network.key
sudo tee /srv/proxy/conf/Caddyfile > /dev/null << 'EOF'
{
	local_certs
}
import auth.caddy

# A website with a server of its own, which is told who reads.
blog.nymphilia.com {
	handle /api/* {
		@auth path /api/auth/* /api/me /api/private/*
		handle @auth {
			import auth_service
		}
		handle {
			import auth_reader
			reverse_proxy localhost:8080
		}
	}
	respond "A page"
}
http://:8080 {
	respond "{http.request.method} {http.request.header.X-Reader-Name} {http.request.header.X-Reader-Groups} {http.request.body}"
}
EOF
# What the website shows only to some comes with each of its releases.
documents=/srv/site/private/a-release
sudo mkdir -p "$documents/documents"
sudo tee "$documents/manifest.json" > /dev/null << 'EOF'
{
  "version": 1,
  "levels": ["friends", "family"],
  "pages": [
    {
      "path": "/blog/a-secret/",
      "title": "A secret",
      "date": "2026-12-25",
      "level": "friends",
      "document": "documents/0123456789abcdef.json"
    }
  ],
  "files": {}
}
EOF
echo '{"html":"For friends"}' | sudo tee "$documents/documents/0123456789abcdef.json" > /dev/null
sudo ln -s a-release /srv/site/private/current
sudo chown -hR 1000:1000 /srv/site/private
sudo chmod -R go= /srv/site/private

say 'The service'
# The example counts addresses from the first network as nyc's, and those from the second are
# anyone's.
docker network create --subnet 172.18.0.0/16 proxy
docker network create --subnet 203.0.113.0/24 outside
docker tag "$1" nymphilia/auth:live
docker compose -f /srv/auth/compose.yml up -d
health() { docker inspect -f '{{.State.Health.Status}}' auth; }
for _ in $(seq 60); do [ "$(health)" = healthy ] && break; sleep 1; done
[ "$(health)" = healthy ] || fail 'it is not healthy'
docker exec auth auth bootstrap --name Alicia
docker exec auth auth network Alicia
docker exec auth auth people

say 'Caddy'
docker run -d --name caddy --network proxy -v /srv/proxy/conf:/etc/caddy:ro "$caddy"
docker network connect outside caddy
at() { docker inspect -f "{{.NetworkSettings.Networks.$1.IPAddress}}" caddy; }

# ask <network> <path> [curl options …]: the status.
ask() {
  local from=$1 path=$2
  shift 2
  rm -f /tmp/page
  curl -sk --max-time 10 --retry 20 --retry-delay 1 --retry-all-errors \
    --resolve "$site:443:$(at "$from")" -o /tmp/page -D /tmp/headers -w '%{http_code}' "$@" \
    "https://$site$path"
}
# visit …: also where it leads, or whom it knows.
visit() {
  ask "$@"
  sed -n 's/^location: \(.*\)\r$/ \1/Ip' /tmp/headers | tr -d '\n'
  if grep -qs 'Alicia' /tmp/page; then printf ' Alicia'; fi
}
# hear …: also what is said.
hear() {
  ask "$@"
  printf ' '
  cat /tmp/page
}
browser=(-H 'Sec-Fetch-Mode: navigate' -H 'Sec-Fetch-Dest: document')
expect() {
  [ "$2" = "$3" ] || fail "$1: expected “$2”, but it was “$3”"
  echo "  $1: $3"
}
login='303 /login?next=%2Faccount'

say 'From a trusted network'
expect 'a browser' '200 Alicia' "$(visit proxy /account "${browser[@]}")"
expect 'a program' "$login" "$(visit proxy /account)"
expect 'the admin pages' '303 /login?next=%2Fadmin' "$(visit proxy /admin "${browser[@]}")"

say 'From anywhere else'
expect 'a browser' "$login" "$(visit outside /account "${browser[@]}")"
expect 'one that claims to come from nyc' "$login" "$(visit outside /account "${browser[@]}" \
  -H 'X-Trusted-Network: nyc' -H 'X-Forwarded-For: 10.77.0.2' -H 'X-Proxy-Key: a guess')"
grep -qi '^strict-transport-security: max-age=31556952' /tmp/headers || fail 'no HSTS'
if grep -qi '^server:' /tmp/headers; then fail 'it says what it runs on'; fi

say 'On a website'
site=blog.nymphilia.com
script=(-H 'Sec-Fetch-Site: same-origin' -H 'Sec-Fetch-Mode: cors')
secret='/api/private/document?path=/blog/a-secret/'
claims=(-H 'X-Trusted-Network: nyc' -H 'X-Reader-Id: 1' -H 'X-Reader-Name: Alicia'
  -H 'X-Reader-Groups: admin')
expect 'a page' '200 A page' "$(hear outside /)"
expect 'a secret, from a trusted network' '200 {"html":"For friends"}' \
  "$(hear proxy "$secret" "${script[@]}")"
expect 'from anywhere else' 401 "$(ask outside "$secret" "${script[@]}")"
expect 'to one that claims to come from nyc' 401 "$(ask outside "$secret" "${script[@]}" \
  "${claims[@]}")"
to_sign_in=$(ask outside '/api/auth/login?next=/blog/a-secret/' "${browser[@]}")
leads=$(sed -n 's/^location: \([^?]*\).*/ \1/Ip' /tmp/headers | tr -d '\r\n')
expect 'to sign in' '303 https://auth.nymphilia.com/auth' "$to_sign_in$leads"
expect 'its server hears who reads' '200 POST Alicia admin words' \
  "$(hear proxy /api/words "${script[@]}" -d words)"
expect 'and of no one else' '200 POST   words' \
  "$(hear outside /api/words "${script[@]}" "${claims[@]}" -d words)"
site=auth.nymphilia.com

say 'Past Caddy'
inside=$(docker inspect -f '{{.NetworkSettings.Networks.proxy.IPAddress}}' auth)
expect 'one that claims to be Caddy' "$login" "$(curl -s -o /dev/null --max-time 10 \
  -w '%{http_code} %header{location}' "${browser[@]}" -H "Host: $site" -H 'X-Proxy-Key: a guess' \
  -H 'X-Trusted-Network: nyc' "http://$inside:3000/account")"

say 'It stops when it is told to'
docker stop -t 8 auth > /dev/null
expect 'its last word' 0 "$(docker inspect -f '{{.State.ExitCode}}' auth)"
