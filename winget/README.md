# PC Monitor in winget

Once the package is in Microsoft's winget repository, anyone can install
PC Monitor with one command:

```
winget install vladZah403.PCMonitor
```

## Manifests for a release

```
python winget/make_manifests.py 2.0.4
```

downloads `PC-Monitor-Setup.exe` of the GitHub release `v2.0.4`, takes its
SHA-256 and writes `winget/manifests/v/vladZah403/PCMonitor/2.0.4/`: the
version, installer and locale (English, Russian) manifests, schema 1.9.0.
The installer is the Inno Setup one, installed per user (no admin rights).

## Sending them to Microsoft

A pull request to [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs)
has to come from the publisher's own GitHub account:

1. Fork microsoft/winget-pkgs on GitHub.
2. Copy `winget/manifests/v/vladZah403/PCMonitor/<version>/` into the fork
   at `manifests/v/vladZah403/PCMonitor/<version>/`.
3. Commit and open a pull request; sign Microsoft's CLA when the bot asks.
4. Microsoft's pipeline installs the package in a test machine; a reviewer
   merges it (usually within a few days).

To try the manifests locally first (Windows 10/11 with winget):

```
winget settings --enable LocalManifestFiles
winget validate winget\manifests\v\vladZah403\PCMonitor\2.0.4
winget install --manifest winget\manifests\v\vladZah403\PCMonitor\2.0.4
```

PC Monitor updates itself, so later versions in winget only matter for new
installs: send a new folder for a release now and then, the same way.
