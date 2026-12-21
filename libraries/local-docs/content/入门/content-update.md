---
title: 下载与更新数据库
description: 每个数据库独立配置更新源，按数据库检查更新；自动更新默认关闭。
category: 入门
updated: 2026-12-22
---

每个数据库对应一个独立的更新源：GitHub 项目（或内容仓库）由 GitHub Actions 打包成 Release 资产，包含 `manifest.json` 清单、`docs-bundle.zip` 文档压缩包和 `docs.db` 预构建索引。客户端只负责下载和校验，不在线查询。Windows 桌面便携版、Android APK 与 Python 服务端使用相同的 manifest 格式、目录结构和校验规则。

从 v1.3.0 起，客户端默认注册“支持文档”和“相关规定”两个数据库。“支持文档”随桌面便携包与 Android 安装包内置，离线即可使用；“相关规定”不内置内容，更新源指向发布页的 `regulations-manifest.json`，在数据库下拉框选择“相关规定”后点击右上角“检查更新”即可按需下载，未下载时文档数为 0，不影响其他数据库。相关 Release 资产包括 `regulations-manifest.json`、`regulations-docs-bundle.zip` 与 `regulations-docs.db`。

在 Android 上，`libraries.json`、`libraries/<id>/` 和 `dist/` 都位于应用私有目录中；内置示例库会在首次启动时自动解包，之后新建数据库时填写的 GitHub Release manifest 地址同样可以检查更新。Android 端不支持直接编辑私有目录里的文件，建议通过界面新建数据库并填写更新源，或通过 adb 备份/恢复整个应用数据。

## 配置更新源

新建数据库时可以在“更新源 manifest”中填写地址；已有数据库则点击侧栏数据库选择框旁的 `⚙` 打开“管理数据库”，在“更新源 manifest”中填写地址并点击“保存修改”。保存后“检查更新”按钮会立即可用，无需重启应用或手动编辑文件。

manifest 可以填写 GitHub Release 的 https 地址，例如：

```
https://github.com/<owner>/<repo>/releases/latest/download/manifest.json
```

也可以填项目内的相对路径，例如 `dist/manifest.json`；留空并保存表示清除更新源，该数据库只使用本地内容，不会参与自动更新。对应的注册表条目结构如下：

```json
{
  "id": "my-docs",
  "name": "我的文档库",
  "description": "一句话介绍",
  "manifest": "https://github.com/<owner>/<repo>/releases/latest/download/manifest.json"
}
```

## 按数据库检查更新

点击页面右上角的“检查更新”，或在“管理数据库”中点击“检查更新”，只会读取该数据库自己的 manifest。更新菜单里未配置更新源的数据库会显示“未配置更新源”且不可点击，可以先到数据库旁的 ⚙ 中补上更新源。

- `contentVersion` 和该库的 `.content-version` 一致，且本地文件列表与哈希都与 manifest 一致时，提示已是最新，不会重复下载。
- 版本不一致，或本地文件被增删改、与 manifest 不一致时，只下载并替换该数据库的 `libraries/<id>/content/` 目录，其他数据库不受影响。
- 通过“管理数据库 → 从 Google 文档抓取”导入的本地文档记录在 `content/.client-imports.json` 中。检查更新替换内容目录时会保留这些本地导入文档并重新纳入索引；与 manifest 文件同名的路径以 manifest 为准。

## 自动更新开关

“检查更新”菜单顶部有一个“自动更新”开关，**默认关闭**：

- 关闭时：前端和服务端都不会在后台检查或下载，任何数据库的每次更新都必须手动点击。
- 打开后：客户端会记住开关状态（桌面端和 Android 均保存在 WebView 的 localStorage），在启动时及每 30 分钟检查并更新所有已配置更新源的数据库。
- 服务端本身没有任何后台定时任务。

## 下载与校验

需要下载时，客户端把压缩包下载到临时目录，计算 SHA-256 并与 manifest 中记录的值比对，再逐个校验包内文件的数量与哈希。如果 manifest 里包含预构建索引（`index` 字段），客户端会下载 `docs.db`、校验其 SHA-256，并检查 SQLite 完整性、分词器版本、内容版本、文档列表与数量；任何一步失败都会放弃预构建索引并自动回退到本地重建，内容更新本身不受影响。

## 预构建索引与回退

打包脚本 `pack.py` 会同时生成 `docs-bundle.zip`、`docs.db` 和 `manifest.json`。`manifest.json` 的 `index` 字段记录 `docs.db` 的哈希、大小、分词器、文档数和小节数。

- 内容更新或首次同步时，安装校验通过的预构建索引，启动后无需重新分词建索引。
- 本地还没有索引、索引版本不一致或 `docs.db` 缺失时，检查更新会尝试从 manifest 恢复预构建索引。
- 预构建索引下载失败、哈希不符、结构损坏或与分词器版本不兼容时，客户端继续使用本地增量重建，不阻断内容更新。
- 本地手动修改文档后，本地索引仍会按文件变化增量重建。

## 原子切换

校验通过后，压缩包先解压到一个新的临时目录，建好内容后再整体替换该数据库的 `content/` 目录，最后删除旧备份并只重建该数据库的全文索引。这样即使更新中途断网或断电，也不会留下删了一半的文档。

## 离线可用

文档一旦下载到本地，之后无论是否联网都可以搜索和阅读。关闭自动更新开关时，不会在后台替换内容；开启后更新的数据库也仍然只使用本地索引。