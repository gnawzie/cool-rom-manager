"""Metadata providers for the crm PoC scraper (docs/05-art-metadata.md).

A provider answers, per *release* (= one DAT rom hash), with structured
metadata + provenance. Two implementations:

  MockProvider          - offline, deterministic; exercises the full write
                          path without any network (model validation).
  ScreenScraperProvider - api2/jeuInfos.php by rom hash (exact match only;
                          fuzzy name search is deliberately not modelled:
                          docs say fuzzy hits never auto-apply).

No provider may fabricate `query` — provenance says how the hit was found.
"""
from __future__ import annotations

import hashlib
import json
import os
import time
import urllib.error
import urllib.parse
import urllib.request

SOFTNAME = "crm-poc/0.1"


class ReleaseMeta:
    def __init__(self):
        self.fields = {}   # synopsis, description, genre[], developer,
                           # publisher, players, rating, release_date
        self.prov = {}     # provider, query, provider ids, scraped_at, tool

    def __bool__(self):
        return bool(self.fields)


class MockProvider:
    name = "mock"

    def __init__(self, **kw):
        self.proven = {"provider": self.name, "query": "offline-model"}

    def lookup(self, system, rel):
        m = ReleaseMeta()
        h = int((rel.sha1 or "0" * 40)[:8], 16)
        genres = ["Action", "Platform", "RPG", "Sports", "Puzzle",
                  "Racing", "Shooter", "Strategy", "Simulation", "Adventure"]
        m.fields["synopsis"] = (
            f"[mock] {rel.entry}: offline deterministic filler used to "
            f"validate the sidecar layout.")
        m.fields["genre"] = [genres[h % len(genres)]]
        m.fields["players"] = 1 + h % 4
        m.fields["rating"] = f"{40 + h % 55}/100"
        m.prov = dict(self.proven, query_sha1=rel.sha1)
        return m


SS_SYSIDS = {"snes": "4", "2600": "23"}
SS_REGIONS = {"(USA)": "us", "(Europe)": "eu", "(Japan)": "jp",
              "(France)": "fr", "(Germany)": "de", "(Spain)": "sp",
              "(Italy)": "it", "(Netherlands)": "nl", "(Brazil)": "br",
              "(Australia)": "au", "(Korea)": "kr"}


class ScreenScraperProvider:
    name = "screenscraper"

    def __init__(self, system, creds_path=None, cache_dir=None,
                 min_interval=1.0, refresh=False):
        self.sysid = SS_SYSIDS[system]
        self.cache = cache_dir
        self.min_interval = min_interval
        self.refresh = refresh
        self._last = 0.0
        cred = {}
        path = creds_path or os.environ.get("CRM_CREDS", "credentials.toml")
        if os.path.exists(path):
            import tomllib
            with open(path, "rb") as f:
                cred = tomllib.load(f).get("screenscraper", {})
        self.devid = cred.get("devid", "")
        self.devkey = cred.get("devpassword", "")
        if self.cache:
            os.makedirs(self.cache, exist_ok=True)

    # -- transport -----------------------------------------------------
    def _get_json(self, params):
        base = "https://api.screenscraper.fr/api2/jeuInfos.php"
        q = dict(output="json", devid=self.devid, devpassword=self.devkey,
                 softname=SOFTNAME, **params)
        url = base + "?" + urllib.parse.urlencode(q)
        key = hashlib.sha1(url.encode()).hexdigest()[:24]
        cf = os.path.join(self.cache, key + ".json") if self.cache else None
        if cf and os.path.exists(cf) and not self.refresh:
            return json.loads(open(cf, encoding="utf-8", errors="replace").read()), "cache"
        wait = self.min_interval - (time.monotonic() - self._last)
        if wait > 0:
            time.sleep(wait)
        self._last = time.monotonic()
        req = urllib.request.Request(url, headers={"User-Agent": SOFTNAME})
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                body = r.read().decode("utf-8", "replace")
        except urllib.error.HTTPError as e:
            body = e.read().decode("utf-8", "replace") if e.fp else "{}"
        if cf:
            with open(cf, "w", encoding="utf-8") as f:
                f.write(body)
        try:
            return json.loads(body), "net"
        except json.JSONDecodeError:
            # api2 answers non-JSON on auth failures ("Erreur de login ...")
            if "login" in body or "identifiants" in body:
                raise AuthError(f"screenscraper: {body.strip()[:120]}")
            return {"_parse_error": body[:200]}, "net"

    @staticmethod
    def _region(entry):
        for tag, r in SS_REGIONS.items():
            if tag in entry:
                return r
        return None

    @staticmethod
    def _pick(regioned, want):
        """editeurS/dates style: {'editeur': [{'region','text'}]} or list."""
        if not regioned:
            return None
        items = regioned
        if isinstance(items, dict):
            items = next(iter(items.values()), [])
        if isinstance(items, dict):
            items = [items]
        best = None
        for it in items or []:
            if not isinstance(it, dict):
                continue
            reg, txt = it.get("region"), (it.get("text") or "").strip()
            if not txt:
                continue
            if reg == want:
                return txt
            best = best or txt
        return best

    # -- lookup --------------------------------------------------------
    def lookup(self, system, rel):
        if not self.devid or not self.devkey:
            raise RuntimeError(
                "screenscraper: no credentials (set CRM_CREDS or "
                "credentials.toml [screenscraper] devid/devpassword)")
        params = dict(systemeid=self.sysid, romnom=urllib.parse.quote(rel.file),
                      romtaille=rel.size, regiontest=self._region(rel.entry) or "")
        params[{"crc32": "romcrc"}.get(rel.algo, f"rom{rel.algo}")] = getattr(rel, "hash")
        if rel.algo != "sha1":          # api prefers sha1; add md5 if we have it
            if rel.sha1:
                params["romsha1"] = rel.sha1
        j, src = self._get_json(params)
        err = j.get("error")
        if err:
            num = str(err.get("num") or err.get("$") or err)
            raise AuthError(f"screenscraper error {num}: {err.get('text', '')}")
        jeu = j.get("jeu") or {}
        if not jeu:
            return None
        m = ReleaseMeta()
        reg = self._region(rel.entry) or "wor"
        if jeu.get("syn"):
            m.fields["synopsis"] = jeu["syn"]
        if jeu.get("descriptif"):
            m.fields["description"] = jeu["descriptif"]
        g = jeu.get("genres")
        if g:
            gl = g.get("genres") if isinstance(g, dict) else g
            if isinstance(gl, dict):
                gl = [gl]
            m.fields["genre"] = [x.get("nom") for x in gl or []
                                 if isinstance(x, dict) and x.get("nom")][:4]
        dev = self._pick((jeu.get("developpeurS") or {}).get("developpeur"), reg)
        pub = self._pick((jeu.get("editeurS") or {}).get("editeur"), reg)
        if dev:
            m.fields["developer"] = dev
        if pub:
            m.fields["publisher"] = pub
        m.fields["release_date"] = self._pick((jeu.get("dates") or {}).get("date"), reg)
        n = (jeu.get("notes") or {}).get("note")
        if isinstance(n, list) and n:
            m.fields["rating"] = n[0].get("text")
        media_types = sorted({md.get("type") for md in (jeu.get("medias") or [])
                              if isinstance(md, dict) and md.get("type")})
        m.prov = dict(provider=self.name, query=f"rom{rel.algo}",
                      ss_game_id=jeu.get("id"), ss_sysid=self.sysid,
                      ss_region=reg, media_types=",".join(media_types)[:200],
                      response_src=src,
                      scraped_at=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                      tool=SOFTNAME)
        return m


class AuthError(RuntimeError):
    """Fatal, run-aborting: repeating the request cannot help (bad auth,
    banned, quota exhausted)."""
