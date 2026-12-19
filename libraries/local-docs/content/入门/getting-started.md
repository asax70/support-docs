---
title: 快速开始
description: 启动桌面便携版或本地服务、新建数据库、导入内容并开始搜索。
category: 入门
updated: 2026-12-20
---

支持文档是一个“内容留在本地、搜索也在本地完成”的文档工具。它提供 **Windows 桌面便携版**（解压即用）、**Android APK**（arm64-v8a）和供开发、维护使用的 Python 本地服务端，三者共用同一套前端、内容格式和全文搜索规则。每个数据库对应 `libraries/<数据库 ID>/` 下的一个独立目录，拥有自己的文档、索引和更新源。

## 桌面便携版

把 `SupportDocs-Windows-x64-portable.zip` 解压到任意可写目录，双击其中的 `support-docs.exe` 即可启动，不需要联网安装运行时（系统需已安装 WebView2，Windows 10/11 一般自带）。

桌面端的数据目录就是 exe 所在目录：`libraries.json` 保存数据库注册表，`libraries/<id>/content/` 保存 Markdown 文档，`libraries/<id>/docs.db` 保存 SQLite FTS5 索引，`dist/` 保存示例库的本地更新源。移动或备份时整个文件夹一起复制即可；如需把数据放到别处，可设置环境变量 `LOCALDOCS_DATA_DIR`。搜索、新建数据库、检查更新、主题切换和自动更新开关的行为与下面描述的 Python 服务端一致。

## Android APK

把 `SupportDocs-Android-arm64-v1.0.0.apk` 传到 Android 7.0 及以上（arm64-v8a）手机，点击安装并允许“安装未知来源应用”即可，不需要安装 Python 或 Node。

首次启动时，应用会在自己的私有数据目录中解包内置的“支持文档”示例库并安装预构建索引，随后就能离线阅读和搜索。Android 端的数据保存在应用私有目录（`libraries.json`、`libraries/`、`dist/` 的结构与桌面端一致），其他应用无法直接访问；卸载应用会清除这些数据，更新或重装前请注意备份。新建数据库、填写 GitHub Release 更新源 manifest、按数据库手动检查更新、三套主题和搜索方式都与桌面端一致；自动更新开关同样默认关闭。

## Python 服务端（开发与维护）

在项目目录执行 `python main.py`，然后在浏览器打开 `http://127.0.0.1:8765`。服务启动时会读取 `libraries.json` 中的数据库注册表，为每个数据库扫描 `libraries/<id>/content/` 下的 Markdown 文件，把新增或修改过的文档同步进 `libraries/<id>/docs.db` 的 SQLite FTS5 全文索引；桌面端启动时也会做同样的本地索引同步。

已有的索引会保留，只对发生变化的文件重建。

## 新建数据库

侧栏“数据库”下拉框右侧有一个 `+` 按钮，点击后填写：

- **数据库 ID**：必填，同时作为目录名，只能包含字母、数字、`-` 和 `_`，且不能与已有数据库重复。
- **显示名称**：必填，会显示在下拉框和首页标题中。
- **描述（可选）**：显示在数据库首页。
- **更新源 manifest（可选）**：GitHub Release 的 `manifest.json` 地址，或项目内的相对路径；留空表示暂时只使用本地内容。

创建成功后，服务会自动生成 `libraries/<id>/content/` 空目录和 `libraries/<id>/docs.db`，把配置写入 `libraries.json`，并自动切换到新数据库。也可以手动编辑 `libraries.json` 后重启服务来新增数据库。

## 导入自己的文档

把 Markdown 文件放进当前数据库的 `libraries/<id>/content/` 目录即可，支持子目录。文件可以带 frontmatter，用来说明标题、描述、分类和更新时间：

```markdown
---
title: 快速开始
description: 一句话介绍
category: 入门
updated: 2026-12-19
---
```

如果不写 frontmatter，标题会从一级标题读取，再没有就用文件名代替。

## 抓取指定飞书 / Google 文档

维护者可以在 `sources.json` 的 `documents` 数组中填写要抓取的文档链接和输出路径，配置对应凭证后运行：

```bash
python import_docs.py --list
python import_docs.py
```

它只会抓取明确列出的文档，并转成 Markdown 写入对应数据库的 `content/` 目录。最终用户仍然只通过“检查更新”下载打包好的内容，不需要登录飞书或 Google。

## 打开搜索

按 `Ctrl+K`（macOS 上为 `Cmd+K`）或点击页面右上角的“搜索”按钮，输入关键词即可在当前数据库中看到按文档分组的结果、小节子结果和带高亮的摘要。手机上没有键盘时，点右上角“搜索”按钮（放大镜图标）或先点左上角菜单展开侧栏即可操作。