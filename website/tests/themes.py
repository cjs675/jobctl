"""Browser checks against a running Astro preview with Playwright Chromium."""
import sys

from playwright.sync_api import expect, sync_playwright


url = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4321/"
default = "Gruvbox Light"


def check_theme(page, name):
    expect(page.locator("html")).to_have_attribute("data-theme", name)
    expect(page.locator("#theme")).to_have_text(name)


def desktop(page):
    page.goto(url, wait_until="networkidle")
    check_theme(page, default)
    key = page.keyboard.press
    picker = page.get_by_role("dialog", name="Change theme")
    key("t")
    expect(picker).to_be_visible()
    expect(picker.get_by_role("combobox")).to_be_focused()
    expect(picker.get_by_role("option")).to_have_count(10)
    # A missing palette can leave a valid label above a blank page.
    palettes = set()
    for option in picker.get_by_role("option").all():
        option.hover()
        check_theme(page, option.get_attribute("data-name"))
        sample = option.locator(".swatch")
        assert sample.evaluate("el => getComputedStyle(el).backgroundImage") != "none"
        palettes.add(page.locator("html").evaluate("el => getComputedStyle(el).backgroundColor"))
    assert len(palettes) == 10
    key("Escape")
    check_theme(page, default)
    key("t")
    for shortcut, name in [
        ("ArrowUp", "Terminal"), ("Tab", default), ("j", "Mint"),
        ("k", default), ("ArrowDown", "Mint"), ("Shift+Tab", default),
    ]:
        key(shortcut)
        check_theme(page, name)
    page.keyboard.type("tokyo_night")
    check_theme(page, "Tokyo Night")
    assert page.evaluate("localStorage.getItem('theme')") is None
    key("Escape")
    check_theme(page, default)
    page.locator(".rail [data-theme-button]").click()
    search = picker.get_by_role("combobox")
    search.fill("invalid")
    expect(picker.get_by_text("No matching themes")).to_be_visible()
    key("Enter")
    expect(picker).to_be_visible()
    search.fill("dra")
    key("Enter")
    expect(picker).to_be_hidden()
    check_theme(page, "Dracula")
    assert page.evaluate("localStorage.getItem('theme')") == "Dracula"
    page.reload(wait_until="networkidle")
    check_theme(page, "Dracula")

    key("Control+k")
    page.keyboard.type("quickstart")
    expect(page.locator("#palette input")).to_have_value("quickstart")
    expect(picker).to_be_hidden()
    key("Enter")
    page.wait_for_url(url + "quickstart/", wait_until="networkidle")
    check_theme(page, "Dracula")
    key("t")
    picker.get_by_role("option", name="Nord").hover()
    check_theme(page, "Nord")
    page.mouse.click(5, 5)
    check_theme(page, "Dracula")
    key("t")
    picker.get_by_role("option", name="Mint").click()
    check_theme(page, "Mint")
    for path in ["workers/", "roadmap/"]:
        page.goto(url + path, wait_until="networkidle")
        check_theme(page, "Mint")
        key("t")
        expect(picker).to_be_visible()
        key("Escape")


def mobile(page):
    page.goto(url, wait_until="networkidle")
    check_theme(page, default)
    page.locator("footer [data-theme-button]").tap()
    page.get_by_role("option", name="Catppuccin Mocha").tap()
    check_theme(page, "Catppuccin Mocha")
    assert page.evaluate("document.body.scrollWidth <= innerWidth")
    page.locator("footer [data-theme-button]").tap()
    page.locator("#theme-picker [data-close]").tap()
    check_theme(page, "Catppuccin Mocha")


def no_storage(page):
    page.add_init_script("""
        Object.defineProperty(window, 'localStorage', {
          get() { throw new DOMException('Disabled', 'SecurityError') }
        })
    """)
    page.goto(url, wait_until="networkidle")
    check_theme(page, default)
    page.keyboard.press("t")
    page.keyboard.press("ArrowDown")
    page.keyboard.press("Enter")
    check_theme(page, "Mint")
    page.reload(wait_until="networkidle")
    check_theme(page, default)


with sync_playwright() as pw:
    browser = pw.chromium.launch(headless=True)
    errors = []
    for test, options in [
        (desktop, {}),
        (no_storage, {}),
        (mobile, dict(has_touch=True, is_mobile=True, viewport=dict(width=320, height=568))),
    ]:
        tab = browser.new_page(reduced_motion="reduce", **options)
        tab.set_default_timeout(5000)
        tab.on("pageerror", errors.append)
        test(tab)
        tab.close()
        print(test.__name__, "passed")
    browser.close()
    assert not errors, errors
