# Portuguese glossary

The words Radar uses in Portuguese for its technical terms, so that every string, now and later, says the same thing the same way. Written on 2026-12-12 for issue #162.

Radar's `pt` follows **Brazilian** usage. The file already did ("salvar", "arquivo", "configurações", "você", gerunds like "Clonando…"), Brazil has by far the larger developer community, and Radar picks `pt` for a `pt_BR` system. European Portuguese differs a lot on these words (see the notes), so a Portugal user will read Brazilian wording, as they do in most developer tools.

How the choices were made: for each term in `locales/en.json` we looked at what Brazilian developer tools and communities actually show: the translation files of Git, Gitea, VS Code and qBittorrent (Brazilian and European versions, to compare), GitHub Docs in Portuguese and TabNews. Brazilian developers keep many Git words in English; where that is what they write, Radar does too.

Sources (short names used in the table):

- **Git pt_BR / pt_PT**: the glossaries at the top of Git's translations, [po/pt_BR.po](https://github.com/git/git/blob/master/po/pt_BR.po) and [po/pt_PT.po](https://github.com/git/git/blob/master/po/pt_PT.po)
- **Gitea pt-BR / pt-PT**: [locale_pt-BR.json](https://github.com/go-gitea/gitea/blob/main/options/locale/locale_pt-BR.json), [locale_pt-PT.json](https://github.com/go-gitea/gitea/blob/main/options/locale/locale_pt-PT.json)
- **VS Code pt-BR**: the language pack, [main](https://github.com/microsoft/vscode-loc/blob/main/i18n/vscode-language-pack-pt-BR/translations/main.i18n.json) and [Git extension](https://github.com/microsoft/vscode-loc/blob/main/i18n/vscode-language-pack-pt-BR/translations/extensions/vscode.git.i18n.json)
- **qBittorrent pt-BR / pt-PT**: [qbittorrent_pt_BR.ts](https://github.com/qbittorrent/qBittorrent/blob/master/src/lang/qbittorrent_pt_BR.ts), [qbittorrent_pt_PT.ts](https://github.com/qbittorrent/qBittorrent/blob/master/src/lang/qbittorrent_pt_PT.ts)
- **GitHub Docs pt**: [Sobre problemas](https://docs.github.com/pt/issues/tracking-your-work-with-issues/about-issues)
- **TabNews**: [Dúvida: Onde reportar bugs?](https://www.tabnews.com.br/MarceloSouzaDS/duvida-onde-reportar-bugs)
- The Brazilian Pro Git pages could not be opened (HTTP 404 at the addresses tried), so the book is not used here.

| English | In Radar | What developers use, and where | Notes |
| --- | --- | --- | --- |
| repository | repositório | Gitea pt-BR and pt-PT, GitHub Docs pt, Git pt_BR. | Same in Brazil and Portugal. |
| repo (short) | repo | Gitea pt-BR keeps English Git words; "repo" is common in Brazilian writing. | Kept from the existing file. |
| issue | issue (feminine: "a issue", "issues abertas") | Gitea pt-BR: "Issues". TabNews: "criando uma issue no repositório". GitHub Docs pt says "problemas" but also writes "da issue". | Portugal: Gitea pt-PT says "Questões". Brazilian developers keep "issue". |
| patch (a proposed change in Radicle) | patch (masculine: "o patch", "patches abertos") | Gitea pt-BR: "Arquivo de Patch". Git pt_BR keeps Git verbs in English (commit, merge, pull). | Portugal: Gitea pt-PT says "remendo (patch)". |
| seed (a node that hosts a repository), "N seeds" | seed, "{n} seeds" | qBittorrent pt-BR shows "Seeds" for Seeds. Radicle's command is `rad seed`. | Changed from "Sementes", which is the Portugal choice (qBittorrent pt-PT: "Sementes"). |
| seeders (sort) | Seeds | as above | Same word as the count. |
| seeding, most seeded | semear, "Mais semeados" | qBittorrent pt-BR: "semeadura", "Falha ao iniciar a semear". | Portugal: qBittorrent pt-PT says "seed" for seeding. |
| seed node | nó seed | Follows the two rows above. | Changed from "nó semente". |
| node | nó | Common usage. | |
| clone | clonar, clonagem | VS Code pt-BR: "Clonar"; Gitea pt-BR: "Clonar este repositório". | |
| delegate | delegado | Radicle term, no Portuguese source found. | Kept from the existing file. |
| head | Head | Git pt_BR keeps "HEAD" ("HEAD desanexado"). | |
| branch | branch (masculine) | Git pt_BR: "branch (masculino: o branch)"; Gitea pt-BR: "Branches". | Not shown in Radar today. Portugal: "ramo" (Git pt_PT, Gitea pt-PT). |
| commit (noun) | commit | Git pt_BR: "commit / fazer commit"; VS Code pt-BR: "Commit"; Gitea pt-BR: "Commits". | Portugal: Git pt_PT "memorizar", Gitea pt-PT "Cometimentos". |
| README | README | Gitea pt-BR and pt-PT: "README". | |
| RID, repository ID | RID | Radicle identifier. | Not translated. |
| fallback | alternativa (badge "ALTERNATIVA") | No developer source checked. | Kept from the existing file. |
| pinned | fixado | VS Code pt-BR: "Fixados". | |
| featured | Destaques | No direct source. | Kept from the existing file. |
| open / closed / merged / draft / archived | aberto / fechado / merge aplicado / rascunho / arquivado | Gitea pt-BR: "Aberto", "Fechado", "Merge aplicado", "Rascunho", "Arquivado". | Only "open" appears in Radar today. |
| search | pesquisa, pesquisar | VS Code pt-BR uses "Pesquisar/Pesquisa" far more than "Buscar" (about 150 strings to 30); Gitea pt-BR: "Pesquisar…". | The file mixed "busca" and "pesquisa"; now "pesquisa" everywhere. |
| filter | filtrar | Common usage. | |
| sort | ordenar | Gitea pt-BR: "Ordenação". | |
| save, saved | salvar, salvo | Common Brazilian usage. | Portugal says "guardar". |
| copy | copiar | Common usage. | |
| link | link | Common Brazilian usage. | |
| log | log | VS Code pt-BR: "Abrir Pasta de Logs", "Mostrar Logs". | Changed from "registro". |
| settings | Configurações | VS Code pt-BR: "Configurações". | |
| theme | tema | Common usage. | |
| keyboard shortcuts | atalhos de teclado | VS Code pt-BR: "Atalhos de Teclado". | |
| new version, update | nova versão, atualizado | Common usage. | |
| peer-to-peer | ponto a ponto | No source checked for this word. | Kept from the existing file. |
