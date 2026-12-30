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


def udp_test():
    payload = b"udp from host"
    for attempt in range(10):
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.settimeout(5)
        sock.sendto(payload, ("127.0.0.1", 12346))
        try:
            data, _ = sock.recvfrom(128)
        except OSError:
            sock.close()
            time.sleep(2)
            continue
        sock.close()
        if data != payload:
            fail(f"udp echo mismatch: {data!r}")
        print("udp exchange ok", flush=True)
        return
    fail("udp reply timeout")


tcp_test()
udp_test()
print("net test ok", flush=True)
