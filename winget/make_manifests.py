"""winget manifests for a released PC Monitor version.

    python winget/make_manifests.py 2.0.4

Downloads PC-Monitor-Setup.exe of the GitHub release v<version>, takes its
SHA-256 and writes manifests/v/vladZah403/PCMonitor/<version>/ (schema
1.9.0) next to this script: the folder to put into a fork of
microsoft/winget-pkgs (see README.md).
"""

import hashlib
import pathlib
import sys
import urllib.request

ID = "vladZah403.PCMonitor"
REPO = "https://github.com/vladZah403/pc-widget"
# installer2.iss's AppId (without Beside18); Inno Setup adds "_is1"
PRODUCT_CODE = "{8F0D6F2A-6C1B-4E9B-9D5E-2B7C3A1F4E11}_is1"
SCHEMA = "1.9.0"
HEAD = "# yaml-language-server: $schema=https://aka.ms/winget-manifest.{kind}.{schema}.schema.json\n\n"


def quoted(text: str) -> str:
    """A YAML single-quoted scalar (the texts have colons)."""
    return "'" + text.replace("'", "''") + "'"


def version_manifest(v: str) -> str:
    return HEAD.format(kind="version", schema=SCHEMA) + (
        f"PackageIdentifier: {ID}\n"
        f"PackageVersion: {v}\n"
        "DefaultLocale: en-US\n"
        "ManifestType: version\n"
        f"ManifestVersion: {SCHEMA}\n"
    )


def installer_manifest(v: str, sha256: str) -> str:
    return HEAD.format(kind="installer", schema=SCHEMA) + (
        f"PackageIdentifier: {ID}\n"
        f"PackageVersion: {v}\n"
        "InstallerType: inno\n"
        "Scope: user\n"
        "InstallModes:\n"
        "- interactive\n"
        "- silent\n"
        "- silentWithProgress\n"
        "UpgradeBehavior: install\n"
        f"ProductCode: '{PRODUCT_CODE}'\n"
        "AppsAndFeaturesEntries:\n"
        "- DisplayName: PC Monitor\n"
        "  Publisher: vladZah403\n"
        f"  ProductCode: '{PRODUCT_CODE}'\n"
        "Installers:\n"
        "- Architecture: x64\n"
        f"  InstallerUrl: {REPO}/releases/download/v{v}/PC-Monitor-Setup.exe\n"
        f"  InstallerSha256: {sha256.upper()}\n"
        "ManifestType: installer\n"
        f"ManifestVersion: {SCHEMA}\n"
    )


def locale_manifest(v: str, locale: str, default: bool) -> str:
    kind = "defaultLocale" if default else "locale"
    if locale == "ru-RU":
        short = "Температуры, загрузка и FPS в играх: виджет, трей и окно с историей"
        desc = (
            "PC Monitor показывает процессор, видеокарту, память, диски, сеть и батарею: "
            "виджет на рабочем столе, значки у часов и мини-панель на панели задач. "
            "Считает FPS в играх и записывает игровые сессии, хранит историю за 30 дней "
            "и предупреждает о перегреве. Обновляется сам, без установки других программ."
        )
        tags = ["монитор", "температура", "fps", "датчики", "виджет"]
        notes_url = f"{REPO}/blob/main/docs/releases/v{v}.md"
    else:
        short = "Temperatures, load and in-game FPS: a widget, tray icons and a window with history"
        desc = (
            "PC Monitor shows the processor, graphics card, memory, drives, network and battery: "
            "a desktop widget, icons by the clock and a mini panel on the taskbar. It counts FPS "
            "in games and records game sessions, keeps 30 days of history and warns about "
            "overheating. It updates itself, with nothing else to install."
        )
        tags = ["monitor", "temperature", "fps", "sensors", "widget", "hardware"]
        notes_url = f"{REPO}/blob/main/docs/releases/v{v}.md"
    text = HEAD.format(kind=kind, schema=SCHEMA) + (
        f"PackageIdentifier: {ID}\n"
        f"PackageVersion: {v}\n"
        f"PackageLocale: {locale}\n"
        "Publisher: vladZah403\n"
        f"PublisherUrl: https://github.com/vladZah403\n"
        f"PublisherSupportUrl: {REPO}/issues\n"
        "PackageName: PC Monitor\n"
        "PackageUrl: https://vladzah403.github.io/pc-widget/\n"
        "License: MIT\n"
        f"LicenseUrl: {REPO}/blob/main/LICENSE\n"
        f"ShortDescription: {quoted(short)}\n"
        f"Description: {quoted(desc)}\n"
    )
    if default:
        text += "Moniker: pc-monitor\n"
    text += "Tags:\n" + "".join(f"- {t}\n" for t in tags)
    text += f"ReleaseNotesUrl: {notes_url}\n"
    text += f"ManifestType: {kind}\n" f"ManifestVersion: {SCHEMA}\n"
    return text


def main() -> int:
    if len(sys.argv) != 2 or not all(p.isdigit() for p in sys.argv[1].split(".")):
        print(__doc__)
        return 2
    v = sys.argv[1]
    url = f"{REPO}/releases/download/v{v}/PC-Monitor-Setup.exe"
    with urllib.request.urlopen(url, timeout=120) as r:
        sha256 = hashlib.sha256(r.read()).hexdigest()
    out = pathlib.Path(__file__).parent / "manifests" / "v" / "vladZah403" / "PCMonitor" / v
    out.mkdir(parents=True, exist_ok=True)
    files = {
        f"{ID}.yaml": version_manifest(v),
        f"{ID}.installer.yaml": installer_manifest(v, sha256),
        f"{ID}.locale.en-US.yaml": locale_manifest(v, "en-US", True),
        f"{ID}.locale.ru-RU.yaml": locale_manifest(v, "ru-RU", False),
    }
    for name, text in files.items():
        (out / name).write_text(text, encoding="utf-8", newline="\n")
    print(f"{out} (setup sha256 {sha256})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
