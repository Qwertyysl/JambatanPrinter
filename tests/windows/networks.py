"""Whether the server announces itself on every network of this computer.
Joins the multicast group on one address at a time and listens."""
import socket, struct, sys, time

own = [a for a in socket.gethostbyname_ex(socket.gethostname())[2] if not a.startswith("127.")]
silent = 0
for a in own:
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("", 5353))
    s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, struct.pack("4s4s", socket.inet_aton("224.0.0.251"), socket.inet_aton(a)))
    s.settimeout(1)
    heard, end = 0, time.time() + 10
    while not heard and time.time() < end:
        try:
            d = s.recv(9000)
            # An answer, not a question, of our service.
            heard = d[2] & 0x80 and b"\x09_jambatan" in d
        except TimeoutError:
            pass
    s.close()
    print(f"  {a}: {'announced' if heard else 'nothing heard'}")
    silent += not heard
print(f"  {len(own)} networks")
sys.exit(1 if silent or not own else 0)
