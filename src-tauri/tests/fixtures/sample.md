---
title: 搜索与渲染测试
description: "包含 \"引号\" 与 **粗体** 的描述"
category: 开发者
updated: 2026-12-20
---

# 搜索与渲染测试

前言支持 **加粗**、__下划线__、*斜体*、`inline code` 与 [安全链接](https://example.com/a?x=1&y=2)。

危险链接：[恶意](javascript:alert(1)) 和图片 ![示意图](https://example.com/a.png) 以及 ![](empty.png)。

## 中文搜索

搜索中文时使用二元组分词。搜索 single 与 SearchTest 都能找到本文。

```python
def hello():
    print("<b>not html</b>")
```

### 表格与列表

| 名称 | 说明 |
| --- | --- |
| 中文 | **搜索** |
| single | `code` |

- 第一项
- 第二项 **加粗**

1. 有序一
2. 有序二

> 引用段落
> 第二行 *斜体*

---
## 重复标题

第一段重复标题的内容。

## 重复标题

第二段重复标题的内容。

#### 更深标题

H4 不拆分小节。