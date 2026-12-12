# French glossary

The words Radar uses in French for its technical terms, so that every string, now and later, says the same thing the same way. Written on 2026-12-12 for issue #162.

How the choices were made: for each term in `locales/en.json` we looked at what French-language developer tools and communities actually show. The sources read were the translation files of Git, Gitea, VS Code and qBittorrent, the French Pro Git book, GitHub Docs in French, the French Python docs and LinuxFr. Where they disagree we took the word a French-speaking developer reads every day in their tools, and kept the English word where that is what developers write. The locale is a single neutral `fr`; France and Quebec differences are noted where they matter.

Sources (short names used in the table):

- **Git fr.po**: the glossary at the top of Git's own French translation, [po/fr.po](https://github.com/git/git/blob/master/po/fr.po)
- **Gitea fr**: Gitea's French interface, [locale_fr-FR.json](https://github.com/go-gitea/gitea/blob/main/options/locale/locale_fr-FR.json)
- **VS Code fr**: the French language pack, [main](https://github.com/microsoft/vscode-loc/blob/main/i18n/vscode-language-pack-fr/translations/main.i18n.json) and [Git extension](https://github.com/microsoft/vscode-loc/blob/main/i18n/vscode-language-pack-fr/translations/extensions/vscode.git.i18n.json)
- **qBittorrent fr**: [qbittorrent_fr.ts](https://github.com/qbittorrent/qBittorrent/blob/master/src/lang/qbittorrent_fr.ts)
- **Pro Git fr**: [Travailler avec des dépôts distants](https://git-scm.com/book/fr/v2/Les-bases-de-Git-Travailler-avec-des-d%C3%A9p%C3%B4ts-distants)
- **GitHub Docs fr**: [À propos des problèmes](https://docs.github.com/fr/issues/tracking-your-work-with-issues/about-issues)
- **Python docs fr**: [S'attaquer aux bogues](https://docs.python.org/fr/3/bugs.html)
- **LinuxFr**: [Organisation Code LinuxFr](https://linuxfr.org/wiki/organisation-code-linuxfr)
- **Korben**: French articles on Radicle ([1](https://korben.info/radicle-collaboration-p2p-revolutionnaire-git.html)). The site refused automated reading (HTTP 403); only search-result excerpts were seen.
- **OQLF**: Quebec's Grand dictionnaire terminologique, [correctif](https://vitrinelinguistique.oqlf.gouv.qc.ca/fiche-gdt/fiche/8354994/correctif). Seen through a search result only.

| English | In Radar | What developers use, and where | Notes |
| --- | --- | --- | --- |
| repository | dépôt | "dépôt": Git fr.po, Gitea fr ("Dépôt", "Cloner ce dépôt"), Pro Git fr. GitHub Docs fr says "référentiel". | "Référentiel" is GitHub's machine-like choice; developers say "dépôt". |
| repo (short) | dépôt | No short form in French tools; Gitea fr uses "Dépôts" for "Repos". | |
| issue | ticket | "Tickets": Gitea fr. "ouvrez un ticket": Python docs fr. GitHub Docs fr says "problème". | Many French developers also say "issue" in speech. "Ticket" is what French forge interfaces show; "problème" is ambiguous (it also means the bug itself). |
| patch (a proposed change in Radicle) | patch, plural "patchs" (masculine) | "proposer des patchs": LinuxFr. "Patchs" as a section title: Pro Git fr. Git fr.po says "rustine"; Gitea fr says "correctif" for a patch file. | A Radicle patch is a proposed change, like a pull request, not only a bug fix, so "correctif" (fix) misleads. "Rustine" is Git's own coinage and rare outside it. OQLF (Quebec) recommends "correctif" for a security fix, a different sense. Plural "patchs" follows the 1990 spelling reform and Pro Git fr. |
| seed (a node that hosts a repository), "N seeds" | seed, "{n} seeds" | Radicle's own command is `rad seed`. Korben (excerpt) writes "nœud seed". qBittorrent fr shows "Sources" for Seeds, and its own note says the word is "often untranslated". | "Sources" next to a code repository reads like source code, so the English word is kept, as French Radicle and torrent users write it. |
| seeders (sort) | Seeds | as above | Same word as the count, so the sort and the column read alike. |
| seeding, most seeded | partager, "Les plus partagés" | qBittorrent fr translates seeding as "partage" ("Limites de partage", "Super partage"). | The old "Les plus semés" is a word-for-word "most sown". The welcome text already says the computers that "partagent" the repositories. |
| seed node | nœud seed | Korben (excerpt): "nœud seed". | |
| node | nœud | Korben (excerpt): "le nœud seed". | |
| clone | cloner, clonage | Git fr.po, VS Code fr ("Cloner"), Gitea fr ("Cloner ce dépôt"). | |
| delegate | délégué | Radicle term, no French source found. | Kept from the existing file. |
| head | Head | Git fr.po keeps "HEAD". | |
| branch | branche | Pro Git fr, Gitea fr. | Not shown in Radar today. |
| commit (noun) | commit | Git fr.po: "a commit: un commit" (the verb is "valider"). VS Code fr: "Valider" for the command. | Radar only shows the noun. |
| README | README | Gitea fr shows "LISEZMOI". | Developers and the files themselves say README. |
| RID, repository ID | RID | Radicle identifier. | Not translated. |
| fallback | secours ("nœud de secours", badge "SECOURS") | No developer source; plain French. | Kept from the existing file. |
| pinned | épinglé | VS Code fr: "Épinglé". | |
| featured | Sélection | No direct source. | Kept from the existing file. |
| open / closed / merged / draft / archived | ouvert / fermé / fusionné / brouillon / archivé | Gitea fr: "Ouvert", "Fermé", "Fusionnée", "Brouillon", "Archivé". | Only "open" appears in Radar today ("Tickets ouverts", "Patchs ouverts"). |
| search | recherche, rechercher | Gitea fr: "Rechercher…". | |
| filter | filtrer | Common usage. | |
| sort | trier | Gitea fr: "Trier". | |
| save, saved | enregistrer, enregistré | Common usage. | |
| copy | copier | Common usage. | |
| link | lien | Common usage. | |
| log | journal | VS Code fr: "Ouvrir le dossier des journaux". | |
| settings | Paramètres | VS Code fr: "Paramètres"; Gitea fr: "Paramètres". | Changed from "Réglages", which is macOS wording. |
| theme | thème | Common usage. | |
| keyboard shortcuts | raccourcis clavier | VS Code fr: "Raccourcis clavier". | |
| new version, update | nouvelle version, mis à jour | Common usage. | |
| peer-to-peer | pair-à-pair | Common usage; no source checked for this word. | Kept from the existing file. |
