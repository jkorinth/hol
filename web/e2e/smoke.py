# SPDX-FileCopyrightText: The hol authors
# SPDX-License-Identifier: AGPL-3.0-or-later
"""End-to-end smoke test of the web UI with two users in a real browser.

Expects a running server with the users `alice` and `bob`, both with the
password in E2E_PASSWORD. Environment:

    HOL_E2E_URL      server URL (default http://127.0.0.1:8080/)
    HOL_E2E_CHROME   Chrome binary (default /usr/bin/google-chrome)
    HOL_E2E_SHOTS    directory for screenshots (optional)
    HOL_E2E_OFF_PORT port for the fake external sources (default 8098); start
                     the server with HOL_OPEN_FOOD_FACTS_URL=http://127.0.0.1:8098,
                     HOL_WIKIPEDIA_URL=http://127.0.0.1:8098/{lang} and
                     HOL_COMMONS_URL=http://127.0.0.1:8098/commons/

Run: pip install playwright && python3 web/e2e/smoke.py
"""

import asyncio
import json
import os
import struct
import sys
import threading
import time
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

from playwright.async_api import async_playwright, expect

URL = os.environ.get("HOL_E2E_URL", "http://127.0.0.1:8080/")
CHROME = os.environ.get("HOL_E2E_CHROME", "/usr/bin/google-chrome")
SHOTS = os.environ.get("HOL_E2E_SHOTS")
PASSWORD = os.environ.get("E2E_PASSWORD", "correct horse battery")
OFF_PORT = int(os.environ.get("HOL_E2E_OFF_PORT", "8098"))
ADD = "Artikel hinzufügen…"

problems = []


def png(width, height, rgb):
    """A minimal solid-color PNG."""

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(
            ">I", zlib.crc32(kind + data)
        )

    row = b"\0" + bytes(rgb) * width
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(row * height))
        + chunk(b"IEND", b"")
    )


class FakeSources(BaseHTTPRequestHandler):
    """Answers like Open Food Facts, Wikipedia and Wikimedia Commons."""

    def do_GET(self):
        url = urlparse(self.path)
        query = parse_qs(url.query)
        image = f"http://127.0.0.1:{OFF_PORT}/front.png"
        if url.path == "/de/w/api.php" and "pageimages" in query.get("prop", [""])[0]:
            body = json.dumps({"query": {"pages": [{
                "title": "Pastinake", "index": 1, "pageimage": "Pastinake.jpg",
                "thumbnail": {"source": image},
            }]}}).encode()
            kind = "application/json"
        elif url.path == "/de/w/api.php":
            body = json.dumps({"query": {"pages": [{
                "title": "File:Pastinake.jpg", "imageinfo": [{
                    "thumburl": image, "mime": "image/jpeg",
                    "descriptionurl": "https://commons.wikimedia.org/wiki/File:Pastinake.jpg",
                    "extmetadata": {
                        "Artist": {"value": "<a href='//x'>Jane Doe</a>"},
                        "License": {"value": "cc-by-sa-4.0"},
                        "LicenseShortName": {"value": "CC BY-SA 4.0"},
                        "LicenseUrl": {"value": "https://creativecommons.org/licenses/by-sa/4.0"},
                    },
                }],
            }]}}).encode()
            kind = "application/json"
        elif url.path == "/wikidata/w/api.php" and query.get("action") == ["wbsearchentities"]:
            body = json.dumps({"search": [
                {"id": "Q1", "label": "Pastinake", "description": "Gemüsepflanze"},
            ]}).encode()
            kind = "application/json"
        elif url.path == "/wikidata/w/api.php":
            # The same file as the Wikipedia article's: shown once.
            body = json.dumps({"claims": {"P18": [{
                "rank": "normal", "mainsnak": {"datavalue": {"value": "Pastinake.jpg"}},
            }]}}).encode()
            kind = "application/json"
        elif url.path == "/commons/w/api.php" and "titles" in query:
            body = json.dumps({"query": {"pages": [{
                "title": "File:Pastinake.jpg", "imageinfo": [{
                    "thumburl": image, "mime": "image/jpeg",
                    "extmetadata": {
                        "Artist": {"value": "<a href='//x'>Jane Doe</a>"},
                        "License": {"value": "cc-by-sa-4.0"},
                        "LicenseShortName": {"value": "CC BY-SA 4.0"},
                        "LicenseUrl": {"value": "https://creativecommons.org/licenses/by-sa/4.0"},
                    },
                }],
            }]}}).encode()
            kind = "application/json"
        elif url.path == "/commons/w/api.php":
            body = json.dumps({"query": {"pages": [{
                "title": "File:Pastinaken_Markt.jpg", "index": 1,
                "imageinfo": [{"thumburl": image, "mime": "image/jpeg",
                               "extmetadata": {"License": {"value": "cc0"}}}],
            }, {
                # Personality rights: never offered.
                "title": "File:Bauer_mit_Pastinake.jpg", "index": 2,
                "imageinfo": [{"thumburl": image, "mime": "image/jpeg",
                               "extmetadata": {"License": {"value": "cc0"},
                                               "Restrictions": {"value": "personality"}}}],
            }]}}).encode()
            kind = "application/json"
        elif url.path == "/cgi/search.pl":
            # Slow, like the real one: other sources answer first.
            time.sleep(2)
            body, kind = b'{"products": []}', "application/json"
        elif url.path in (
            "/en/static/favicon/wikipedia.ico",
            "/commons/static/favicon/commons.ico",
            "/wikidata/static/favicon/wikidata.ico",
        ):
            body, kind = png(64, 64, (30, 30, 30)), "image/png"
        elif self.path.startswith("/api/v2/product/4006381333931"):
            body = json.dumps({"status": 1, "product": {"product_name_de": "Kaffeebohnen"}}).encode()
            kind = "application/json"
        elif self.path.startswith("/api/v2/product/4000000000017"):
            body = json.dumps(
                {
                    "status": 1,
                    "product": {
                        "product_name": "Whole milk",
                        "product_name_de": "Vollmilch",
                        "brands": "Testhof",
                        "quantity": "1 l",
                        "image_front_url": f"http://127.0.0.1:{OFF_PORT}/front.png",
                    },
                }
            ).encode()
            kind = "application/json"
        elif self.path.startswith("/api/v2/product/"):
            body, kind = b'{"status": 0}', "application/json"
        elif self.path == "/front.png":
            body, kind = png(300, 400, (240, 240, 250)), "image/png"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def ean13_y4m(code, path, width=640, height=360):
    """A short fake camera video showing an EAN-13 code, for Chrome's
    --use-file-for-fake-video-capture."""
    L = ["0001101", "0011001", "0010011", "0111101", "0100011",
         "0110001", "0101111", "0111011", "0110111", "0001011"]
    G = ["0100111", "0110011", "0011011", "0100001", "0011101",
         "0111001", "0000101", "0010001", "0001001", "0010111"]
    PARITY = ["LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG",
              "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"]
    d = [int(c) for c in code]
    bits = "101"
    for i, p in enumerate(PARITY[d[0]]):
        bits += (L if p == "L" else G)[d[i + 1]]
    bits += "01010"
    for n in d[7:]:
        bits += "".join("1" if c == "0" else "0" for c in L[n])
    bits += "101"
    module = 4
    left = (width - len(bits) * module) // 2
    row = bytearray([235] * width)
    for i, b in enumerate(bits):
        if b == "1":
            for x in range(module):
                row[left + i * module + x] = 16
    top, bottom = height // 4, height * 3 // 4
    y_plane = b"".join(bytes(row) if top <= y < bottom else bytes([235] * width)
                       for y in range(height))
    chroma = bytes([128] * (width // 2 * height // 2))
    with open(path, "wb") as f:
        f.write(f"YUV4MPEG2 W{width} H{height} F10:1 Ip A1:1 C420jpeg\n".encode())
        for _ in range(10):
            f.write(b"FRAME\n" + y_plane + chroma + chroma)


async def loaded(img):
    return await img.evaluate("i => i.complete && i.naturalWidth > 0")


async def eventually(check, timeout=10.0):
    """Polls an async check. Playwright's wait_for_function would evaluate a
    string, which our CSP forbids."""
    for _ in range(int(timeout * 10)):
        if await check():
            return
        await asyncio.sleep(0.1)
    raise AssertionError("condition not met in time")


async def shot(page, name):
    if SHOTS:
        os.makedirs(SHOTS, exist_ok=True)
        await page.screenshot(path=os.path.join(SHOTS, f"{name}.png"), full_page=True)


async def new_page(browser, user):
    ctx = await browser.new_context(
        locale="de-DE", viewport={"width": 390, "height": 844}, device_scale_factor=2
    )
    page = await ctx.new_page()

    def on_console(msg):
        # Failed requests are checked below, with their URLs.
        if msg.type in ("error", "warning") and "Failed to load resource" not in msg.text:
            problems.append(f"{user}: console {msg.type}: {msg.text}")

    def on_response(res):
        # Expected: the session check before login, unknown barcodes, a
        # source without an icon, a wrong current password.
        expected = (
            (res.status == 401 and res.url.endswith("/api/v1/me"))
            or (res.status == 404 and ("/api/v1/lookup/" in res.url or res.url.endswith("/icon")))
            or (res.status == 403 and res.url.endswith("/api/v1/password"))
        )
        if res.status >= 400 and not expected:
            problems.append(f"{user}: HTTP {res.status} for {res.url}")

    page.on("console", on_console)
    page.on("response", on_response)
    page.on("pageerror", lambda e: problems.append(f"{user}: page error: {e}"))
    await page.goto(URL)
    await page.get_by_label("Benutzername").fill(user)
    await page.get_by_label("Passwort").fill(PASSWORD)
    await page.get_by_role("button", name="Anmelden").click()
    return ctx, page


async def add(page, text):
    box = page.get_by_placeholder(ADD)
    await box.fill(text)
    await box.press("Enter")
    # Adding opens the editor for details.
    await expect(page.locator(".dialog")).to_be_visible()
    await page.get_by_role("button", name="Schließen").click()


async def set_category(page, item, category):
    await page.locator(".entry", has_text=item).locator(".edit").click()
    await page.locator(".dialog select").first.select_option(label=category)
    await page.get_by_role("button", name="Schließen").click()


async def groups(page):
    return [g.split("\n")[0] for g in await page.locator(".shopping .group h2").all_inner_texts()]


async def main():
    off = ThreadingHTTPServer(("127.0.0.1", OFF_PORT), FakeSources)
    threading.Thread(target=off.serve_forever, daemon=True).start()
    video = os.path.join(os.environ.get("TMPDIR", "/tmp"), "hol-e2e-barcode.y4m")
    ean13_y4m("4006381333931", video)
    async with async_playwright() as p:
        browser = await p.chromium.launch(
            executable_path=CHROME,
            args=[
                "--no-sandbox",
                "--headless=new",
                # A fake camera showing a barcode. Chrome on Linux has no
                # BarcodeDetector, so this exercises the WebAssembly decoder.
                "--use-fake-ui-for-media-stream",
                "--use-fake-device-for-media-stream",
                f"--use-file-for-fake-video-capture={video}",
            ],
        )
        a_ctx, a = await new_page(browser, "alice")

        # First list and items; new names become items.
        await a.get_by_placeholder("Name deiner ersten Liste").fill("Wochenliste")
        await a.get_by_role("button", name="Anlegen").click()
        for item in ["Milch", "Äpfel", "Brot", "Tiefkühlerbsen"]:
            await add(a, item)
        await expect(a.locator(".entry .name")).to_have_count(4)

        # Fuzzy search finds existing items despite typos and umlauts.
        await a.get_by_placeholder(ADD).fill("apfl")
        await expect(a.locator(".suggestions")).to_contain_text("Äpfel")
        await expect(a.locator(".suggestions")).to_contain_text("auf der Liste")
        await shot(a, "1-suggestions")
        await a.get_by_placeholder(ADD).press("Escape")

        # Categories and a store.
        await a.get_by_role("button", name="Einstellungen").click()
        for cat in ["Obst", "Kühlregal", "Tiefkühl", "Backwaren"]:
            await a.get_by_placeholder("Neue Kategorie").fill(cat)
            await a.get_by_placeholder("Neue Kategorie").press("Enter")
        await a.get_by_placeholder("Neuer Markt").fill("Aldi")
        await a.get_by_placeholder("Neuer Markt").press("Enter")
        await a.get_by_role("button", name="Schließen").click()
        for item, cat in [
            ("Äpfel", "Obst"),
            ("Milch", "Kühlregal"),
            ("Tiefkühlerbsen", "Tiefkühl"),
            ("Brot", "Backwaren"),
        ]:
            await set_category(a, item, cat)

        # Quantity, shown with the German decimal separator.
        await a.locator(".entry", has_text="Äpfel").locator(".edit").click()
        await a.get_by_label("Menge").fill("1,5")
        await a.get_by_label("Menge").press("Tab")
        await a.locator(".dialog .row select").select_option(label="kg")
        await a.get_by_role("button", name="Schließen").click()
        await expect(a.locator(".entry", has_text="Äpfel")).to_contain_text("1,5 kg")

        # Photo upload: stored server-side as a cleaned JPEG, shown as thumbnail.
        await a.locator(".entry", has_text="Äpfel").locator(".edit").click()
        await a.locator(".dialog input[type=file]").set_input_files(
            files=[{"name": "apfel.png", "mimeType": "image/png", "buffer": png(1600, 1200, (200, 40, 40))}]
        )
        photo = a.locator(".dialog .photo img")
        await expect(photo).to_be_visible(timeout=10000)
        await eventually(lambda: photo.evaluate("i => i.naturalWidth === 1024"))
        await a.get_by_role("button", name="Schließen").click()
        thumb = a.locator(".entry", has_text="Äpfel").locator("img.thumb")
        await expect(thumb).to_be_visible()
        await eventually(lambda: loaded(thumb))

        # One tap puts an item into the cart.
        await a.locator(".entry .tap", has_text="Milch").click()
        await expect(a.locator(".done .entry")).to_have_count(1)

        # A second user sees everything and changes arrive live.
        b_ctx, b = await new_page(browser, "bob")
        await expect(b.locator(".entry .name")).to_have_count(4)
        await expect(b.locator(".done .entry")).to_contain_text("Milch")
        await b.locator(".entry .tap", has_text="Brot").click()
        await expect(a.locator(".done .entry")).to_have_count(2, timeout=5000)
        await add(b, "Kaffee")
        await expect(a.locator(".entry .name", has_text="Kaffee")).to_have_count(1, timeout=5000)

        # Store order: move Tiefkühl to the top for Aldi.
        await a.locator(".store-select").select_option(label="Aldi")
        assert await groups(a) == ["OBST", "TIEFKÜHL", "SONSTIGES", "IM WAGEN"], await groups(a)
        await a.get_by_role("button", name="Einstellungen").click()
        await a.locator(".store-order summary").first.click()
        await shot(a, "2-settings")
        row = a.locator(".store-order li", has_text="Tiefkühl")
        for _ in range(3):
            await row.get_by_role("button", name="Nach oben").click()
        await a.get_by_role("button", name="Schließen").click()
        assert (await groups(a))[0] == "TIEFKÜHL", await groups(a)
        await shot(a, "3-shopping")

        # Tapping in the cart puts an item back.
        await a.locator(".done .entry .tap", has_text="Milch").click()
        await expect(a.locator(".done .entry")).to_have_count(1)

        # Offline changes are queued and sent after reconnecting.
        await a_ctx.set_offline(True)
        await add(a, "Offline-Käse")
        await expect(a.locator(".entry .name", has_text="Offline-Käse")).to_be_visible()
        await expect(a.locator(".status.offline")).to_be_visible(timeout=10000)
        await shot(a, "4-offline")
        await b.wait_for_timeout(1000)
        assert await b.locator(".entry .name", has_text="Offline-Käse").count() == 0
        await a_ctx.set_offline(False)
        await expect(b.locator(".entry .name", has_text="Offline-Käse")).to_be_visible(
            timeout=40000
        )
        await expect(a.locator(".status.offline")).to_have_count(0, timeout=40000)

        # Barcode: a known product is looked up, gets a name, details, image
        # and a category learned from "Milch".
        await a.get_by_role("button", name="Barcode scannen").click()
        await a.get_by_placeholder("Barcode").fill("4000000000017")
        await a.get_by_role("button", name="Suchen").click()
        await expect(a.get_by_label("Name")).to_have_value("Vollmilch")
        await expect(a.locator(".scanner")).to_contain_text("Testhof · 1 l")
        await shot(a, "5-barcode")
        await a.get_by_role("button", name="Hinzufügen").click()
        milk = a.locator(".group", has_text="Kühlregal").locator(".entry", has_text="Vollmilch")
        await expect(milk).to_be_visible()
        await expect(milk.locator("img.thumb")).to_be_visible(timeout=10000)
        await eventually(lambda: loaded(milk.locator("img.thumb")))

        # Scanning it again adds the existing item instead of a new one.
        await a.locator(".entry .tap", has_text="Vollmilch").click()
        await a.get_by_role("button", name="Barcode scannen").click()
        await a.get_by_placeholder("Barcode").fill("4000000000017")
        await a.get_by_role("button", name="Suchen").click()
        await expect(a.locator(".scanner")).to_have_count(0)
        await expect(a.locator(".shopping .entry .name", has_text="Vollmilch")).to_have_count(1)

        # Unknown barcodes can be named by hand.
        await a.get_by_role("button", name="Barcode scannen").click()
        await a.get_by_placeholder("Barcode").fill("4000000000048")
        await a.get_by_role("button", name="Suchen").click()
        await expect(a.locator(".scanner")).to_contain_text("Unbekanntes Produkt")
        await a.get_by_label("Name").fill("Hausmarke Senf")
        await a.get_by_role("button", name="Hinzufügen").click()
        await expect(a.locator(".entry .name", has_text="Hausmarke Senf")).to_be_visible()
        await expect(b.locator(".entry .name", has_text="Hausmarke Senf")).to_be_visible(
            timeout=5000
        )

        # Image search for an unpackaged item, with attribution.
        await add(a, "Pastinake")
        await a.locator(".entry", has_text="Pastinake").locator(".edit").click()
        await a.get_by_role("button", name="Bild suchen…").click()
        candidates = a.locator(".candidates button")
        # Each source shows its state while the search runs: Wikimedia
        # results are there while Open Food Facts is still searching.
        states = a.locator(".source-state")
        # Wikidata, Wikipedia, Open Food Facts, Commons, OpenMoji.
        await expect(states).to_have_count(5)
        await expect(candidates).to_have_count(2)
        await expect(a.locator(".source-state.pending")).to_have_count(1)
        await expect(a.locator(".source-state.pending")).to_have_attribute(
            "title", "Open Food Facts: Suche…"
        )
        await eventually(lambda: loaded(states.first.locator("img.source-icon")))
        await shot(a, "6-image-search-running")
        await expect(a.locator(".source-state.pending")).to_have_count(0, timeout=10000)
        await expect(states.nth(2)).to_have_attribute("title", "Open Food Facts: 0")
        # Without an icon, the source's initial is shown.
        await expect(states.nth(2).locator(".source-icon.letter")).to_have_text("O")
        await eventually(lambda: loaded(states.nth(4).locator("img.source-icon")))
        # Wikidata and the Wikipedia article name the same file.
        await expect(candidates).to_have_count(2)
        await expect(candidates.first).to_contain_text("Wikidata")
        await expect(candidates.first).to_contain_text("Gemüsepflanze")
        for img in await a.locator(".candidates img").all():
            await eventually(lambda img=img: loaded(img))
        await shot(a, "6-image-search")
        await candidates.first.click()
        await expect(a.locator(".dialog .photo img")).to_be_visible(timeout=10000)
        await expect(a.locator(".credit")).to_contain_text(
            "Bild: Wikimedia Commons · Jane Doe · CC BY-SA 4.0"
        )
        license_link = a.locator(".credit a", has_text="CC BY-SA 4.0")
        await expect(license_link).to_have_attribute(
            "href", "https://creativecommons.org/licenses/by-sa/4.0"
        )
        await shot(a, "7-credit")
        await a.get_by_role("button", name="Schließen").click()

        # All imported images are credited in the settings.
        await a.get_by_role("button", name="Einstellungen").click()
        await a.locator(".credits summary").click()
        row = a.locator(".credit-row", has_text="Pastinake")
        await expect(row).to_contain_text("Jane Doe")
        await expect(a.locator(".credit-row", has_text="Vollmilch")).to_contain_text(
            "Open Food Facts contributors · CC BY-SA 3.0"
        )
        await shot(a, "8-credits")

        # Signed-in devices; a wrong current password is refused.
        await a.locator(".account summary").click()
        await expect(a.locator(".devices li")).to_contain_text("dieses Gerät")
        await a.get_by_label("Aktuelles Passwort").fill("wrong password")
        await a.get_by_label("Neues Passwort", exact=True).fill("another long password")
        await a.get_by_label("Neues Passwort wiederholen").fill("another long password")
        await a.locator(".password button").click()
        await expect(a.locator(".account")).to_contain_text("current password is wrong")
        await a.get_by_role("button", name="Schließen").click()

        # Bundled graphics need no external source.
        await a.locator(".entry", has_text="Pastinake").locator(".edit").click()
        await a.get_by_role("button", name="Bild suchen…").click()
        await a.get_by_role("searchbox", name="Bild suchen…").fill("Möhren")
        await a.get_by_role("button", name="Suchen", exact=True).click()
        moji = a.locator(".candidates button", has_text="OpenMoji")
        await expect(moji.first).to_contain_text("Karotte")
        await eventually(lambda: loaded(moji.first.locator("img").first))
        await shot(a, "8-openmoji")
        await moji.first.click()
        await expect(a.locator(".credit")).to_contain_text("CC BY-SA 4.0", timeout=10000)
        await expect(a.locator(".credit")).to_contain_text("OpenMoji")
        await a.get_by_role("button", name="Schließen").click()

        # Scanning with the camera.
        await a.get_by_role("button", name="Barcode scannen").click()
        await expect(a.get_by_label("Name")).to_have_value("Kaffeebohnen", timeout=15000)
        await shot(a, "9-camera")
        await a.get_by_role("button", name="Hinzufügen").click()
        await expect(a.locator(".entry .name", has_text="Kaffeebohnen")).to_be_visible()

        # The language can be chosen independently of the browser.
        await a.get_by_role("button", name="Einstellungen").click()
        await a.get_by_label("Sprache (auch für die Bildsuche)").select_option(label="English")
        await expect(a.get_by_placeholder("Add item…")).to_be_visible()

        await browser.close()
    off.shutdown()


asyncio.run(main())
if problems:
    print("Browser problems:", *problems, sep="\n  ")
    sys.exit(1)
print("e2e ok")
