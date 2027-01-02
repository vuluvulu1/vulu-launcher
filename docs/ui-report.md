# UI report

Notes from a comparison on 26 December 2026 of the launcher's interface with the Meşale theme of the older C# launcher, Prism,
Modrinth App, CurseForge App and GDLauncher. The other launchers were not tried; that part is based on written sources. The
rule is to add nothing that is not needed.

**Türkçe:** 26 Aralık 2026'da arayüzün eski launcher'ın Meşale temasıyla ve başka launcher'larla karşılaştırılmasının
notları. Bulunan sorunlar 0.32.0'da düzeltildi. Kural: gerekmeyen hiçbir şey eklenmez.

## Keep as it is

- The pack's artwork fills the window and there is one large Play button.
- Packs are listed on the left with their names, which is easier to read than a strip of small icons.
- There are no ads.
- Servers, Community and Radio are one click away but do not compete with Play.

## Problems fixed in 0.32.0

| Problem | Why it mattered |
|---|---|
| The first click was sometimes lost and the volume bar did not work | Without a visible response, people think the program is broken |
| The stage and percentage of an installation were not shown | Work longer than 10 seconds needs a percentage and a cancel button |
| One installation blocked all content work | Work that did not need to wait was held up |
| When offline, Servers said the community was not visible | The message was about the wrong page |
| Settings were one flat list | Options and on/off switches looked the same |
| A launch could not be stopped | People who picked the wrong pack had to wait |
| Empty pages had a single line of text | They did not say what to do next |
| The memory setting was hard to read and its label was unclear | People had to guess what it meant |

## Features from the older launcher

| Feature | Status |
|---|---|
| Launch time compared with the usual time | Added in 0.32.0 |
| Play time under the pack name | Added in 0.32.0 |
| What changed in a pack update | Added in 0.32.0 |
| Sorting packs by dragging | Added in 0.32.0 |
| Right-click menu | Added in 0.33.0 |
| Screenshots | Added in 0.33.0 as a home screen box |
| Installing from Modrinth | Not planned |
| Ctrl+K search, notification center, profile banners, interface size | Not planned, unnecessary |

## Rules we follow

- Respond to every click at once. Show a percentage and a cancel button for work longer than 10 seconds, not only "Loading…".
- A setting that applies immediately is a switch and has no Save button. Related settings share a heading.
- A wrong click is easy to undo.
- Each screen has one main button, and the same action is not in two places.

## Sources

- [NN/g: Progress indicators](https://nngroup.com/articles/progress-indicators)
- [NN/g: Ten usability heuristics](https://www.nngroup.com/articles/ten-usability-heuristics/)
- [Microsoft: Guidelines for app settings](https://learn.microsoft.com/en-us/windows/apps/design/app-settings/guidelines-for-app-settings)
- [Microsoft: Toggle switches](https://learn.microsoft.com/en-us/windows/apps/develop/ui/controls/toggles)
- [Minecraft launcher comparison (2024)](https://mick235711.github.io/2024/11/26/minecraft-launcher-comparison)
- [Modrinth App and Prism (2026)](https://space-node.net/blog/modrinth-app-vs-prism-launcher-2026), written by a company that sells servers
