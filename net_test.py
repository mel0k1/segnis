import socket
import sys
import time


def fail(message):
    print(message, flush=True)
    sys.exit(1)


def tcp_test():
    sock = None
    for attempt in range(45):
        try:
            sock = socket.create_connection(("127.0.0.1", 12345), timeout=2)
            break
        except OSError:
            time.sleep(1)
    if sock is None:
        fail("tcp connect failed")
    sock.settimeout(15)
    payload = b"ping from host\n"
    sock.sendall(payload)
    received = b""
    while len(received) < len(payload):
        chunk = sock.recv(128)
        if not chunk:
            break
        received += chunk
    sock.close()
    if received != payload:
        fail(f"tcp echo mismatch: {received!r}")
    print("tcp exchange ok", flush=True)


def udp_test(outbound):
    inbound = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    inbound.settimeout(2)
    user_payload = b"user socket ping\n"
    got_user = False
    for attempt in range(30):
        inbound.sendto(b"udp from host", ("127.0.0.1", 12346))
        inbound.sendto(b"hello user socket\n", ("127.0.0.1", 12348))
        try:
            data, _ = listener.recvfrom(128)
        except OSError:
            time.sleep(2)
            continue
        if data == user_payload:
            got_user = True
            break
    inbound.close()
    outbound.close()
    if not got_user:
        fail("udp user socket timeout")
    print("udp exchange ok", flush=True)


listener = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
listener.bind(("0.0.0.0", 12347))
listener.settimeout(2)
tcp_test()
udp_test(listener)
listener.close()
print("net test ok", flush=True)
