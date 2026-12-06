# SPDX-FileCopyrightText: The hol authors
# SPDX-License-Identifier: AGPL-3.0-or-later
"""End-to-end smoke test of the web UI with two users in a real browser.

Expects a running server with the users `alice` and `bob`, both with the
password in E2E_PASSWORD. Environment:

    HOL_E2E_URL      server URL (default http://127.0.0.1:8080/)
    HOL_E2E_CHROME   Chrome binary (default /usr/bin/google-chrome)
    HOL_E2E_SHOTS    directory for screenshots (optional)

Run: pip install playwright && python3 web/e2e/smoke.py
"""

import asyncio
import os
import struct
import sys
import zlib

from playwright.async_api import async_playwright, expect

URL = os.environ.get("HOL_E2E_URL", "http://127.0.0.1:8080/")
CHROME = os.environ.get("HOL_E2E_CHROME", "/usr/bin/google-chrome")
SHOTS = os.environ.get("HOL_E2E_SHOTS")
PASSWORD = os.environ.get("E2E_PASSWORD", "correct horse battery")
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


async def loaded(img):
    return await img.evaluate("i => i.complete && i.naturalWidth > 0")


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
        # Expected: the session check answers 401 before login, and requests
        # fail while the browser is offline.
        expected = ("401", "ERR_INTERNET_DISCONNECTED")
        if msg.type in ("error", "warning") and not any(e in msg.text for e in expected):
            problems.append(f"{user}: console {msg.type}: {msg.text}")

    page.on("console", on_console)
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


async def set_category(page, item, category):
    await page.locator(".entry", has_text=item).locator(".edit").click()
    await page.locator(".dialog select").first.select_option(label=category)
    await page.get_by_role("button", name="Schließen").click()


async def groups(page):
    return [g.split("\n")[0] for g in await page.locator(".shopping .group h2").all_inner_texts()]


async def main():
    async with async_playwright() as p:
        browser = await p.chromium.launch(
            executable_path=CHROME, args=["--no-sandbox", "--headless=new"]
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
        await a.wait_for_function("document.querySelector('.dialog .photo img').naturalWidth === 1024")
        await a.get_by_role("button", name="Schließen").click()
        thumb = a.locator(".entry", has_text="Äpfel").locator("img.thumb")
        await expect(thumb).to_be_visible()
        assert await loaded(thumb)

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

        await browser.close()


asyncio.run(main())
if problems:
    print("Browser problems:", *problems, sep="\n  ")
    sys.exit(1)
print("e2e ok")
