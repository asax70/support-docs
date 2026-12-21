---
title: 内容仓库规范
description: 在 GitHub 上按数据库组织 Markdown 内容并自动发布 Release。
category: 开发者
updated: 2026-12-22
---

一个或多个数据库可以共用一个 GitHub 项目（内容仓库），每个数据库使用独立的 `libraries/<id>/content/` 目录。内容仓库只需要放 Markdown 文档和文档引用的资源文件。不要把客户端代码、构建产物和私钥放进去。正文中的本地图片会从内容目录按需读取并在阅读页显示（支持点击灯箱预览），外部图片按原地址懒加载；抓取 Google 文档时内嵌图片仍以 `*[图片]*` 占位文本保留。

## 目录结构

每个数据库的文档统一放在项目中的一个大目录下：

```
local-docs/
  libraries/
    <library-id>/
      content/
        getting-started.md
        guides/
          chinese-search.md
        assets/
          screenshot.png
  libraries.json
```

客户端侧每个数据库的索引文件位于 `libraries/<library-id>/docs.db`，由客户端本地生成，不需要提交到仓库。`libraries.json` 注册数据库 ID、名称、描述和 manifest 来源，客户端可以通过界面新建、修改或删除这些注册条目（对应 `/api/libraries`、`/api/libraries/update`、`/api/libraries/delete`）。Windows 桌面端与 Android APK 共用 Tauri 2 + Rust 核心（`src-tauri/`）和 `web/` 前端，并实现与 Python 服务端相同的数据库表结构、CJK 二元组分词（`cjk-bigram-v1`）与 bm25 权重，因此任意一端生成的预构建 `docs.db` 都可以被其他端直接校验和使用。

Android 工程位于 `src-tauri/gen/android/`，由 `tauri android init` 生成，包名为 `com.supportdocs.desktop`，最低支持 Android 7.0（API 24）。移动端数据目录通过 Tauri 的 `app_local_data_dir()` 定位到应用私有目录；首次启动会把打包进二进制的 `dist/manifest.json`、`dist/docs-bundle.zip` 和 `dist/docs.db` 写入私有目录，解包示例库并安装预构建索引。Android 目标使用 rustls 访问 HTTPS 更新源，不依赖系统 OpenSSL。使用项目根目录的 `package_android.ps1` 可一键交叉编译 arm64-v8a Release 库、组装 Gradle APK 并签名，产物输出到 `release/`。

推荐每个文件的 frontmatter 至少包含 `title`、`description`、`category`、`updated` 四个字段。文件名使用小写英文和连字符，方便在 URL 和索引里定位。

## 渲染与内容校验

正文由 Rust 与 Python 两端使用同一套规则渲染为安全 HTML：支持基础 Markdown、表格列对齐、嵌套列表、任务列表、提示块（`[!NOTE]` 等）、脚注、文档间相对链接，以及代码块语言标签与前端语法高亮。本地图片使用相对路径引用，由 `/api/asset?library=<id>&path=<相对路径>` 按需读取（仅允许当前数据库 `content/` 目录内的图片，单文件上限 25 MB），不会写入索引。

仓库提供 `validate.py` 做发布前自检：检查注册表、frontmatter 推荐字段、本地图片引用是否存在且路径合法、文档间链接目标等。它目前输出错误和警告，不会修改文件：

```bash
python validate.py
python validate.py --json
```

## 打包发布

仓库内置的 GitHub Actions 工作流会在推送到 `main` 或手动运行 `workflow_dispatch` 时先运行内容校验，再为默认数据库分别打包：

```bash
python validate.py
# 支持文档（本地内置库）
python pack.py --content libraries/local-docs/content --out dist --version main-<run_number>
# 相关规定（可选下载库）
python pack.py --content libraries/regulations/content --out dist-regulations --prefix regulations --version main-<run_number>
```

产物包括 `manifest.json`、`docs-bundle.zip` 和 `docs.db` 预构建索引（带 `--prefix regulations` 时文件名分别为 `regulations-manifest.json`、`regulations-docs-bundle.zip`、`regulations-docs.db`，manifest 内的 `bundle.file` 与 `index.file` 也会同步带前缀），并创建一个 Release 上传两组共六个文件。客户端把对应库的 manifest 地址填到该数据库的 `manifest` 中即可：

```
# 支持文档
https://github.com/<owner>/<repo>/releases/latest/download/manifest.json
# 相关规定
https://github.com/<owner>/<repo>/releases/latest/download/regulations-manifest.json
```

同一个 GitHub 仓库可以存放多个数据库的 `libraries/<id>/content/`；每个库独立打包、独立生成 manifest，资产名用 `--prefix` 区分。远程 manifest 对应的数据库视为可选下载库：桌面打包脚本不会把该库的源内容打进便携包，客户端首次打开时显示 0 篇文档，用户点击“检查更新”后再下载内容与预构建索引。

客户端不需要调用 GitHub API，也就不会受到每小时 60 次的未登录限流影响。`docs.db` 是预构建的 SQLite FTS5 索引，客户端校验后会直接安装；旧 manifest 没有 `index` 字段时仍会自动回退到本地重建索引。

## 抓取 Google 文档

如果数据库内容来自指定的 Google 文档，在仓库根目录的 `sources.json` 的 `documents` 中逐条填写文档链接、目标数据库 `library` 和输出 `path`。在 Actions 中手动运行 **Import specified Google Docs**（只有 `workflow_dispatch`，没有默认定时触发），并配置以下 Secrets：

- Google：`GOOGLE_SERVICE_ACCOUNT_JSON`、`GOOGLE_ACCESS_TOKEN` 或 `GOOGLE_API_KEY`

手动运行后导入脚本只抓取 `sources.json` 中列出的文档并提交到 `libraries/<library-id>/content/`，随后由发布工作流生成新的 Release。凭证只保存在 GitHub Secrets 或本地环境变量中，不进入客户端。当前仅支持 Google 文档来源。

## 客户端直接抓取 Google 文档

除维护者批量导入外，桌面端与 Android 客户端也可以在“管理数据库 → 从 Google 文档抓取”中粘贴公开分享链接，由客户端直接调用 Google 的公开 Markdown 导出端点：

```
https://docs.google.com/document/d/<文档ID>/export?format=md
```

这条路线无需 Google 账号或 API 凭证，但只适用于已设置为“知道链接的任何人可查看”的文档，不支持已发布到 Web 的 `/document/d/e/...` 链接。客户端会把导出的 Markdown 中的 base64 图片定义清理为 `*[图片]*` 占位符，限制导出内容不超过 20 MB，写入带 `title/category/description/updated/source/source_id/source_url` frontmatter 的 Markdown 文件，并记录到内容目录的 `.client-imports.json`。manifest 检查更新替换内容目录时，`sync` 会按这份记录保留本地抓取文档；打包脚本不会把 `.client-imports.json` 和已抓取文档纳入发布内容。API 为 `POST /api/import/gdocs?library=<id>`（body：`{url, category?, title?, path?}`），Rust 与 Python 两端实现一致；桌面端 Rust 端启用了 reqwest 的 `system-proxy` 以沿用 Windows 系统代理。

## 版本号规则

`contentVersion` 建议使用日期加序号或内容标识，例如 `2026.12.20-support-docs-10`，每次发布必须递增。客户端先比较版本号是否相等；版本号相同时还会校验本地文件列表和哈希是否与 manifest 一致，不需要解析版本号大小。

如果 manifest 结构发生不兼容变化，要提升 `schemaVersion`。旧客户端遇到不认识的 `schemaVersion` 会拒绝更新并提示升级应用。