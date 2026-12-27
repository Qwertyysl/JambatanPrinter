"""A slow line between two network namespaces.

wire.py <namespace 1> <namespace 2> <Mbit/s> <milliseconds one way> <percent lost>

Gives them 10.77.0.1 and 10.77.0.2 on an interface named w0. Up to 100 ms of
traffic wait for the line; what does not fit is lost, as in a router. Ends
when it is killed. Needs root.
"""

import collections
import ctypes
import fcntl
import os
import random
import select
import struct
import subprocess
import sys
import time

CLONE_NEWNET = 0x40000000
TUNSETIFF = 0x400454CA
IFF_TUN_NO_PI = 0x1001

libc = ctypes.CDLL(None, use_errno=True)


def enter(path):
    with open(path) as f:
        if libc.setns(f.fileno(), CLONE_NEWNET) != 0:
            sys.exit(f"cannot enter {path}: {os.strerror(ctypes.get_errno())}")


def end_of_line(namespace, address):
    home = os.open("/proc/self/ns/net", os.O_RDONLY)
    enter(f"/var/run/netns/{namespace}")
    fd = os.open("/dev/net/tun", os.O_RDWR | os.O_NONBLOCK)
    fcntl.ioctl(fd, TUNSETIFF, struct.pack("16sH22x", b"w0", IFF_TUN_NO_PI))
    libc.setns(home, CLONE_NEWNET)
    os.close(home)
    ip = ["ip", "-n", namespace]
    subprocess.check_call(ip + ["addr", "add", address + "/24", "dev", "w0"])
    subprocess.check_call(ip + ["link", "set", "w0", "mtu", "1500", "txqueuelen", "2000", "up"])
    return fd


def main():
    rate = float(sys.argv[3]) * 125_000
    delay = float(sys.argv[4]) / 1000
    loss = float(sys.argv[5]) / 100
    ends = [end_of_line(sys.argv[1], "10.77.0.1"), end_of_line(sys.argv[2], "10.77.0.2")]
    room = max(65_536, rate * 0.1)
    on_the_way = [collections.deque(), collections.deque()]
    free_at = [0.0, 0.0]
    print("ready", flush=True)
    while True:
        due = [q[0][0] for q in on_the_way if q]
        readable, _, _ = select.select(ends, [], [], max(0, min(due) - time.monotonic()) if due else None)
        for fd in readable:
            i = ends.index(fd)
            for _ in range(64):
                try:
                    packet = os.read(fd, 2000)
                except BlockingIOError:
                    break
                now = time.monotonic()
                start = max(now, free_at[i])
                if (start - now) * rate > room or random.random() < loss:
                    continue
                free_at[i] = start + len(packet) / rate
                on_the_way[i].append((free_at[i] + delay, packet))
        now = time.monotonic()
        for i, q in enumerate(on_the_way):
            while q and q[0][0] <= now:
                try:
                    os.write(ends[1 - i], q.popleft()[1])
                except OSError:
                    pass  # the other end is full or gone


main()
