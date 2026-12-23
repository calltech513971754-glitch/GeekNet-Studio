"""Finding the cameras on the local network, when an administrator asks. Nothing outside it is contacted.

Two ways: every ONVIF device is asked to answer (WS-Discovery), and every address in the networks of
this computer is tried on the RTSP port, because many cameras are sold with ONVIF turned off."""

import ipaddress
import json
import re
import select
import socket
import subprocess
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from urllib.parse import unquote

GROUP = ("239.255.255.250", 3702)
RTSP_PORT = 554
ANSWER_SECONDS = 3
PROBE = """<?xml version="1.0" encoding="UTF-8"?>
<e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:n="http://www.onvif.org/ver10/network/wsdl"><e:Header><w:MessageID>uuid:{}</w:MessageID><w:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>n:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"""
MAKERS = {"hikvision": r"hikvision|hik|ip camera\(|embedded net dvr", "dahua": r"dahua|login to |imou|amcrest", "tapo": r"tapo|tp-link", "reolink": r"reolink"}


def own_networks():
    """The private IPv4 networks this computer is in, each as at most 254 addresses around its own."""
    found = json.loads(subprocess.run(["ip", "-j", "-4", "address"], capture_output=True, check=True, timeout=5).stdout)
    result = {}
    for interface in found:
        for item in interface.get("addr_info", []):
            address = ipaddress.ip_interface(f"{item['local']}/{max(item['prefixlen'], 24)}")
            if address.is_private and not address.is_loopback and not address.is_link_local and address.network.prefixlen < 31:
                result[str(address.ip)] = address.network
    return result


def _onvif(own):
    """address -> what the device says of itself."""
    found, sockets = {}, []
    try:
        for address in own:
            item = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            sockets.append(item)
            try:
                item.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton(address))
                item.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 1)
                item.bind((address, 0))
                item.sendto(PROBE.format(uuid.uuid4()).encode(), GROUP)
            except OSError:
                continue
        end = time.monotonic() + ANSWER_SECONDS
        while sockets and (left := end - time.monotonic()) > 0 and len(found) < 500:
            for item in select.select(sockets, [], [], left)[0]:
                data, (sender, _) = item.recvfrom(65535)
                # Only words are looked for in it. It is not read as XML, because anybody can answer.
                scopes = re.findall(r"onvif://www\.onvif\.org/(name|hardware)/([^\s<]{1,80})", data.decode(errors="replace"))
                if any(ipaddress.ip_address(sender) in network for network in own.values()):
                    found[sender] = {key: _plain(unquote(value)) for key, value in scopes}
    finally:
        for item in sockets:
            item.close()
    return found


def _plain(words):
    return " ".join("".join(letter for letter in words.replace("_", " ") if letter.isprintable()).split())[:60]


def _rtsp(address):
    """What an RTSP server says of itself, or None when there is none."""
    try:
        with socket.create_connection((address, RTSP_PORT), timeout=0.8) as connection:
            connection.settimeout(1.5)
            connection.sendall(f"DESCRIBE rtsp://{address}:{RTSP_PORT}/ RTSP/1.0\r\nCSeq: 1\r\nUser-Agent: studio\r\n\r\n".encode())
            try:
                answer = connection.recv(4096).decode(errors="replace")
            except OSError:
                answer = ""
    except OSError:
        return None
    found = re.findall(r'(?im)^server: *(.{1,80}?)\r?$|realm="([^"]{1,80})"', answer)
    return " ".join(server or realm for server, realm in found)


def find(known=()):
    """known: the addresses of cameras that are already in the studio."""
    own = own_networks()
    addresses = sorted({str(address) for network in own.values() for address in network.hosts()} - set(own), key=ipaddress.ip_address)
    with ThreadPoolExecutor(65) as pool:
        asked = pool.submit(_onvif, own)
        streams = {address: words for address, words in zip(addresses, pool.map(_rtsp, addresses)) if words is not None}
        devices = asked.result()
    result = []
    for address in sorted(set(streams) | set(devices), key=ipaddress.ip_address):
        device = devices.get(address, {})
        words = " ".join((device.get("name", ""), device.get("hardware", ""), streams.get(address, ""))).lower()
        maker = next((name for name, pattern in MAKERS.items() if re.search(pattern, words)), None)
        result.append({"address": address, "name": device.get("name", ""), "model": device.get("hardware", ""), "device": maker,
                       "rtsp": address in streams, "known": address in known})
    return result
