# Glossary: Simplified Chinese (`zh`)

This list fixes how Radar names each technical word in `locales/zh.json`, so later strings use the same word. Each choice comes from the words Chinese developers already see in Git, the big code forges and the Radicle material written in Chinese. Where those sources disagree, Radar follows Git's own Chinese translation and the mainland forges (Gitee, Gitea, GitLab's Chinese edition), because `zh` is Simplified Chinese for readers in mainland China. Taiwan's usage is noted where it differs, for a future `zh-TW`.

Researched on 2026-12-12.

| English term | Term used in Radar | What developers use and where it was seen | Notes |
| --- | --- | --- | --- |
| repository, repo | 仓库 | 仓库: Git's own translation glossary ([po/zh_CN.po](https://github.com/git/git/blob/master/po/zh_CN.po)), [Pro Git 中文版](https://git-scm.com/book/zh/v2/%E5%88%86%E5%B8%83%E5%BC%8F-Git-%E5%90%91%E4%B8%80%E4%B8%AA%E9%A1%B9%E7%9B%AE%E8%B4%A1%E7%8C%AE), [Gitee](https://gitee.com/summeriver13/issue/wikis), Gitea (`locale_zh-CN.json`), the [SegmentFault article on Radicle](https://segmentfault.com/p/1210000047062810). GitHub's Chinese docs use 存储库 ([关于问题](https://docs.github.com/zh/issues/tracking-your-work-with-issues/about-issues)). | 仓库 is what developers say and what every Chinese forge shows; 存储库 is GitHub's doc style. Taiwan: 版本庫 (Git [po/zh_TW.po](https://github.com/git/git/blob/master/po/zh_TW.po)). "Repo" has no separate short form; 仓库 for both. |
| issue | 议题 | 议题: [GitLab 中文文档](https://docs.gitlab.cn/docs/jh/user/project/issues/) (page title "议题"), GitHub's Chinese docs (mixes 议题 and 问题), the [iq.wiki Radicle page](https://iq.wiki/zh/wiki/radicle) ("议题（issues）"). Gitea says 工单; Gitee keeps the English "Issues". | In talk, many developers say "提 issue". 议题 is the word the Chinese editions of GitHub and GitLab settled on, so it reads as the forge term rather than a loose translation. 问题 is avoided: it also means "problem" and "question". |
| patch | 补丁 | 补丁: Git glossary (`patch | 补丁`), Pro Git 中文版 ("提交补丁"), iq.wiki Radicle page ("补丁（patches）"). | A Radicle patch plays the part of a pull request; Radicle itself calls it a patch, and 补丁 is Git's word for it. Taiwan: 修補檔 (Git zh_TW). |
| seed, seed node, "N seeds" | 种子节点 | 种子节点: SegmentFault article on Radicle ("40 多个种子节点"), iq.wiki Radicle page ("种子节点"). | Never 种子 alone: in BitTorrent Chinese 种子 is the torrent file itself (Transmission: "种子任务"). qBittorrent's Chinese ([qbittorrent_zh_CN.ts](https://github.com/qbittorrent/qBittorrent/blob/master/src/lang/qbittorrent_zh_CN.ts)) labels the Seeds column 做种数, but Radicle's Chinese articles name the hosts 种子节点. So counts are "{n} 个种子节点" and "Most seeded" is 种子节点最多, one noun everywhere. |
| seeder, seeders (sort) | 种子节点数 (as a sort key) | Same sources as seed. | In Radar a seeder is a seed node that hosts the repository, so the sort reads "number of seed nodes". |
| seeding, to seed | 做种 | 做种: Transmission's Chinese translation ([po/zh_CN.po](https://github.com/transmission/transmission/blob/main/po/zh_CN.po): "一直做种", "做种限制"), qBittorrent ("Seeding" is 做种). iq.wiki uses 播种, which neither BitTorrent client uses. | Used in the welcome text ("为它们做种的电脑"). |
| node | 节点 | 节点: SegmentFault and iq.wiki Radicle articles, Transmission ("连接的节点"). | |
| peer-to-peer network | 点对点网络 | 点对点: SegmentFault article ("点对点协议"), iq.wiki ("点对点 (P2P)"). | |
| clone | 克隆 | 克隆: Git glossary, Pro Git 中文版, Gitea ("克隆当前仓库"). | Taiwan: 拓製 (Git zh_TW). |
| commit | 提交 | 提交: Git glossary (`commit | 提交`), Pro Git 中文版, Gitea ("推送提交"). | Same in Taiwan (Git zh_TW "提交物件"). |
| branch | 分支 | 分支: Git glossary, Pro Git 中文版, Gitea. | Not in the current strings; listed for later ones. |
| head | Head (kept in English) | Git keeps HEAD: "HEAD（头指针，亦即当前分支）" in the Git glossary; Taiwan "HEAD 指標". | Radar's "Head" is the commit at the tip of the default branch. Git's own Chinese keeps the English word, so Radar does too. |
| delegate | Delegate (kept in English) | No settled Chinese term. For the similar role in DPoS chains, Chinese pages use 委托人, 代表 and 见证人 for the same thing ([iq.wiki DPoS](https://www.iq.wiki/zh/wiki/delegated-proof-of-stake-dpos)). | The old 委托人 means the person who hands work to someone else, the opposite of a delegate. Radicle's `rad` tool prints "delegate", so the English word is what users will meet. Change this if a Chinese Radicle source settles a term. |
| RID, repository ID | RID | Radicle's own identifier; no translation exists. | |
| README | README | Kept in every Chinese forge and article. | |
| open (issue) / open (patch) | 开启中 | Gitea: "开启中" / "已关闭" / "已合并". | The old 未合并补丁 ("unmerged patches") also counted closed and archived patches; 开启中 says "open". |
| closed / merged / draft / archived | 已关闭 / 已合并 / 草稿 / 已归档 | Gitea: "已关闭", "已合并", "草稿", "该仓库已被归档". | Not in the current strings; listed for later ones. |
| fallback | 备用 (备用节点) | General word; no forge term. | |
| pinned, featured | 置顶, 精选 | 置顶: Gitea ("于 %s 置顶"). 精选 is the usual app-store and site word for "featured". | |
| search, filter, sort | 搜索, 筛选, 排序 | Standard UI words. | |
| save, saved | 保存, 已保存 | Standard UI words. | |
| copy, link | 复制, 链接 | Standard UI words. | |
| log | 日志 | Standard. | |
| settings, theme | 设置, 主题 | 设置: Gitea. | |
| keyboard shortcut | 键盘快捷键 | Standard. | |
| new version, update | 新版本, 已发布 | Standard. | |
| fetch | 获取 | Git glossary (`fetch | 获取`); Pro Git uses 抓取. | Not in the current strings; listed for later ones. |
