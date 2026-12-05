# winget manifest

These files describe Chronos for the [Windows Package Manager](https://learn.microsoft.com/windows/package-manager/). Once accepted into [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs), Chronos installs with:

```powershell
winget install TonyStank123.Chronos
```

## Submitting a version

1. Check the manifest locally (Windows):
   ```powershell
   winget validate --manifest packaging\winget\manifests\t\TonyStank123\Chronos\1.2.0
   winget install --manifest packaging\winget\manifests\t\TonyStank123\Chronos\1.2.0
   ```
   Local manifests must first be allowed with `winget settings --enable LocalManifestFiles` (run as administrator).
2. Fork `microsoft/winget-pkgs`, copy the `manifests/t/TonyStank123/Chronos/<version>` folder to the same path there, and open a pull request.

For later versions, [`wingetcreate update`](https://github.com/microsoft/winget-create) does both steps:

```powershell
wingetcreate update TonyStank123.Chronos --version 1.3.0 --urls https://github.com/Tony-Stank123/chronos/releases/download/v1.3.0/chronos.exe --submit
```
