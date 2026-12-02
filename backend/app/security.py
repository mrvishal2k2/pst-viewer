from __future__ import annotations

from urllib.parse import urlsplit

# The viewer is a loopback-only application. Browsers attach an Origin header to
# cross-origin requests; anything that is not a local page is refused so another
# website cannot drive the API (for example by opening an arbitrary archive).
LOCAL_ORIGIN_HOSTS = {"127.0.0.1", "localhost", "::1"}
LOCAL_HOSTS = {*LOCAL_ORIGIN_HOSTS, "testserver"}


def origin_allowed(origin: str | None) -> bool:
    if not origin:
        return True  # same-origin navigations, curl, desktop shell
    parsed = urlsplit(origin)
    return parsed.scheme in {"http", "https"} and parsed.hostname in LOCAL_ORIGIN_HOSTS


def host_allowed(host: str | None) -> bool:
    if not host:
        return True
    parsed = urlsplit(f"//{host.strip()}")
    return parsed.hostname in LOCAL_HOSTS


def fetch_site_allowed(fetch_site: str | None) -> bool:
    if not fetch_site:
        return True
    return fetch_site.strip().lower() in {"same-origin", "same-site", "none"}


def request_allowed(
    origin: str | None, host: str | None = None, fetch_site: str | None = None
) -> bool:
    return origin_allowed(origin) and host_allowed(host) and fetch_site_allowed(fetch_site)
