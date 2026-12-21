# 支持文档（local-docs）

一个“内容在本地、搜索也在本地”的文档工具：**Windows 桌面便携版**与 **Android APK**（Tauri 2 + Rust + 原生 SQLite FTS5）以及用于开发/维护的 Python 标准库服务端共用同一套 `web/` 前端和检索规则。前端交互参考 Starlight 文档站的 Ctrl+K 搜索面板，支持道馆 / Codex / Gemini 三套主题。

当前版本：**1.3.0**。GitHub 仓库：<https://github.com/asax70/support-docs>（Releases 提供打包好的桌面便携版、Android APK 以及“相关规定”可选内容包）。

## 快速开始

克隆源码：

```powershell
git clone https://github.com/asax70/support-docs.git
```

### 桌面便携版

解压 `release/SupportDocs-Windows-x64-portable.zip` 到任意可写目录，双击 `support-docs.exe` 即可使用，无需安装 Python 或 Node。数据目录就是 exe 所在目录，包含 `libraries.json`、`libraries/` 和 `dist/`；设置 `LOCALDOCS_DATA_DIR` 可覆盖数据目录。默认注册“支持文档”和“相关规定”两个数据库：支持文档随包内置，相关规定为可选下载库（在数据库下拉框选中它后点击右上角“检查更新”下载，不下载不影响使用）。

从源码构建与打包：

```powershell
cd src-tauri
cargo build --release --features custom-protocol
cd ..
powershell -ExecutionPolicy Bypass -File .\package_desktop.ps1
```

### Android APK

将 `release/SupportDocs-Android-arm64-v1.3.0.apk` 传到 Android 7.0+（arm64-v8a）手机安装即可。首次启动会在应用私有目录解包内置的“支持文档”示例库并安装预构建索引，之后可离线搜索和阅读；默认同时注册“相关规定”可选下载库，选择该库后点击“检查更新”即可从 GitHub Release 下载。新建数据库、填写 GitHub Release 更新源、手动检查更新、从 Google 文档抓取和主题切换与桌面端一致。应用使用 rustls 访问 HTTPS，更新源无需额外 TLS 动态库。

本机已配置 Android SDK 37、Build-Tools 37.0.0、NDK 29.0.13846066、JDK 21 与 Rust 四个 Android 目标。重新构建 APK：

```powershell
powershell -ExecutionPolicy Bypass -File .\package_android.ps1
```

脚本会交叉编译 arm64-v8a Release 库、写入 `src-tauri/gen/android/app/src/main/jniLibs/arm64-v8a/`、调用 Gradle 组装 Release APK、zipalign 并用 `src-tauri/gen/android/keystore.properties` 指向的本地密钥签名，最终输出到 `release/`。发布密钥默认位于 `%USERPROFILE%\.android\supportdocs-release.keystore`，不要提交到仓库。若 `gen/android/` 被删除，先运行 `tauri android init --ci --skip-targets-install` 重新生成，并恢复 `app/src/main/res/mipmap-*` 与 `values/ic_launcher_background.xml` 图标资源；Tauri CLI 2.13.1 在这台 Windows 上的自动符号链接步骤会报 `os error 2`，因此脚本绕过 CLI 的 Gradle 阶段，直接调用 `gradlew`。

### Python 服务端（开发与维护）

```bash
cd local-docs
python main.py
# 浏览器打开 http://127.0.0.1:8765
```

启动时会读取 `libraries.json` 中的数据库列表，对每个库分别扫描 `libraries/<id>/content/` 下的 Markdown 并增量写入 `libraries/<id>/docs.db`（桌面端启动流程相同）。侧栏左上角可切换数据库，旁边的 `+` 新建数据库、`⚙` 打开“管理数据库”（编辑名称/描述/更新源、检查更新、重建索引、删除数据库）；顶栏“检查更新”可单独选择某个数据库更新。按 `Ctrl+K`（或 `/`）打开搜索。

## 功能

- **Ctrl+K 搜索对话框**：280ms 防抖、`AbortController` 取消旧请求、`↑↓` 选择、`Enter` 打开、点击子结果跳转到对应小节
- **中文全文检索**：汉字按相邻两字切二元组、英文按小写单词切分，入库与查询使用同一套规则；FTS5 + bm25 排序（标题 8、小节标题 4、正文 1）
- **文档 + 小节两级结果**：命中按文档分组，主摘要 + 最多 3 条小节子结果，带 `<mark>` 高亮
- **文档阅读页（富内容渲染）**：Rust 与 Python 两端输出逐字节一致的安全 HTML，支持标题/锚点/TOC、段落、嵌套列表、任务列表、表格（含对齐）、引用、删除线、反斜杠转义、自动链接、提示块（`> [!NOTE]` / `TIP` / `IMPORTANT` / `WARNING` / `CAUTION` / `INFO`，支持自定义标题）、行内与围栏代码块；脚注、图片与同库文档相对链接（Markdown 相对路径、同页 `#anchor`）会转为前端可处理的链接
- **图片、代码块与离线阅读增强**：本地图片通过 `GET /api/asset` 安全读取（限定当前库 `content/` 内的 png/jpg/jpeg/gif/webp/svg/bmp/ico/avif，单文件 ≤ 25 MB），外部图片带 `no-referrer` 加载并支持失败占位，点击图片打开灯箱；围栏代码块显示语言栏和复制按钮，前端提供离线轻量语法高亮（Python/JS/TS/Rust/JSON/Bash/SQL/C/C++/Java/Go/HTML/XML/CSS/YAML/TOML/Markdown 等）；文档间相对链接会在应用内跳转并定位到对应章节
- **内容校验**：`python validate.py [--content <目录>] [--json]` 检查 `libraries.json`、frontmatter 推荐字段、本地图片路径与文件是否存在、文档相对链接目标，以及图片/链接的越界和不安全协议，发布前可用于把关
- **下载/更新（按数据库）**：每个数据库在 `libraries.json` 里配置一个 manifest；点“检查更新”后选择具体数据库，读取它的 manifest 对比版本并校验本地文件哈希 → 必要时下载 bundle → SHA-256 校验（整包 + 逐文件 + 文件数）→ 解压到临时目录 → 原子替换该库的 `content/`；如果 manifest 带 `index` 字段，还会下载并校验预构建 `docs.db`（SQLite 完整性、分词器、版本、文档列表与数量），校验失败自动回退本地重建 → 只更新该库索引；失败保留旧版本
- **默认数据库与可选下载**：默认注册“支持文档”（随安装包内置）与“相关规定”（收录《中华人民共和国网络安全法》《互联网信息服务管理办法》《网络信息内容生态治理规定》等 17 部网信法规，以及《违规内容细则》，共 18 篇 / 125 小节）。相关规定使用远程 manifest，不随安装包附带内容，首次显示 0 篇文档；选中该库并在“检查更新”中手动下载后，即可离线全文搜索和阅读
- **数据库管理**：侧栏数据库选择框旁的 `⚙` 打开“管理数据库”弹窗，可查看各库文档数/内容版本/索引来源/更新源状态，修改已有数据库的名称、描述和更新源 manifest，单独检查更新、重建本地索引，或删除数据库（二次确认，并同时清理 `libraries/<id>/`；至少保留一个数据库）。单个库的索引损坏不会影响数据库列表加载，重建索引时会自动重建损坏的 `docs.db`
- **客户端抓取 Google 文档**：“管理数据库”中粘贴公开 Google 文档分享链接（需设置为“知道链接的任何人可查看”），可选填写分类与标题，客户端直接调用 Google 的 `export?format=md` 导出端点，清理 base64 图片为 `*[图片]*` 占位，写入带 frontmatter 的 Markdown 并立即重建索引；同一链接再次导入会更新原文档。本地抓取文档记录在 `content/.client-imports.json`，检查更新替换内容目录时会保留；桌面端自动沿用 Windows 系统代理，Android 使用当前网络。Rust 与 Python 服务端都提供 `POST /api/import/gdocs?library=<id>`

## 数据库注册表（libraries.json）

```json
{
  "libraries": [
    {
      "id": "local-docs",
      "name": "支持文档",
      "description": "支持文档的示例文档库",
      "manifest": "dist/manifest.json"
    },
    {
      "id": "regulations",
      "name": "相关规定",
      "description": "收录网络安全、网络信息内容治理、直播音视频、账号与未成年人保护等网信相关规定及违规内容细则。",
      "manifest": "https://github.com/asax70/support-docs/releases/latest/download/regulations-manifest.json"
    }
  ]
}
```

- 每个数据库使用 `libraries/<id>/content/` 这一个内容目录；同一个 GitHub 仓库可以存放多个数据库，各自独立打包并以 `--prefix` 区分 Release 资产名。
- `manifest` 可写相对项目根目录的路径（如 `dist/manifest.json`），也可以直接写 GitHub Release 的 https 地址；留空表示该库暂不配置更新源。`manifest` 为 `https://` 的数据库视为可选下载库：桌面便携包不会附带其内容，首次显示 0 篇文档，点击“检查更新”后再下载。
- 在界面侧栏“数据库”下拉框右侧点击 `+` 即可新建数据库：填写 ID、名称、描述和可选的 manifest，服务会自动创建 `libraries/<id>/content/` 与空索引 `docs.db`，写入 `libraries.json` 并切换过去。
- 点击 `+` 旁边的 `⚙` 可管理已有数据库：修改名称、描述或更新源 manifest，检查更新，重建本地索引，或删除数据库（同时删除 `libraries/<id>/` 目录；最后一个数据库不允许删除）。
- 也可以手动新增：在 `libraries/<新 id>/content/` 放入文档，再往 `libraries.json` 的 `libraries` 数组加一项，重启服务即可。

## 目录结构

```
local-docs/
  main.py             # HTTP 服务 + 多库 JSON API + 静态文件
  search_core.py      # 分词、Markdown 解析、FTS5 索引、搜索、片段高亮、富 Markdown 渲染
  assets.py           # 本地图片/文档链接路径归一化与安全资源加载
  validate.py         # 内容仓库校验：frontmatter、图片路径/存在性、文档链接目标与协议
  pack.py             # 把某个库的 content/ 打成 bundle + 预构建 docs.db + manifest.json（支持 --prefix）
  sync.py             # 从 manifest 下载并原子更新指定库的内容目录与预构建索引
  gdocs_client.py     # 客户端直接抓取公开 Google 文档（Markdown 导出、清理图片、记录本地导入）
  import_docs.py      # 按 sources.json 抓取指定 Google 文档并转成 Markdown（维护者批量导入）
  importers/          # Google Docs 来源适配与 Markdown 转换（纯标准库）
  sources.json        # 要抓取的指定文档列表（维护者填写）
  libraries.json      # 数据库注册表：库 id / 名称 / manifest 来源
  libraries/local-docs/content/  # 支持文档示例库（7 篇文档，随客户端内置）
  libraries/regulations/content/ # 相关规定可选下载库（17 部法规 + 违规内容细则，共 18 篇 / 125 小节，不随安装包附带内容）
  libraries/<id>/docs.db    # 该库的 SQLite 索引（git 忽略）
  web/                # 前端：index.html / app.js / style.css（桌面端与 Python 服务端共用；含图片水合/灯箱、代码高亮/复制、文档内链）
  src-tauri/          # Tauri 2 + Rust 桌面端/Android 共用核心（索引/搜索/渲染/资源/同步）、命令层与配置
  src-tauri/tests/    # Rust 黄金对比测试（对齐 Python search_core）、富内容渲染/资源 API 与同步/首启种子测试
  src-tauri/icons/    # 桌面图标与 Android 各密度启动图标（含 icon-source.png 源图）
  src-tauri/gen/android/  # Tauri 生成的 Android Gradle 工程（本地签名配置与构建产物均被忽略）
  package_desktop.ps1 # 构建 Windows 解压即用便携 zip，输出到 release/
  package_android.ps1 # 构建并签名 Android arm64-v8a APK，输出到 release/
  release/            # 便携版打包产物（git 忽略）
  dist/               # 支持文档打包产物（已提交到仓库，供 Rust include_bytes! 内嵌首启种子）
  .github/workflows/publish-content.yml  # 自动校验并发布两套内容资产到 Release
```

桌面端与 Android 端前端通过 `web/app.js` 中的 `api()` 统一适配：浏览器模式走 `fetch('/api/...')`，检测到 Tauri 注入的 `window.__TAURI__.core.invoke` 时改走单个 `api_request(method, path, body)` 命令，其余业务代码无需分叉。Android 端 `src-tauri/src/api.rs` 的 `resolve_app_data_root()` 将数据目录切到应用私有目录并执行首启示例库种子；桌面端仍保持 exe 目录 / `LOCALDOCS_DATA_DIR` 逻辑。

## API

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/libraries` | 列出所有数据库及其文档数、内容版本、`manifestSpec`、是否配置更新源；单个库索引损坏时该库会带 `indexError`，不影响整个列表 |
| POST | `/api/libraries` | 新建数据库（body：`{id, name, description, manifest}`），创建目录和空索引并写入注册表 |
| POST | `/api/libraries/update?library=<id>` | 修改已有数据库（body：`{name, description, manifest}`），不改数据库 ID 和文档目录 |
| POST | `/api/libraries/delete?library=<id>` | 删除数据库：从注册表移除并删除 `libraries/<id>/`；至少保留一个数据库 |
| GET | `/api/search?q=&limit=10&offset=0&library=<id>` | 在指定数据库（缺省第一个库）中搜索，返回按文档分组的结果 |
| GET | `/api/docs?library=<id>` | 指定数据库的文档列表 |
| GET | `/api/doc?path=...&library=<id>` | 单个文档渲染后的 HTML、目录与标题锚点信息（含图片占位、提示块、脚注、代码语言栏等） |
| GET | `/api/asset?path=...&library=<id>` | 安全读取指定库 `content/` 内的本地图片，返回 `{ok, library, path, mime, size, base64}`；越界、非图片或超限会被拒绝 |
| GET | `/api/status?library=<id>` | 索引统计、内容版本、是否配置更新源 |
| POST | `/api/update?library=<id>` | 只按该库配置的 manifest 检查并更新该库内容 |
| POST | `/api/import/gdocs?library=<id>` | 客户端抓取公开 Google 文档并导入指定库（body：`{url, category?, title?, path?}`），自动重建索引 |
| POST | `/api/reindex?library=<id>` | 只重建指定数据库的本地索引；`docs.db` 损坏时会先删除损坏文件再重建 |

## 测试下载/更新流程

```bash
# 0. 发布前校验所有默认数据库内容
python validate.py

# 1. 打包支持文档，生成 dist/manifest.json、docs-bundle.zip 与预构建 docs.db
python pack.py --content libraries/local-docs/content --out dist --version 2026.12.22-support-docs-13

# 1b. 打包相关规定（可选下载库），生成带 regulations- 前缀的资产
python pack.py --content libraries/regulations/content --out dist-regulations --prefix regulations --version 2026.12.22-regulations-2

# 2. 启动服务（默认读取 libraries.json；--manifest 可临时覆盖第一个库的更新源）
python main.py
# 或：python main.py --manifest dist/manifest.json

# 3. 页面点“检查更新”并选择数据库，或命令行直接调用：
curl -X POST "http://127.0.0.1:8765/api/update?library=local-docs"
curl -X POST "http://127.0.0.1:8765/api/update?library=regulations"
```

正式环境里把 `--manifest` 换成内容仓库的 Release 固定地址即可：

```
# 支持文档
https://github.com/<owner>/<repo>/releases/latest/download/manifest.json
# 相关规定
https://github.com/<owner>/<repo>/releases/latest/download/regulations-manifest.json
```

## 抓取 Google 文档

### 客户端直接抓取（最终用户）

在“管理数据库”下方“从 Google 文档抓取”区域粘贴公开分享链接（`https://docs.google.com/document/d/<文档ID>/edit`，也支持 Drive 文件链接或文档 ID），可选填写分类与标题后点击“抓取并导入”。客户端不需要 Google 凭证，只支持“知道链接的任何人可查看”的文档，不支持已发布到 Web 的 `/document/d/e/...` 链接。导出的 Markdown 中 base64 图片会清理为 `*[图片]*` 占位，内容上限 20 MB；导入后立即建立本地搜索索引，同一链接再次导入会更新原文件。桌面端 Rust 端启用 reqwest `system-proxy` 自动使用 Windows 系统代理；Python 开发服务端也读取系统/环境代理。本地抓取的文档由内容目录的 `.client-imports.json` 跟踪，检查更新时保留并重新纳入索引。

### 维护者批量导入

维护者可以在“发布前”把**明确指定的 Google 文档**批量抓成 Markdown 并随 Release 分发。最终用户不需要登录 Google，也不会在后台自动更新或抓取。

1. 复制示例配置并填写要抓取的文档链接：

```bash
copy sources.example.json sources.json   # 或直接在 sources.json 的 documents 中添加
```

```json
{
  "documents": [
    {
      "id": "gdocs-guide",
      "source": "gdocs",
      "url": "https://docs.google.com/document/d/xxxxxxxx/edit",
      "library": "local-docs",
      "path": "开发者/Google 文档.md",
      "category": "开发者"
    }
  ]
}
```

- `source`: 目前仅支持 `gdocs`；`url` 支持直接粘贴 Google 文档链接，也支持文档 id。
- `path`: 写到 `libraries/<library>/content/` 下的相对路径；省略时按 `分类/标题.md` 生成。
- 只会抓取 `documents` 中列出的文档，不扫空间、不扫目录。`enabled: false` 可暂时停用某条。

2. 配置凭证（环境变量，勿写进仓库）：

```powershell
# Google：服务账号 JSON（或 GOOGLE_ACCESS_TOKEN / 仅公开文档用 GOOGLE_API_KEY）
$env:GOOGLE_SERVICE_ACCOUNT_FILE = "credentials\google-service-account.json"
```

3. 抓取并写入内容目录：

```bash
python import_docs.py --list                  # 查看已配置的指定文档
python import_docs.py                         # 抓取全部启用的文档
python import_docs.py --only gdocs-guide      # 只抓某一篇
python import_docs.py --url https://docs.google.com/document/d/xxxx/edit --library local-docs --path "入门/临时.md"
python import_docs.py --dry-run               # 只抓取转换、不写文件
```

写入后的文档带 `title/category/source/source_id/source_url/source_revision` frontmatter。之后照常打包（`python pack.py --content libraries/local-docs/content --out dist`）并发布到 GitHub Release，客户端点“检查更新”即可下载。

如果希望在自己的 GitHub 仓库里手动触发抓取：把凭证配置为仓库 Secrets（`GOOGLE_ACCESS_TOKEN` 或 `GOOGLE_SERVICE_ACCOUNT_JSON` 或 `GOOGLE_API_KEY`），在 Actions 里手动运行 **Import specified Google Docs**（`workflow_dispatch`，没有默认定时触发）。它只抓取 `sources.json` 中列出的文档并提交内容，随后由 **Publish content bundle** 打包发布。

> 转换会保留标题层级（映射到 Markdown `##` 及以下，避免与文档标题冲突）、段落、粗斜体、链接、列表、代码块、引用、分割线与表格；图片和嵌入的表格/多维表格目前以占位提示，不会下载二进制附件。

## 自动更新开关

`web` 顶栏“检查更新”菜单内有一个“自动更新”开关，**默认关闭并保存在浏览器 localStorage**：

- 关闭时：服务端和前端都不会定时检查或下载，任何数据库的每次更新都必须由用户手动点击。
- 开启后：前端才会在启动时及每 30 分钟检查并更新所有已配置更新源的数据库。
- 服务端本身没有任何后台定时任务。

## 路线

1. ✅ 用 Tauri 2 + Rust 核心库（`src-tauri/`）封装同一套 `web/` 前端与 SQLite FTS5 访问，产出 Windows 解压即用便携版
2. ✅ 安卓端沿用同一 Rust 核心库封装 arm64-v8a APK，数据目录改为应用私有目录，首启内置示例库种子
3. 国内网络环境下为更新源增加镜像回退（jsDelivr / Cloudflare Pages / 对象存储）
4. 需要时把分词结果在 CI 预计算，客户端只做导入；再考虑语义检索
5. 安卓端后续可选：按 ABI 拆分/通用 APK、正式上架所需的 keystore 备份与签名策略、真机自动化回归

## 验证

```powershell
# 运行 Python 全量测试（客户端 Google 文档抓取、富 Markdown 渲染/本地资源 API、内容校验等）
python -m unittest discover -s tests -v

# 运行 Rust 全量测试（黄金对比、富内容渲染/资源 API、同步/API、首启种子、Google 文档抓取与更新保留等）
cd src-tauri
cargo test --features custom-protocol
```

`package_android.ps1` 会在构建后自动调用 `apksigner verify` 并输出 APK 的 SHA-256；如需手工检查 APK 清单与原生库：

```powershell
& "$env:LOCALAPPDATA\Android\Sdk\build-tools\37.0.0\aapt2.exe" dump badging release\SupportDocs-Android-arm64-v1.3.0.apk
& "$env:LOCALAPPDATA\Android\Sdk\build-tools\37.0.0\apksigner.bat" verify --verbose release\SupportDocs-Android-arm64-v1.3.0.apk
```