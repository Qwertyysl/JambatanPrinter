#!/bin/bash
# Moves devices between networks while they run, using network namespaces.
# Needs root, iproute2 and bc. Usage: run.sh lan|relay|public|slow <node example> [iroh-relay]
#
#   lan    host and client on one switch, no internet at all
#   relay  host and client on separate networks that cannot reach each other;
#          only the relay is reachable from both. Then the host moves next to
#          the client, and away again.
#   public like relay, but through the real internet and iroh's public relays,
#          with UDP blocked. Needs iptables and shows how fast that is.
#   slow   a long document on the line LINE="<Mbit/s> <ms one way> <% lost>",
#          which has to be on paper WITHIN so many seconds
set -u
MODE=$1 NODE=$(realpath "$2") RELAY=${3:-}
T=$(mktemp -d) R=jr-$MODE H=jh-$MODE C=jc-$MODE FAIL=0
cleanup() { kill $(jobs -p) 2>/dev/null; [ $MODE = public ] && { iptables -t nat -D POSTROUTING -s 10.9.0.2 -j MASQUERADE; iptables -D FORWARD -s 10.9.0.2 -j ACCEPT; iptables -D FORWARD -d 10.9.0.2 -j ACCEPT; rm -rf /etc/netns/$H /etc/netns/$C; } 2>/dev/null; for n in $R $H $C; do ip netns del $n 2>/dev/null; done; [ -n "${KEEP:-}" ] && cp "$T"/*.err "$T"/*.out "$KEEP"; rm -rf "$T"; }
trap cleanup EXIT; trap "exit 143" TERM INT
t0=$(date +%s.%N)
log() { printf '%5.1f  %s\n' "$(echo "$(date +%s.%N)-$t0" | bc)" "$*"; }

ip netns add $R; ip -n $R link set lo up
# A bridge without an own address takes one from its ports, and another one
# when that port leaves. Routers do not do that.
for b in a b; do ip -n $R link add br$b address 02:00:00:00:00:0$b type bridge; ip -n $R link set br$b up; done
for n in $H $C; do
    ip netns add $n; ip -n $n link set lo up
    ip -n $n link add eth0 type veth peer name p$n netns $R
    ip -n $R link set p$n up; ip -n $n link set eth0 up
done
ip netns exec $R sysctl -qw net.ipv4.ip_forward=0
ip -n $R addr add 10.1.0.1/24 dev bra; ip -n $R addr add 10.2.0.1/24 dev brb
ip -n $R addr add 10.3.0.1/32 dev lo
plug() { # device bridge address
    ip -n $R link set p$1 master br$2
    ip -n $1 addr flush dev eth0; ip -n $1 addr add $3/24 dev eth0; ip -n $1 route add default via ${3%.*}.1 2>/dev/null; }

python3 - "$T/a.pdf" <<'P'
import sys
o=[b"<< /Type /Catalog /Pages 2 0 R >>",b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R >>",b"<< /Length 20 >>\nstream\n72 698 72 72 re f    \nendstream"]
d=b"%PDF-1.4\n";at=[]
for i,x in enumerate(o,1): at.append(len(d)); d+=b"%d 0 obj\n%s\nendobj\n"%(i,x)
x=len(d);d+=b"xref\n0 5\n0000000000 65535 f \n"+b"".join(b"%010d 00000 n \n"%a for a in at)+b"trailer << /Size 5 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n"%x
open(sys.argv[1],"wb").write(d)
P

start() { # namespace name role
    mkfifo "$T/$2.in"
    ip netns exec $1 env RUST_LOG=${LOG:-jambatan_node=info} ${ENV:-A=} "$NODE" "$T/$2" $2 $3 < "$T/$2.in" > "$T/$2.out" 2> "$T/$2.err" & }
ask() { # name method [json]: prints the answer
    local n=$(grep -c '^[=!] ' "$T/$1.out")
    echo "$2 ${3:-null}" >&$([ $1 = host ] && echo 8 || echo 9)
    for _ in $(seq 200); do
        [ "$(grep -c '^[=!] ' "$T/$1.out")" -gt "$n" ] && break; sleep 0.05
    done
    grep '^[=!] ' "$T/$1.out" | tail -1 | cut -c3-; }
link() { grep -E '^[0-9]' "$T/client.out" | tail -1; }
# Prints a page and waits until it is on paper. The time includes everything
# the devices need to find each other again.
page() { # what happened, limit in seconds, expected path
    local s=$(date +%s.%N) id; N=$((N+1))
    id=$(ask client client.print "{\"host_id\":\"$ID\",\"printer_id\":\"$P\",\"path\":\"${DOC:-$T/a.pdf}\",\"doc_name\":\"$N\"}" | grep -o '"id":"[0-9a-f]*"' | cut -d'"' -f4)
    until grep -qs "\"document\": *\"$N\"" "$T"/host/paper/*/job.json; do
        if [ "$(echo "$(date +%s.%N)-$s > $2" | bc)" = 1 ]; then log "FAIL $1: nothing printed in $2 s; $(link)"; FAIL=1; return; fi
        sleep 0.05
    done
    local took=$(echo "$(date +%s.%N)-$s" | bc)
    # The connection may improve shortly after.
    for _ in $(seq 150); do link | grep -q "Online/$3" && break; sleep 0.1; done
    if link | grep -q "Online/$3"; then log "ok   $1: printed after $(printf %.1f $took) s, $(link | cut -d' ' -f2)"
    else log "FAIL $1: expected path $3 but $(link)"; FAIL=1; fi; }
# The same page and some data that does not shrink, in $T/<megabytes>.pdf
long() {
    python3 - "$T/a.pdf" "$T/$1.pdf" $1 <<'P'
import os, sys
d = open(sys.argv[1], "rb").read()
n = int(sys.argv[3]) << 20
open(sys.argv[2], "wb").write(d.replace(b"%PDF-1.4\n", b"%%PDF-1.4\n9 0 obj\n<< /Length %d >>\nstream\n" % n + os.urandom(n) + b"\nendstream\nendobj\n", 1))
P
}
N=0 ENV=
if [ $MODE = relay ]; then
    plug $H a 10.1.0.2; plug $C b 10.2.0.2
    printf 'enable_metrics = false\nhttp_bind_addr = "0.0.0.0:3340"\n' > "$T/relay.toml"
    ip netns exec $R "$RELAY" --dev --config-path "$T/relay.toml" > "$T/relay.out" 2>&1 &
    sleep 1; kill -0 $! || { cat "$T/relay.out"; exit 1; }; ENV="JAMBATAN_RELAY=http://10.3.0.1:3340"
elif [ $MODE = public ]; then
    plug $H a 10.1.0.2; plug $C b 10.2.0.2; ENV="JAMBATAN_RELAY=public"
    ip link add jup type veth peer name out0 netns $R
    ip addr add 10.9.0.1/30 dev jup; ip link set jup up; ip -n $R addr add 10.9.0.2/30 dev out0; ip -n $R link set out0 up
    ip -n $R route add default via 10.9.0.1; ip netns exec $R sysctl -qw net.ipv4.ip_forward=1; sysctl -qw net.ipv4.ip_forward=1
    iptables -t nat -A POSTROUTING -s 10.9.0.2 -j MASQUERADE
    iptables -I FORWARD -s 10.9.0.2 -j ACCEPT; iptables -I FORWARD -d 10.9.0.2 -j ACCEPT
    ip netns exec $R iptables -t nat -A POSTROUTING -o out0 -j MASQUERADE
    ip netns exec $R iptables -A FORWARD -i bra -o brb -j DROP; ip netns exec $R iptables -A FORWARD -i brb -o bra -j DROP
    ip netns exec $R iptables -A FORWARD -p udp ! --dport 53 -o out0 -j DROP
    for n in $H $C; do mkdir -p /etc/netns/$n; echo "nameserver 8.8.8.8" > /etc/netns/$n/resolv.conf
        ip netns exec $n curl -sS --max-time 20 -o /dev/null https://euc1-1.relay.n0.iroh.link/ping || { log "no internet for $n"; exit 1; }; done
elif [ $MODE = slow ]; then
    touch "$T/wire.out"; python3 "$(dirname "$0")/wire.py" $H $C $LINE > "$T/wire.out" & until grep -q ready "$T/wire.out"; do kill -0 $! || exit 1; sleep 0.1; done
else plug $H a 10.1.0.2; plug $C a 10.1.0.3; fi
start $H host host; exec 8> "$T/host.in"
start $C client client; exec 9> "$T/client.in"
for _ in $(seq 100); do S=$(ask host status); echo "$S" | grep -q "$([ -z "$ENV" ] && echo '"addrs":\["' || echo '"relay":"http')" && break; sleep 0.2; done
ID=$(echo "$S" | grep -o '"id":"[0-9a-f]*"' | head -1 | cut -d'"' -f4)
P=$(ask host host.printers | grep -o '"id":"[0-9a-f]\{32\}"' | head -1 | cut -d'"' -f4)
L=$(ask host host.pair_begin | grep -o 'jambatan://[^"]*')
ask client client.pair "{\"target\":\"$L\"}" > /dev/null
for _ in $(seq 200); do link | grep -q Online && break; sleep 0.1; done
log "paired: $(link)"

if [ $MODE = lan ]; then
    page "first page" 10 local
    plug $H a 10.1.0.77; page "host got another address" 15 local
    plug $H a 192.168.50.5; plug $C a 192.168.50.9; page "both behind a new router" 20 local
    ip -n $H link set eth0 down; sleep 12; ip -n $H link set eth0 up; plug $H a 172.16.4.4; plug $C a 172.16.4.5
    page "host was unplugged for 12 s and came back elsewhere" 40 local
    ip -n $C link set eth0 down; sleep 1; log "client offline, printing anyway"
    ( sleep 8; ip -n $C link set eth0 up; plug $C a 172.16.4.6 ) & page "client was offline when it printed" 50 local
    # A line of 20 Mbit/s: 8 MB need more than three seconds.
    long 8; ip netns exec $C tc qdisc add dev eth0 root tbf rate 20mbit burst 32k latency 50ms || FAIL=1
    ( sleep 1.5; plug $H a 172.16.4.40 ) & DOC="$T/8.pdf" page "host got another address in the middle of 8 MB" 30 local
    ( sleep 1.5; plug $C a 172.16.4.60 ) & DOC="$T/8.pdf" page "client got another address in the middle of 8 MB" 30 local
    ( sleep 1.5; ip netns exec $C tc qdisc change dev eth0 root tbf rate 4mbit burst 32k latency 50ms ) & DOC="$T/8.pdf" page "the line became five times slower in the middle of 8 MB" 40 local
elif [ $MODE = slow ]; then
    long 4; DOC="$T/4.pdf" page "4 MB on $LINE" ${WITHIN:-60} local
elif [ $MODE = public ]; then
    page "one small page over a public relay" 60 relay
    for mb in 1 5; do
        long $mb
        DOC="$T/$mb.pdf" page "$mb MB over a public relay" 400 relay
    done
else
    page "separate networks, relay only" 15 relay
    plug $H b 10.2.0.9; page "host moved next to the client" 20 local
    plug $H a 10.1.0.44; page "host moved to another network" 25 relay
    plug $C a 10.1.0.45; page "client followed" 25 local
    long 8; ip netns exec $C tc qdisc add dev eth0 root tbf rate 20mbit burst 32k latency 50ms || FAIL=1
    ( sleep 1.5; plug $H b 10.2.0.77 ) & DOC="$T/8.pdf" page "host moved to another network in the middle of 8 MB" 40 relay
    ( sleep 1.5; plug $C b 10.2.0.78 ) & DOC="$T/8.pdf" page "client followed in the middle of 8 MB" 40 local
fi
D=$(cat "$T"/host/paper/*/job.json | grep -o '"document": *"[0-9]*"' | sort | uniq -d)
[ -z "$D" ] && [ $FAIL = 0 ] && log "ok   every page came out once" || { [ -n "$D" ] && log "FAIL printed twice: $D"; FAIL=1; }
if [ $FAIL = 1 ]; then tail -20 "$T/client.out" | cut -c1-300; for f in client host; do echo "--- $f"; tail -n 15 "$T/$f.err" | cut -c1-250; done; fi
exit $FAIL
