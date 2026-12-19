"""Loopback-only Caduceus pointer client for agents without MCP tool discovery."""

import argparse
import http.client
import ipaddress
import json
import os
from pathlib import Path
import tomllib
from urllib.parse import urlsplit


def request(method, params):
    root = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    path = root / "caduceus" / "config.toml"
    settings = tomllib.loads(path.read_text()).get("overlay", {}) if path.exists() else {}
    endpoint = urlsplit("//" + settings.get("mcp_bind", "127.0.0.1:9741"))
    host = endpoint.hostname
    if host in ("localhost", "0.0.0.0"):
        host = "127.0.0.1"
    if host == "::":
        host = "::1"
    if not host or not endpoint.port or not ipaddress.ip_address(host).is_loopback:
        raise SystemExit("Local helper requires a loopback listener. Use the configured MCP tools.")
    headers = {"Content-Type": "application/json"}
    token = settings.get("mcp_auth_token", "").strip()
    if token:
        headers["Authorization"] = "Bearer " + token
    body = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    conn = http.client.HTTPConnection(host, endpoint.port, timeout=3)
    try:
        conn.request("POST", "/mcp", json.dumps(body), headers)
        response = conn.getresponse()
        if response.status != 200:
            raise SystemExit(f"Caduceus MCP returned HTTP {response.status}.")
        reply = json.loads(response.read(65536))
        result = reply.get("result")
        if reply.get("id") != 1 or not isinstance(result, dict) or result.get("isError"):
            raise SystemExit("The overlay rejected the request.")
        return result
    finally:
        conn.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check", help="Check tool availability without displaying anything")
    commands.add_parser("clear")
    point = commands.add_parser("point")
    point.add_argument("x", type=float)
    point.add_argument("y", type=float)
    point.add_argument("--size", nargs=2, type=int, metavar=("WIDTH", "HEIGHT"))
    point.add_argument("--label")
    point.add_argument("--seconds", type=int)
    args = parser.parse_args()
    if args.command == "check":
        tools = request("tools/list", {}).get("tools", [])
        if not {"point_at", "clear_pointer"} <= {tool["name"] for tool in tools}:
            raise SystemExit("Caduceus pointer tools unavailable.")
        print("Caduceus overlay ready")
        return
    arguments = {}
    if args.command == "point":
        width, height = args.size or (1, 1)
        if min(width, height) <= 0 or not (0 <= args.x <= width and 0 <= args.y <= height):
            parser.error("Use coordinates in [0, 1] or specify the full monitor --size WIDTH HEIGHT.")
        arguments.update(x=args.x / width, y=args.y / height)
        if args.label:
            arguments["label"] = args.label
        if args.seconds is not None:
            if not 1 <= args.seconds <= 3600:
                parser.error("--seconds must be between 1 and 3600")
            arguments["duration_sec"] = args.seconds
    name = "point_at" if args.command == "point" else "clear_pointer"
    request("tools/call", {"name": name, "arguments": arguments})
    print("ok")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, http.client.HTTPException, AttributeError, TypeError, KeyError):
        raise SystemExit("Cannot read the local overlay configuration or reach Caduceus MCP.") from None
