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
    inbound = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    outbound = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    outbound.bind(("0.0.0.0", 12347))
    outbound.settimeout(2)
    for attempt in range(30):
        inbound.sendto(b"udp from host", ("127.0.0.1", 12346))
        try:
            data, _ = outbound.recvfrom(128)
        except OSError:
            time.sleep(2)
            continue
        inbound.close()
        outbound.close()
        if data != b"hello from segnis\n":
            fail(f"udp payload mismatch: {data!r}")
        print("udp exchange ok", flush=True)
        return
    inbound.close()
    outbound.close()
    fail("udp exchange timeout")


tcp_test()
udp_test()
print("net test ok", flush=True)
