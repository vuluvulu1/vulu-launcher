# Windows code signing

`vulu.exe` is released without an Authenticode signature. An application to the SignPath Foundation, which signs open source
projects for free, was rejected (26 December 2026). This page keeps the application text and the signing steps in case the
project applies again. Launcher updates have their own signature and do not depend on this.

**Türkçe:** `vulu.exe` Authenticode imzası olmadan yayınlanıyor; SignPath Foundation başvurusu reddedildi (26 Aralık 2026).
Bu sayfa, yeniden başvurulursa diye başvuru metnini ve imzalama adımlarını saklar. Launcher güncellemelerinin imzası ayrıdır,
bundan etkilenmez.

## Before applying again

- Turn on two-factor authentication for the GitHub account.
- Add a "Code signing policy" section with the SignPath sentence to the README and to vuluvulu.com.tr/launcher. The form
  requires it on the home page and the download page.
- Add to [PRIVACY.md](../PRIVACY.md) what the server stores and for how long (IP logs, chat).
- Run the "Windows release build" workflow once. An unsigned build is enough.

Possible reasons for a rejection:

- **Reputation:** SignPath asks for verifiable reputation for executables. In December 2026 the repository was new, had no
  stars, and had 3 downloads of the exe from GitHub.
- **Accounts:** the launcher uses its own accounts and authlib-injector instead of Microsoft sign-in. The terms forbid
  features that bypass security measures, so reviewers may ask about it. State it openly.
- **Slint:** it also has a commercial license, and the terms do not accept commercial dual licensing of components. The
  launcher uses the GPL-3.0 option; how to read the rule is up to SignPath.

## Application form

Form: https://signpath.org/apply

| Field | Value |
|---|---|
| Project Name | vulu Launcher |
| Repository URL, Homepage URL | https://github.com/vuluvulu1/vulu-launcher |
| Download URL | https://vuluvulu.com.tr/launcher |
| Privacy Policy URL | https://github.com/vuluvulu1/vulu-launcher/blob/main/PRIVACY.md |
| Tagline | Private community Minecraft launcher. |
| Category | The one for games, or the closest |
| Maintainer Type | Individual developer |
| Build System | GitHub Actions |
| Wikipedia URL, Company Name | Leave empty |

**Description**

> vulu Launcher is a Minecraft: Java Edition launcher for Windows and Linux, written in Rust and licensed under
> AGPL-3.0-only. It installs and updates modpacks, sets up mod loaders (Fabric, Quilt, Forge, NeoForge) and Java, repairs
> missing or damaged files and keeps world backups. Players sign in with an account on the project's own server; the
> launcher uses the open-source authlib-injector so that game sessions and skins work with that server. Game files are
> downloaded from Mojang's official servers and are not redistributed. It installs per user without administrator rights,
> includes an uninstaller, and has no ads or analytics. Error reports are sent only if the user allows them.

**Reputation** (fill in the brackets with real numbers, delete what you do not know)

> The launcher is used by the vulu community, a Turkish Minecraft community: [N] registered accounts and [N] launcher
> downloads from vuluvulu.com.tr. Community: [Discord invite, member count]. This repository is a Rust rewrite, started in
> December 2026, of an earlier C# launcher in use since [date]: [link].

## If accepted

1. Turn on two-factor authentication in SignPath, create the project and link the "GitHub.com" trusted build system to it.
2. Paste `.signpath/artifact-configuration.xml` into the artifact configuration field.
3. In GitHub → Settings → Secrets and variables → Actions, add the secret `SIGNPATH_API_TOKEN` and the variables
   `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG` and `SIGNPATH_POLICY_SLUG`. Never write the token in the repository.
4. Update the "Signing" section of the README.

## Releasing a signed build

1. Run the "Windows release build" workflow on `main` with the version number.
2. Approve the request in SignPath. The workflow waits up to 5 hours.
3. Download `vulu-windows-signed` and follow the release steps in [development.md](development.md) without `--unsigned-exe`.

The Authenticode signature changes the file's hash, so the file is signed first and the update feed is written afterwards. The
publish script keeps this order.

Sources, read on 26 December 2026: [terms](https://signpath.org/terms), [application](https://signpath.org/apply),
[GitHub builds](https://docs.signpath.io/trusted-build-systems/github).
