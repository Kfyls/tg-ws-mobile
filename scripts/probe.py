# Минимальный obfs2-клиент для смоук-теста: шлёт валидный 64-байтовый
# init (prekey/iv открытые, хвост зашифрован AES-256-CTR) и читает ответ.
# python probe.py [port]
import hashlib
import os
import socket
import sys
import time

from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 1444
HOST = sys.argv[2] if len(sys.argv) > 2 else "127.0.0.1"

secret = bytes.fromhex("00112233445566778899aabbccddeeff")
prekey = os.urandom(32)
iv = os.urandom(16)
dec_key = hashlib.sha256(prekey + secret).digest()

init = bytearray(64)
init[8:40] = prekey
init[40:56] = iv
tail = b"\xef\xef\xef\xef" + (2).to_bytes(2, "little") + b"\x00\x00"
enc = Cipher(algorithms.AES(dec_key), modes.CTR(iv)).encryptor()
ks = enc.update(bytes(64))
for i in range(56, 64):
    init[i] = tail[i - 56] ^ ks[i]

s = socket.create_connection((HOST, PORT), timeout=5)
s.sendall(bytes(init))
time.sleep(3)
s.settimeout(1)
try:
    data = s.recv(4096)
    print("server sent", len(data), "bytes")
except Exception as e:
    print("no immediate reply:", e)
s.close()