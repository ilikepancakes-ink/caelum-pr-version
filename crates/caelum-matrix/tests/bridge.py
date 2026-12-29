#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.
"""A bridge to a network that does not exist, for the test homeserver.

It knows every channel whose name starts with "#", and makes the room for one
when the homeserver asks for its address, as bridges to IRC do. Takes the port
to listen on, the homeserver's address and the token for it.
"""

import json
import re
import sys
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT, HOMESERVER, TOKEN = int(sys.argv[1]), sys.argv[2], sys.argv[3]
NETWORK = {"domain": "chat.example"}


def alias(channel):
    """The localpart of a channel's address."""
    return "bridged_" + channel


def tell(method, path, body):
    """Asks something of the homeserver."""
    request = urllib.request.Request(
        HOMESERVER + "/_matrix/client/v3/" + path,
        json.dumps(body).encode(),
        {"Authorization": "Bearer " + TOKEN, "Content-Type": "application/json"},
        method=method,
    )
    with urllib.request.urlopen(request) as response:
        return json.load(response)


class Bridge(BaseHTTPRequestHandler):
    def answer(self, status, body):
        body = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        url = urllib.parse.urlsplit(self.path)
        path = urllib.parse.unquote(url.path).removeprefix("/_matrix/app/v1/")
        fields = dict(urllib.parse.parse_qsl(url.query))
        channel = fields.get("channel", "")
        room = re.fullmatch("rooms/#bridged_(#.+):localhost", path)
        if path == "thirdparty/protocol/chat":
            # Without the picture it should have, like many.
            self.answer(200, {
                "user_fields": ["domain", "nick"],
                "location_fields": ["domain", "channel"],
                "field_types": {
                    "domain": {"regexp": ".*", "placeholder": "chat.example"},
                    "channel": {"regexp": "#.*", "placeholder": "#channel"},
                },
                "instances": [
                    {"network_id": "town", "desc": "Town Chat", "fields": NETWORK}
                ],
            })
        elif path == "thirdparty/location/chat":
            known = channel.startswith("#") and fields.get("domain") == NETWORK["domain"]
            place = {
                "alias": f"#{alias(channel)}:localhost",
                "protocol": "chat",
                "fields": fields,
            }
            self.answer(200, [place] if known else [])
        elif room:
            made = tell("POST", "createRoom", {
                "preset": "public_chat",
                "name": room[1],
                "room_alias_name": alias(room[1]),
            })
            listed = "directory/list/appservice/town/" + urllib.parse.quote(made["room_id"])
            tell("PUT", listed, {"visibility": "public"})
            self.answer(200, {})
        else:
            self.answer(404, {"errcode": "M_NOT_FOUND", "error": "no such thing"})

    def do_PUT(self):
        """What happens in its rooms, which nobody reads."""
        self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self.answer(200, {})


ThreadingHTTPServer(("127.0.0.1", PORT), Bridge).serve_forever()
