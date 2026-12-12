# Glossary: Spanish (`es`)

This list fixes how Radar names each technical word in `locales/es.json`, so later strings use the same word. Each choice comes from the words Spanish-speaking developers already see in Git, the code forges, BitTorrent clients and developer communities. Radar has one neutral `es` locale for Spain and Latin America, so where the two differ Radar picks the word both understand (for example "Configuración", "equipo").

Researched on 2026-12-12.

| English term | Term used in Radar | What developers use and where it was seen | Notes |
| --- | --- | --- | --- |
| repository, repo | repositorio, repo | repositorio: Git's Spanish translation ([po/es.po](https://github.com/git/git/blob/master/po/es.po)), [Pro Git en español](https://git-scm.com/book/es/v2/Git-en-entornos-distribuidos-Contribuyendo-a-un-Proyecto), [GitHub Docs](https://docs.github.com/es/issues/tracking-your-work-with-issues/about-issues), Gitea (`locale_es-ES.json`). | "Repo" is the usual short form in speech and is kept where the English uses it (navigation, filters). |
| issue | issue (masculine: "el issue", "issues abiertos") | Kept in English: [OpenTelemetry's Spanish docs](https://opentelemetry.io/es/docs/contributing/issues/) ("Solucionar un issue existente"). Translated, but unevenly: GitHub Docs mixes "problemas", "incidencias" and "propuestas" on one page; Gitea says "Incidencias". | The forges don't agree on a Spanish word, and developers in Spain and Latin America write "issue". Kept in English, like "pull request". |
| patch | parche | parche: Git's Spanish translation ("El parche está vacío."), Pro Git en español ("enviar parches"). | A Radicle patch plays the part of a pull request, but Radicle calls it a patch, and Git's Spanish word for patch is settled. |
| seed, "N seeds" | semilla ("{n} semillas"), nodo semilla | qBittorrent's Spanish translation ([qbittorrent_es.ts](https://github.com/qbittorrent/qBittorrent/blob/master/src/lang/qbittorrent_es.ts)): "Seeds" is "Semillas". | Radicle took "seed" from BitTorrent, and Spanish BitTorrent users already see "Semillas" as a column. The full form "nodo semilla" is used where the sentence needs it. |
| seeders (sort key), most seeded | Semillas; "con más semillas" | qBittorrent: "Seeders" is also "Semillas". Transmission's Spanish translation ([po/es.po](https://github.com/transmission/transmission/blob/main/po/es.po)) uses "sembradores". | "Más sembrados" read like farming and used a second word for the same thing. "Con más semillas" uses the same noun as the count and the sort. |
| seeding, to seed | sembrar | qBittorrent: "Seeding" is "Sembrando". Transmission: "Sembrando a {active_count} de {connected_count} pares conectados". | Used in the welcome text ("los equipos que los siembran"). |
| node | nodo | [Platzi, Bitcoin para desarrolladores](https://platzi.com/cursos/bitcoin-developers/la-arquitectura-de-una-red-p2p/): "Todos los nodos son pares entre sí." | |
| peer, peer-to-peer network | par, red entre pares | Platzi: "redes entre pares o redes Peer-to-Peer (P2P)"; Transmission: "pares conectados"; qBittorrent: "Peers" is "Pares". | |
| clone | clonar | Pro Git en español ("John clona el repositorio"), Gitea ("Clonar este repositorio"). | |
| commit | commit | Kept in English by Git's Spanish translation ("No es posible realizar un commit…", "Aún no hay commits en la rama"). Pro Git and GitHub Docs translate it as "confirmación". | "Confirmación" is rare outside translated docs; Git itself keeps "commit". |
| branch | rama | Git's Spanish translation, Pro Git, Gitea ("Rama por defecto"). | Not in the current strings; listed for later ones. |
| head | Head (kept in English) | Git's Spanish translation keeps HEAD ("¡HEAD no encontrado dentro de refs/heads!"). | |
| delegate | delegado | Plain Spanish word, also used for delegates in DPoS blockchains. | Radicle's delegates are the people whose signatures make up a repository. |
| RID, repository ID | RID | Radicle's own identifier. | |
| README | README | Kept everywhere. | |
| open / closed / merged / draft / archived | abierto / cerrado / fusionado / borrador / archivado | Gitea: "Abierta", "Cerrada", "Fusionado", "Borrador", "Archivado". | Masculine with "issue" and "parche". |
| fallback | alternativa | General word; no forge term. | |
| pinned | anclado | Gitea ("anclado este %s"), GitHub Docs ("anclar"). | The old "Orden fijado" read as "fixed order". |
| featured | destacados | Standard. | |
| search, filter, sort | buscar, filtrar, ordenar | Standard. | |
| save, saved | guardar, guardados | Standard. | |
| copy, link | copiar, enlace | Standard. "Link" is common in Latin America, but "enlace" is understood everywhere. | |
| log | registro | Standard. | |
| settings | configuración | Gitea's Spain Spanish ("Configuración"). | Spain's phones say "Ajustes"; Latin America says "Configuración". "Configuración" is what desktop software uses in both. |
| theme | tema | Standard. | |
| keyboard shortcut | atajo de teclado | Common usage in both regions. | Microsoft says "métodos abreviados", which developers rarely use. |
| new version, update | versión nueva, ya está disponible | Standard. | The old "Ya salió" is colloquial and more Latin American. |
| computer | equipo | Neutral between "ordenador" (Spain) and "computadora" (Latin America). | |
| fetch | fetch | Git's Spanish translation keeps it. Pro Git says "buscar". | Not in the current strings; listed for later ones. |
