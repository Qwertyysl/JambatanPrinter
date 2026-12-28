#!/usr/bin/env python3
"""Two servers and one client on two networks, a cable and Wi-Fi, without
internet. Needs root and iproute2. Usage: two.py <node example> [case]

  same    all on one network
  both    the client is on both networks from the start
  late    the client joins the Wi-Fi while it runs, and leaves it again
  server  the client is on Wi-Fi only; one server is on both networks
  apart   the client is on the cable only, with a router between the two:
          the server on Wi-Fi is not found, but a link to it works
"""
import json, os, subprocess, sys, tempfile, threading, time

CASES = ["same", "both", "late", "server", "apart"]
NODE = os.path.realpath(sys.argv[1])
if len(sys.argv) < 3:
    runs = [subprocess.Popen([sys.executable, __file__, NODE, c]) for c in CASES]
    sys.exit(max([r.wait() for r in runs]))
CASE = sys.argv[2]
DIR = tempfile.TemporaryDirectory()
ROUTER, OFFICE, SHOP, CLIENT = names = [f"j{CASE}-{x}" for x in "rosc"]
devices, failed = [], []


def sh(*lines):
    for l in lines:
        subprocess.run(l.split(), check=True)


def check(what, ok, more=""):
    print(f"{'ok  ' if ok else 'FAIL'} {CASE}: {what} {more}", flush=True)
    if not ok:
        failed.append(what)


class Device:
    def __init__(self, ns, name, role):
        self.err = f"{DIR.name}/{name}.err"
        self.run = subprocess.Popen(
            ["ip", "netns", "exec", ns, "env", "RUST_LOG=jambatan_node=info", "NO_COLOR=1", NODE, f"{DIR.name}/{name}", name, role],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=open(self.err, "w"), text=True)
        self.name, self.answers = name, []
        threading.Thread(target=self.read, daemon=True).start()
        devices.append(self)

    def read(self):
        for l in self.run.stdout:
            if l[:2] in ("= ", "! "):
                self.answers.append(l)

    def ask(self, method, p=None):
        n = len(self.answers)
        self.run.stdin.write(f"{method} {json.dumps(p)}\n")
        self.run.stdin.flush()
        until(20, lambda: len(self.answers) > n)
        a = self.answers[-1]
        if a[0] == "!":
            raise RuntimeError(f"{method}: {a[2:]}")
        return json.loads(a[2:])


def until(seconds, test):
    end = time.time() + seconds
    while not (ok := test()) and time.time() < end:
        time.sleep(0.05)
    return ok


def plug(ns, bridge, ip, dev="eth0", route=True):
    port = f"{ns[-1]}{dev[-1]}"
    sh(f"ip -n {ns} link add {dev} type veth peer name {port} netns {ROUTER}", f"ip -n {ROUTER} link set {port} master {bridge} up",
       f"ip -n {ns} link set {dev} up", f"ip -n {ns} addr add {ip}/24 dev {dev}")
    if route:
        sh(f"ip -n {ns} route add default via {ip.rsplit('.', 1)[0]}.1")


def found():
    return sorted(x["name"] for x in client.ask("client.nearby"))


def finds(what, want, seconds=12):
    start = time.time()
    until(seconds, lambda: found() == want)
    check(what, found() == want, f"{found()} after {time.time() - start:.1f} s")


def connect(server, target):
    client.ask("client.pair", {"target": target})
    if "://" not in target:
        until(10, lambda: server.ask("host.pending"))
        for p in server.ask("host.pending"):
            server.ask("host.approve", {"id": p["id"]})


def prints():
    """On both servers at once, from one client."""
    pdf = f"{DIR.name}/a.pdf"
    objects = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
               b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >>"]
    d, at = b"%PDF-1.4\n", []
    for i, o in enumerate(objects, 1):
        at.append(len(d))
        d += b"%d 0 obj\n%s\nendobj\n" % (i, o)
    x = b"xref\n0 4\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % a for a in at)
    open(pdf, "wb").write(d + x + b"trailer << /Size 4 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % len(d))
    ready = lambda: [h for h in client.ask("client.hosts") if h["link"] == "online" and h["printers"]]
    check("connected to both servers", until(15, lambda: len(ready()) == 2), str([(h["name"], h["via"]) for h in ready()]))
    for h in ready():
        client.ask("client.print", {"host_id": h["id"], "printer_id": h["printers"][0]["info"]["id"], "path": pdf, "doc_name": "page"})
    done = lambda: [j["state"] for j in client.ask("client.jobs")]
    check("printed on both", until(15, lambda: done() == ["done", "done"]), str(done()))


try:
    sh(*[f"ip netns add {n}" for n in names], *[f"ip -n {n} link set lo up" for n in names])
    for i, b in enumerate(("cable", "wifi"), 1):
        sh(f"ip -n {ROUTER} link add {b} address 02:00:00:00:00:0{i} type bridge", f"ip -n {ROUTER} link set {b} up", f"ip -n {ROUTER} addr add 10.{i}.0.1/24 dev {b}")
    sh(f"ip netns exec {ROUTER} sysctl -qw net.ipv4.ip_forward={int(CASE == 'apart')}")
    plug(OFFICE, "cable", "10.1.0.2")
    plug(SHOP, *(("cable", "10.1.0.3") if CASE == "same" else ("wifi", "10.2.0.3")))
    plug(CLIENT, *(("wifi", "10.2.0.9") if CASE == "server" else ("cable", "10.1.0.9")))
    if CASE == "both":
        plug(CLIENT, "wifi", "10.2.0.9", "eth1", False)
    if CASE == "server":
        plug(OFFICE, "wifi", "10.2.0.2", "eth1", False)
    office, shop = Device(OFFICE, "Office", "host"), Device(SHOP, "Shop", "host")
    client = Device(CLIENT, "Client", "client")
    if CASE in ("late", "apart"):
        finds("finds the server on its network", ["Office"])
    if CASE == "late":
        plug(CLIENT, "wifi", "10.2.0.9", "eth1", False)
    if CASE != "apart":
        finds("finds both servers", ["Office", "Shop"])
        near = {x["name"]: x["id"] for x in client.ask("client.nearby")}
        connect(office, near["Office"])
        connect(shop, near["Shop"])
    else:
        time.sleep(6)
        check("does not find the other one", found() == ["Office"])
        for s in office, shop:
            connect(s, s.ask("host.pair_begin")["link"])
    prints()
    if CASE == "late":
        sh(f"ip -n {CLIENT} link del eth1")
        finds("forgets the server on the network it left", ["Office"], 25)
except Exception as e:
    check("runs", False, repr(e))
finally:
    if failed:
        for d in devices:
            print(f"--- {CASE} {d.name}\n" + "".join(open(d.err).readlines()[-12:]), flush=True)
    for d in devices:
        d.run.kill()
        d.run.wait()
    for n in names:
        subprocess.run(["ip", "netns", "del", n])
sys.exit(bool(failed))
