"""Read an HTTP body or redirect in a process the caller can stop."""

import http.client
import json
import sys
from urllib.error import HTTPError
from urllib.request import HTTPRedirectHandler, Request, build_opener, urlopen


RESPONSE_LIMIT = 24 * 1024 * 1024


class DoNotFollowRedirects(HTTPRedirectHandler):
    def redirect_request(self, *_args):
        return None


def read_redirect(request):
    try:
        with build_opener(DoNotFollowRedirects).open(request):
            return b"no redirect", b""
    except HTTPError as error:
        if error.code not in {301, 302, 303, 307, 308}:
            raise
        with error:
            locations = error.headers.get_all("Location", [])
            if len(locations) == 1:
                return b"ok", locations[0].encode("utf-8")
        return b"no redirect", b""


def main():
    url, accept, head_redirect = json.load(sys.stdin)
    headers = {"Accept": accept, "User-Agent": "Amiga-development-dependency-check"}
    data = b""
    try:
        if head_redirect:
            status, data = read_redirect(Request(url, headers=headers, method="HEAD"))
        else:
            with urlopen(Request(url, headers=headers)) as response:
                data = response.read(RESPONSE_LIMIT + 1)
            if len(data) > RESPONSE_LIMIT:
                status, data = b"oversize", b""
            else:
                status = b"ok"
    except HTTPError as error:
        status = f"HTTP {error.code}".encode("ascii")
    except (http.client.HTTPException, OSError, ValueError):
        status = b"unreadable"
    sys.stdout.buffer.write(status + b"\n")
    sys.stdout.buffer.write(data)


if __name__ == "__main__":
    main()
