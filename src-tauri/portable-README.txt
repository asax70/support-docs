支持文档 Windows 便携版
======================

1. 把本文件夹解压到任意可写目录（不要只从压缩包里直接运行）。
2. 双击 support-docs.exe 启动，无需安装 Python、Node 或 .NET。
   系统需要 WebView2 运行时；Windows 10/11 通常已自带。
3. libraries.json 是数据库注册表，libraries/<id>/content/ 存放 Markdown 文档与索引。
   整个文件夹就是完整数据目录，移动或备份时一起复制即可。
4. 按 Ctrl+K 打开搜索；右上角“检查更新”可按数据库手动检查更新，
   “自动更新”开关默认关闭。
5. 如需把数据放到其他目录，可设置环境变量 LOCALDOCS_DATA_DIR 指向目标目录。

本版本内置：
- support-docs.exe  Tauri 2 + Rust 桌面客户端
- libraries/local-docs/content  支持文档示例库
- dist/  示例库的本地更新源（manifest.json / docs-bundle.zip / docs.db）