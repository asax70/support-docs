/* Local docs prototype front-end (vanilla JS, no dependencies). */
(() => {
  'use strict';

  const app = document.getElementById('app');
  const sidebarNav = document.getElementById('sidebar-nav');
  const sidebar = document.getElementById('sidebar');
  const sidebarOverlay = document.getElementById('sidebar-overlay');
  const menuBtn = document.getElementById('menu-btn');
  const searchDialog = document.getElementById('search-dialog');
  const searchInput = document.getElementById('search-input');
  const searchClear = document.getElementById('search-clear');
  const searchResults = document.getElementById('search-results');
  const searchMeta = document.getElementById('search-meta');
  const statusPill = document.getElementById('status-pill');
  const updateBtn = document.getElementById('update-btn');
  const updateMenu = document.getElementById('update-menu');
  const updateList = document.getElementById('update-list');
  const autoUpdateToggle = document.getElementById('auto-update-toggle');
  const autoUpdateNote = document.getElementById('auto-update-note');
  const librarySelect = document.getElementById('library-select');
  const siteTitleCn = document.getElementById('site-title-cn');
  const siteTitleLatin = document.getElementById('site-title-latin');
  const mobileTitle = document.getElementById('mobile-title');
  const newLibraryBtn = document.getElementById('new-library-btn');
  const newLibraryDialog = document.getElementById('new-library-dialog');
  const newLibraryForm = document.getElementById('new-library-form');
  const newLibraryId = document.getElementById('new-library-id');
  const newLibraryName = document.getElementById('new-library-name');
  const newLibraryDescription = document.getElementById('new-library-description');
  const newLibraryManifest = document.getElementById('new-library-manifest');
  const newLibraryError = document.getElementById('new-library-error');
  const newLibrarySubmit = document.getElementById('new-library-submit');
  const newLibraryClose = document.getElementById('new-library-close');
  const newLibraryCancel = document.getElementById('new-library-cancel');
  const manageLibraryBtn = document.getElementById('manage-libraries-btn');
  const manageLibraryDialog = document.getElementById('manage-library-dialog');
  const manageLibrarySelect = document.getElementById('manage-library-select');
  const manageLibraryStats = document.getElementById('manage-library-stats');
  const manageLibraryForm = document.getElementById('manage-library-form');
  const manageLibraryId = document.getElementById('manage-library-id');
  const manageLibraryName = document.getElementById('manage-library-name');
  const manageLibraryDescription = document.getElementById('manage-library-description');
  const manageLibraryManifest = document.getElementById('manage-library-manifest');
  const manageLibraryError = document.getElementById('manage-library-error');
  const manageLibrarySave = document.getElementById('manage-library-save');
  const manageLibraryReindex = document.getElementById('manage-library-reindex');
  const manageLibraryUpdate = document.getElementById('manage-library-update');
  const manageLibraryDelete = document.getElementById('manage-library-delete');
  const manageLibraryClose = document.getElementById('manage-library-close');
  const manageGdocsUrl = document.getElementById('manage-gdocs-url');
  const manageGdocsCategory = document.getElementById('manage-gdocs-category');
  const manageGdocsTitle = document.getElementById('manage-gdocs-title');
  const manageGdocsError = document.getElementById('manage-gdocs-error');
  const manageGdocsImport = document.getElementById('manage-gdocs-import');
  const themeBtn = document.getElementById('theme-btn');
  const themeMenu = document.getElementById('theme-menu');
  const rightSidebar = document.getElementById('right-sidebar');
  const tocNav = document.getElementById('toc-nav');
  const lightbox = document.getElementById('image-lightbox');
  const lightboxImg = document.getElementById('lightbox-img');
  const lightboxCaption = document.getElementById('lightbox-caption');
  const lightboxClose = document.getElementById('lightbox-close');
  const toastEl = document.getElementById('toast');

  const CATEGORY_ORDER = ['入门', '开发者', '未分类'];
  const PAGE_LIMIT = 8;
  const state = {
    libraries: [],
    library: (() => { try { return localStorage.getItem('localdocs-library') || ''; } catch (_) { return ''; } })(),
    updatingLibrary: '',
    autoUpdate: (() => { try { return localStorage.getItem('localdocs-auto-update') === '1'; } catch (_) { return false; } })(),
    autoTimer: null,
    autoRunning: false,
    docs: [],
    status: null,
    currentPath: '',
    query: '',
    tokens: [],
    results: [],
    total: 0,
    hasMore: false,
    activeIndex: -1,
    controller: null,
    debounceTimer: null,
    seq: 0,
    docSeq: 0,
    tocItems: [],
    tocRaf: 0,
  };

  /* ---------------- utils ---------------- */
  const esc = (s) => String(s ?? '')
    .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;').replace(/'/g, '&#39;');

  function abortError() {
    const err = new Error('请求已取消');
    err.name = 'AbortError';
    return err;
  }

  function tauriInvoke() {
    try {
      if (window.__TAURI__ && window.__TAURI__.core && typeof window.__TAURI__.core.invoke === 'function') {
        return window.__TAURI__.core.invoke;
      }
      if (window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === 'function') {
        return window.__TAURI_INTERNALS__.invoke;
      }
    } catch (_) { /* ignore */ }
    return null;
  }

  async function api(path, options) {
    const opts = options || {};
    const signal = opts.signal;
    if (signal && signal.aborted) throw abortError();

    const invoke = tauriInvoke();
    if (invoke) {
      let body;
      if (opts.body !== undefined && opts.body !== null && opts.body !== '') {
        if (typeof opts.body === 'string') {
          try { body = JSON.parse(opts.body); } catch (_) { body = opts.body; }
        } else {
          body = opts.body;
        }
      }
      const args = { method: String(opts.method || 'GET').toUpperCase(), path };
      if (body !== undefined) args.body = body;
      let data;
      try {
        data = await invoke('api_request', args);
      } catch (err) {
        if (signal && signal.aborted) throw abortError();
        throw new Error((err && (err.message || String(err))) || '请求失败');
      }
      if (signal && signal.aborted) throw abortError();
      if (!data || data.ok === false) {
        throw new Error((data && data.error) || '请求失败');
      }
      return data;
    }

    const res = await fetch(path, options);
    let data = null;
    try { data = await res.json(); } catch (_) { /* ignore */ }
    if (signal && signal.aborted) throw abortError();
    if (!res.ok || !data || data.ok === false) {
      throw new Error((data && data.error) || `请求失败 (${res.status})`);
    }
    return data;
  }

  function withLibrary(path) {
    if (!state.library) return path;
    return path + (path.includes('?') ? '&' : '?') + 'library=' + encodeURIComponent(state.library);
  }

  function activeLibrary() {
    return state.libraries.find((l) => l.id === state.library) || state.libraries[0] || null;
  }

  let toastTimer = null;
  function toast(message, kind = '') {
    toastEl.textContent = message;
    toastEl.className = `toast show ${kind}`.trim();
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { toastEl.className = 'toast'; }, 3600);
  }

  function docHref(path, anchor) {
    let h = '#/doc/' + encodeURIComponent(path);
    if (anchor) h += '?a=' + encodeURIComponent(anchor);
    return h;
  }

  /* ---------------- rich content: images, lightbox, code blocks ---------------- */
  const assetCache = new Map();

  function openLightbox(img) {
    if (!lightbox || !img || !img.src) return;
    lightboxImg.src = img.src;
    lightboxImg.alt = img.alt || '';
    const caption = img.getAttribute('title') || img.alt || '';
    lightboxCaption.textContent = caption;
    lightboxCaption.hidden = !caption;
    if (typeof lightbox.showModal === 'function') {
      if (!lightbox.open) lightbox.showModal();
    } else {
      lightbox.setAttribute('open', '');
    }
  }

  function closeLightbox() {
    if (!lightbox || !lightbox.open) return;
    if (typeof lightbox.close === 'function') lightbox.close();
    else lightbox.removeAttribute('open');
    lightboxImg.removeAttribute('src');
  }

  function hydrateDocMedia(article, seq) {
    if (!article) return;
    article.querySelectorAll('img.doc-image').forEach((img) => {
      const rel = img.dataset.assetPath;
      if (!rel) {
        img.addEventListener('error', () => img.classList.add('asset-error'), { once: true });
        return;
      }
      const cacheKey = `${state.library}\u0000${rel}`;
      const apply = (dataUrl) => {
        if (seq !== state.docSeq || !img.isConnected) return;
        img.src = dataUrl;
        img.classList.add('asset-loaded');
      };
      if (assetCache.has(cacheKey)) {
        apply(assetCache.get(cacheKey));
        return;
      }
      api(withLibrary('/api/asset?path=' + encodeURIComponent(rel))).then((data) => {
        if (!data || !data.base64 || !data.mime || !/^image\//i.test(data.mime)) {
          throw new Error('资源格式不支持');
        }
        const dataUrl = `data:${data.mime};base64,${data.base64}`;
        assetCache.set(cacheKey, dataUrl);
        apply(dataUrl);
      }).catch((err) => {
        if (seq !== state.docSeq || !img.isConnected) return;
        img.classList.add('asset-error');
        img.title = (err && err.message) || '图片加载失败';
      });
    });
  }

  const CODE_KEYWORDS = {
    python: 'False None True and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield match case'.split(' '),
    js: 'async await break case catch class const continue debugger default delete do else export extends finally for from function if import in instanceof let new of return static super switch this throw try typeof var void while with yield true false null undefined'.split(' '),
    rust: 'as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while'.split(' '),
    json: ['true', 'false', 'null'],
    bash: 'if then else elif fi for while do done case esac function in return local export readonly set unset echo cd source'.split(' '),
    sql: 'select from where and or not null is in like between join left right inner outer on group by order limit offset insert into values update set delete create table index view as distinct union all'.split(' '),
    c: 'auto bool break case char const continue default do double else enum extern float for goto if inline int long register return short signed sizeof static struct switch typedef union unsigned void volatile while class namespace template typename public private protected virtual override new delete nullptr true false'.split(' '),
    java: 'abstract assert boolean break byte case catch char class const continue default do double else enum extends final finally float for if implements import instanceof int interface long native new null package private protected public return short static super switch synchronized this throw throws transient try void volatile while true false'.split(' '),
    go: 'break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var true false nil'.split(' '),
    yaml: ['true', 'false', 'null', 'yes', 'no', 'on', 'off'],
    toml: ['true', 'false'],
    css: ['important', 'inherit', 'initial', 'unset', 'none', 'auto', 'block', 'flex', 'grid', 'inline', 'absolute', 'relative', 'fixed', 'sticky'],
  };

  const HIGHLIGHT_ALIASES = {
    py: 'python', python: 'python', python3: 'python',
    js: 'js', javascript: 'js', jsx: 'js', ts: 'js', tsx: 'js', typescript: 'js', mjs: 'js', cjs: 'js',
    rs: 'rust', rust: 'rust', json: 'json', jsonc: 'json',
    sh: 'bash', bash: 'bash', shell: 'bash', zsh: 'bash', console: 'bash',
    sql: 'sql', mysql: 'sql', postgres: 'sql', postgresql: 'sql', sqlite: 'sql',
    c: 'c', h: 'c', cpp: 'c', 'c++': 'c', cc: 'c', hpp: 'c', cs: 'c', csharp: 'c',
    java: 'java', kotlin: 'java', kt: 'java', swift: 'java', scala: 'java',
    go: 'go', golang: 'go', yaml: 'yaml', yml: 'yaml', toml: 'toml',
    css: 'css', scss: 'css', less: 'css',
    html: 'markup', xml: 'markup', svg: 'markup', vue: 'markup',
    md: 'markdown', markdown: 'markdown',
  };

  const HIGHLIGHT_SPECS = {
    python: { comment: '#[^\\n]*', strings: '"""[\\s\\S]*?"""|\'\'\'[\\s\\S]*?\'\'\'|"(?:\\\\.|[^"\\\\\\n])*"|\'(?:\\\\.|[^\'\\\\\\n])*\'', numbers: '\\b(?:0x[0-9a-fA-F]+|\\d+(?:\\.\\d+)?)\\b' },
    js: { comment: '//[^\\n]*|/\\*[\\s\\S]*?\\*/', strings: '"(?:\\\\.|[^"\\\\\\n])*"|\'(?:\\\\.|[^\'\\\\\\n])*\'|`(?:\\\\.|[^`\\\\])*`', numbers: '\\b(?:0x[0-9a-fA-F]+|\\d+(?:\\.\\d+)?)\\b' },
    rust: { comment: '//[^\\n]*|/\\*[\\s\\S]*?\\*/', strings: '"(?:\\\\.|[^"\\\\])*"', numbers: '\\b(?:0x[0-9a-fA-F_]+|\\d[\\d_]*(?:\\.\\d+)?)\\b' },
    json: { strings: '"(?:\\\\.|[^"\\\\\\n])*"', numbers: '\\b-?(?:0x[0-9a-fA-F]+|\\d+(?:\\.\\d+)?(?:[eE][+-]?\\d+)?)\\b' },
    bash: { comment: '#[^\\n]*', strings: '"(?:\\\\.|[^"\\\\\\n])*"|\'[^\'\\n]*\'', numbers: '\\b\\d+\\b' },
    sql: { comment: '--[^\\n]*|/\\*[\\s\\S]*?\\*/', strings: '\'(?:\'\'|[^\'\\n])*\'|"(?:\\.|[^"\\n])*"', numbers: '\\b\\d+(?:\\.\\d+)?\\b', caseInsensitive: true },
    c: { comment: '//[^\\n]*|/\\*[\\s\\S]*?\\*/', strings: '"(?:\\\\.|[^"\\\\\\n])*"|\'(?:\\\\.|[^\'\\\\\\n])*\'', numbers: '\\b(?:0x[0-9a-fA-F]+|\\d+(?:\\.\\d+)?)\\b' },
    java: { comment: '//[^\\n]*|/\\*[\\s\\S]*?\\*/', strings: '"(?:\\\\.|[^"\\\\\\n])*"|\'(?:\\\\.|[^\'\\\\\\n])*\'', numbers: '\\b(?:0x[0-9a-fA-F]+|\\d+(?:\\.\\d+)?)\\b' },
    go: { comment: '//[^\\n]*|/\\*[\\s\\S]*?\\*/', strings: '"(?:\\\\.|[^"\\\\\\n])*"|`[^`]*`', numbers: '\\b(?:0x[0-9a-fA-F]+|\\d+(?:\\.\\d+)?)\\b' },
    yaml: { comment: '#[^\\n]*', strings: '"(?:\\\\.|[^"\\\\\\n])*"|\'(?:[^\'\\n]|\'\')*\'', numbers: '\\b\\d+(?:\\.\\d+)?\\b' },
    toml: { comment: '#[^\\n]*', strings: '"[^"\\n]*"|\'[^\'\\n]*\'', numbers: '\\b\\d+(?:\\.\\d+)?\\b' },
    css: { comment: '/\\*[\\s\\S]*?\\*/', strings: '"(?:\\\\.|[^"\\\\\\n])*"|\'(?:\\\\.|[^\'\\\\\\n])*\'', numbers: '\\b\\d+(?:\\.\\d+)?(?:px|rem|em|%|s|ms|vh|vw|deg)?\\b' },
    markup: { comment: '<!--[\\s\\S]*?-->', tags: '</?[A-Za-z][\\w:-]*|/?>', strings: '"[^"]*"|\'[^\']*\'' },
    markdown: { headings: '^#{1,6}[^\\n]*$', inlineCode: '`[^`\\n]+`' },
  };

  const HIGHLIGHT_CACHE = new Map();

  function buildHighlighter(group) {
    if (HIGHLIGHT_CACHE.has(group)) return HIGHLIGHT_CACHE.get(group);
    const spec = HIGHLIGHT_SPECS[group];
    if (!spec) { HIGHLIGHT_CACHE.set(group, null); return null; }
    const parts = [];
    const classes = [];
    const add = (pattern, cls) => { parts.push('(' + pattern + ')'); classes.push(cls); };
    if (spec.comment) add(spec.comment, 'tok-com');
    if (spec.headings) add(spec.headings, 'tok-type');
    if (spec.tags) add(spec.tags, 'tok-tag');
    if (spec.strings) add(spec.strings, 'tok-str');
    if (spec.inlineCode) add(spec.inlineCode, 'tok-str');
    if (spec.numbers) add(spec.numbers, 'tok-num');
    const kws = CODE_KEYWORDS[group];
    if (kws && kws.length) {
      const sorted = [...new Set(kws)].sort((a, b) => b.length - a.length).map((k) => k.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
      add('\\b(?:' + sorted.join('|') + ')\\b', 'tok-kw');
    }
    if (!parts.length) { HIGHLIGHT_CACHE.set(group, null); return null; }
    const flags = 'g' + (spec.caseInsensitive ? 'i' : '') + (spec.headings ? 'm' : '');
    const compiled = { regex: new RegExp(parts.join('|'), flags), classes };
    HIGHLIGHT_CACHE.set(group, compiled);
    return compiled;
  }

  function enhanceCodeBlocks(article) {
    if (!article) return;
    article.querySelectorAll('.code-block pre code').forEach((codeEl) => {
      if (codeEl.dataset.highlighted === '1') return;
      const cls = codeEl.className || '';
      const m = cls.match(/language-([A-Za-z0-9_+#.-]+)/);
      const rawLang = m ? m[1].toLowerCase() : '';
      const group = HIGHLIGHT_ALIASES[rawLang] || '';
      const compiled = group ? buildHighlighter(group) : null;
      if (!compiled) { codeEl.dataset.highlighted = '1'; return; }
      const raw = codeEl.textContent || '';
      let out = '';
      let last = 0;
      compiled.regex.lastIndex = 0;
      for (const match of raw.matchAll(compiled.regex)) {
        if (!match[0]) { compiled.regex.lastIndex++; continue; }
        out += esc(raw.slice(last, match.index));
        let clsName = 'tok-text';
        for (let i = 0; i < compiled.classes.length; i++) {
          if (match[i + 1] !== undefined) { clsName = compiled.classes[i]; break; }
        }
        out += `<span class="${clsName}">${esc(match[0])}</span>`;
        last = match.index + match[0].length;
      }
      out += esc(raw.slice(last));
      codeEl.innerHTML = out;
      codeEl.dataset.highlighted = '1';
    });
  }

  function legacyCopyText(text) {
    const active = document.activeElement;
    const sx = window.scrollX, sy = window.scrollY;
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.top = '0';
    ta.style.left = '-9999px';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    let ok = false;
    try {
      ta.focus({ preventScroll: true });
      ta.select();
      ta.setSelectionRange(0, ta.value.length);
      ok = document.execCommand('copy');
    } catch (_) { ok = false; }
    ta.remove();
    if (active && typeof active.focus === 'function') {
      try { active.focus({ preventScroll: true }); } catch (_) { /* ignore */ }
    }
    window.scrollTo(sx, sy);
    return ok;
  }

  async function copyCodeBlock(btn) {
    const wrap = btn.closest('.code-block');
    const codeEl = wrap && wrap.querySelector('pre code');
    if (!codeEl) return;
    const text = codeEl.textContent || '';
    // 先同步走 execCommand，确保仍在点击手势内：Android WebView / 非安全上下文没有 Clipboard API 时也能复制。
    let ok = legacyCopyText(text);
    if (!ok && navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
      try {
        await Promise.race([
          navigator.clipboard.writeText(text),
          new Promise((_, reject) => setTimeout(() => reject(new Error('clipboard timeout')), 1500)),
        ]);
        ok = true;
      } catch (_) { ok = false; }
    }
    const old = btn.textContent;
    btn.textContent = ok ? '已复制' : '复制失败';
    btn.classList.toggle('copied', ok);
    clearTimeout(btn._copyTimer);
    btn._copyTimer = setTimeout(() => {
      btn.textContent = old;
      btn.classList.remove('copied');
    }, 1600);
  }

  app.addEventListener('click', (e) => {
    const docLink = e.target.closest('a.doc-link');
    if (docLink) {
      e.preventDefault();
      const targetPath = docLink.dataset.docPath;
      if (targetPath) location.hash = docHref(targetPath, docLink.dataset.docAnchor || '');
      return;
    }
    const copyBtn = e.target.closest('.code-copy');
    if (copyBtn) {
      copyCodeBlock(copyBtn);
      return;
    }
    const img = e.target.closest('img.doc-image');
    if (img && img.src) openLightbox(img);
  });

  if (lightbox) {
    lightbox.addEventListener('click', (e) => {
      if (e.target === lightbox || e.target.closest('#lightbox-close')) closeLightbox();
    });
    lightbox.addEventListener('close', () => {
      lightboxImg.removeAttribute('src');
    });
    if (lightboxClose) lightboxClose.addEventListener('click', closeLightbox);
  }

  function sortedCategories(docs) {
    const groups = new Map();
    for (const d of docs) {
      const key = d.category || '未分类';
      if (!groups.has(key)) groups.set(key, []);
      groups.get(key).push(d);
    }
    const cats = [...groups.keys()].sort((a, b) => {
      const ia = CATEGORY_ORDER.indexOf(a), ib = CATEGORY_ORDER.indexOf(b);
      return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib) || a.localeCompare(b, 'zh');
    });
    return { groups, cats };
  }

  /* ---------------- sidebar ---------------- */
  function renderSidebar() {
    const { groups, cats } = sortedCategories(state.docs);
    let html = '';
    for (const cat of cats) {
      html += `<details class="side-group" open><summary class="side-group-title"><span class="side-group-label">${esc(cat)}</span><svg class="side-caret" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m9 6 6 6-6 6"/></svg></summary><div class="side-links">`;
      for (const d of groups.get(cat)) {
        html += `<a class="side-link" href="${docHref(d.path)}" data-path="${esc(d.path)}">${esc(d.title)}</a>`;
      }
      html += '</div></details>';
    }
    sidebarNav.innerHTML = html;
    setActiveSidebar(state.currentPath);
  }

  function setActiveSidebar(path) {
    sidebarNav.querySelectorAll('.side-link').forEach((a) => {
      if (path && a.dataset.path === path) a.setAttribute('aria-current', 'page');
      else a.removeAttribute('aria-current');
    });
  }

  function closeSidebar() {
    document.body.classList.remove('sidebar-open');
    sidebarOverlay.hidden = true;
  }

  function openSidebar() {
    document.body.classList.add('sidebar-open');
    sidebarOverlay.hidden = false;
  }

  menuBtn.addEventListener('click', () => {
    if (document.body.classList.contains('sidebar-open')) closeSidebar();
    else openSidebar();
  });
  sidebarOverlay.addEventListener('click', closeSidebar);
  sidebarNav.addEventListener('click', (e) => {
    if (e.target.closest('.side-link')) closeSidebar();
  });
  window.addEventListener('resize', () => {
    if (window.innerWidth > 800) closeSidebar();
  });

  /* ---------------- theme ---------------- */
  const SKIN_LABELS = { dojo: '道馆', codex: 'Codex', gemini: 'Gemini' };
  const MODE_LABELS = { dark: '深色', light: '浅色' };

  function syncThemeUI() {
    const root = document.documentElement;
    const skin = ['dojo', 'codex', 'gemini'].includes(root.dataset.skin) ? root.dataset.skin : 'dojo';
    const mode = root.dataset.theme === 'light' ? 'light' : 'dark';
    themeBtn.title = `主题：${SKIN_LABELS[skin]} · ${MODE_LABELS[mode]}`;
    themeBtn.setAttribute('aria-label', themeBtn.title);
    themeMenu.querySelectorAll('.theme-option[data-skin]').forEach((btn) => {
      btn.setAttribute('aria-checked', btn.dataset.skin === skin ? 'true' : 'false');
    });
    themeMenu.querySelectorAll('[data-mode]').forEach((btn) => {
      btn.setAttribute('aria-pressed', btn.dataset.mode === mode ? 'true' : 'false');
    });
  }

  function setSkin(skin) {
    if (skin !== 'dojo' && skin !== 'codex' && skin !== 'gemini') return;
    document.documentElement.dataset.skin = skin;
    try { localStorage.setItem('localdocs-skin', skin); } catch (_) { /* ignore */ }
    // Gemini's default look follows the light app theme; dark is still available via 明暗.
    if (skin === 'gemini' && document.documentElement.dataset.theme === 'dark') setMode('light');
    syncThemeUI();
  }

  function setMode(mode) {
    const next = mode === 'light' ? 'light' : 'dark';
    document.documentElement.dataset.theme = next;
    try { localStorage.setItem('localdocs-theme', next); } catch (_) { /* ignore */ }
    syncThemeUI();
  }

  function closeThemeMenu() {
    if (!themeMenu.hidden) {
      themeMenu.hidden = true;
      themeBtn.setAttribute('aria-expanded', 'false');
    }
  }

  themeBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    const open = themeMenu.hidden;
    themeMenu.hidden = !open;
    themeBtn.setAttribute('aria-expanded', String(open));
  });
  themeMenu.addEventListener('click', (e) => {
    const skinBtn = e.target.closest('.theme-option[data-skin]');
    if (skinBtn) { setSkin(skinBtn.dataset.skin); return; }
    const modeBtn = e.target.closest('[data-mode]');
    if (modeBtn) setMode(modeBtn.dataset.mode);
  });
  document.addEventListener('click', (e) => {
    if (!e.target.closest('.theme-wrap')) closeThemeMenu();
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !themeMenu.hidden) {
      closeThemeMenu();
      themeBtn.focus();
    }
    if (e.key === 'Escape' && !updateMenu.hidden) {
      closeUpdateMenu();
      updateBtn.focus();
    }
  });
  syncThemeUI();

  /* ---------------- libraries ---------------- */
  function showNewLibraryError(message) {
    if (!newLibraryError) return;
    if (message) {
      newLibraryError.textContent = message;
      newLibraryError.hidden = false;
    } else {
      newLibraryError.textContent = '';
      newLibraryError.hidden = true;
    }
  }

  function openNewLibraryDialog() {
    showNewLibraryError('');
    newLibraryForm.reset();
    newLibraryDialog.showModal();
    setTimeout(() => newLibraryId.focus(), 0);
  }

  function closeNewLibraryDialog() {
    if (newLibraryDialog.open) newLibraryDialog.close();
  }

  async function createLibrary(e) {
    e.preventDefault();
    showNewLibraryError('');
    const id = newLibraryId.value.trim();
    const name = newLibraryName.value.trim();
    const description = newLibraryDescription.value.trim();
    const manifest = newLibraryManifest.value.trim();
    if (!id) { showNewLibraryError('请填写数据库 ID'); newLibraryId.focus(); return; }
    if (!/^[A-Za-z0-9][A-Za-z0-9_-]*$/.test(id)) {
      showNewLibraryError('数据库 ID 只能包含字母、数字、短横线和下划线，且必须以字母或数字开头');
      newLibraryId.focus();
      return;
    }
    if (!name) { showNewLibraryError('请填写显示名称'); newLibraryName.focus(); return; }
    newLibrarySubmit.disabled = true;
    const original = newLibrarySubmit.textContent;
    newLibrarySubmit.textContent = '创建中…';
    try {
      const data = await api('/api/libraries', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id, name, description, manifest }),
      });
      const created = data.library;
      closeNewLibraryDialog();
      await loadLibraries();
      if (created && created.id) {
        state.library = created.id;
        try { localStorage.setItem('localdocs-library', state.library); } catch (_) { /* ignore */ }
        librarySelect.value = state.library;
        updateSiteTitle();
        await Promise.all([loadStatus(), loadDocs()]);
        renderUpdateMenu();
        if (location.hash && location.hash !== '#/') location.hash = '#/';
        else renderHome();
        toast(`已创建数据库「${created.name}」，可在数据库旁的 ⚙ 中管理它`, 'ok');
      }
    } catch (err) {
      showNewLibraryError(err.message || '创建失败');
    } finally {
      newLibrarySubmit.disabled = false;
      newLibrarySubmit.textContent = original;
    }
  }

  if (newLibraryBtn) newLibraryBtn.addEventListener('click', openNewLibraryDialog);
  if (newLibraryForm) newLibraryForm.addEventListener('submit', createLibrary);
  if (newLibraryClose) newLibraryClose.addEventListener('click', closeNewLibraryDialog);
  if (newLibraryCancel) newLibraryCancel.addEventListener('click', closeNewLibraryDialog);

  /* ---------------- manage libraries ---------------- */
  const MANAGE_BTN_TEXT = {
    save: '保存修改',
    reindex: '重建本地索引',
    update: '检查更新',
    remove: '删除数据库',
    gdocs: '抓取并导入',
  };
  let manageAction = '';
  let manageConfirmDelete = false;
  let manageConfirmTimer = null;

  function showGdocsError(message) {
    if (!manageGdocsError) return;
    if (message) {
      manageGdocsError.textContent = message;
      manageGdocsError.hidden = false;
    } else {
      manageGdocsError.textContent = '';
      manageGdocsError.hidden = true;
    }
  }

  function resetDeleteConfirm() {
    manageConfirmDelete = false;
    if (manageConfirmTimer) {
      clearTimeout(manageConfirmTimer);
      manageConfirmTimer = null;
    }
  }

  function showManageError(message) {
    if (!manageLibraryError) return;
    if (message) {
      manageLibraryError.textContent = message;
      manageLibraryError.hidden = false;
    } else {
      manageLibraryError.textContent = '';
      manageLibraryError.hidden = true;
    }
  }

  function refreshManageButtons() {
    if (!manageLibraryDelete) return;
    const lib = state.libraries.find((l) => l.id === manageLibrarySelect.value) || null;
    const busy = !!manageAction || !!state.updatingLibrary;
    manageLibrarySelect.disabled = !!manageAction;
    manageLibraryClose.disabled = !!manageAction;
    manageLibrarySave.disabled = busy || !lib;
    manageLibraryReindex.disabled = busy || !lib;
    manageLibraryUpdate.disabled = busy || !lib || !lib.manifestConfigured;
    manageLibraryDelete.disabled = busy || !lib || state.libraries.length <= 1;
    manageLibrarySave.textContent = manageAction === 'save' ? '保存中…' : MANAGE_BTN_TEXT.save;
    manageLibraryReindex.textContent = manageAction === 'reindex' ? '重建中…' : MANAGE_BTN_TEXT.reindex;
    manageLibraryUpdate.textContent = manageAction === 'update' ? '检查中…' : MANAGE_BTN_TEXT.update;
    manageLibraryDelete.textContent = manageAction === 'remove' ? '删除中…' : (manageConfirmDelete ? '确认删除（不可恢复）' : MANAGE_BTN_TEXT.remove);
    manageLibraryDelete.classList.toggle('is-confirming', manageConfirmDelete && manageAction !== 'remove');
    manageLibraryDelete.title = state.libraries.length <= 1 ? '至少保留一个数据库' : '删除前需要再次点击确认';
    manageLibraryUpdate.title = lib && lib.manifestConfigured ? '从 manifest 更新源检查并下载最新文档' : '请先填写更新源 manifest 并保存';
    if (manageGdocsImport) {
      manageGdocsImport.disabled = busy || !lib;
      manageGdocsImport.textContent = manageAction === 'gdocs' ? '抓取中…' : MANAGE_BTN_TEXT.gdocs;
      manageGdocsImport.title = lib ? '抓取公开的 Google 文档并导入到当前数据库' : '请先选择一个数据库';
    }
    if (manageGdocsUrl) manageGdocsUrl.disabled = busy || !lib;
    if (manageGdocsCategory) manageGdocsCategory.disabled = busy || !lib;
    if (manageGdocsTitle) manageGdocsTitle.disabled = busy || !lib;
  }

  function renderManageSelect(selectedId) {
    manageLibrarySelect.innerHTML = state.libraries.map((l) =>
      `<option value="${esc(l.id)}">${esc(l.name)}（${esc(l.id)}）</option>`
    ).join('');
    const exists = state.libraries.some((l) => l.id === selectedId);
    manageLibrarySelect.value = exists ? selectedId : (state.libraries[0]?.id || '');
  }

  function appendManageStat(label, value, cls = '') {
    const row = document.createElement('div');
    row.className = 'manage-stat' + (cls ? ' ' + cls : '');
    const key = document.createElement('span');
    key.textContent = label;
    const val = document.createElement('strong');
    val.textContent = value;
    row.append(key, val);
    manageLibraryStats.appendChild(row);
  }

  function syncManageFields() {
    const lib = state.libraries.find((l) => l.id === manageLibrarySelect.value) || null;
    manageLibraryStats.innerHTML = '';
    if (!lib) {
      manageLibraryId.value = '';
      manageLibraryName.value = '';
      manageLibraryDescription.value = '';
      manageLibraryManifest.value = '';
      showManageError('');
      showGdocsError('');
      refreshManageButtons();
      return;
    }
    manageLibraryId.value = lib.id;
    manageLibraryName.value = lib.name || '';
    manageLibraryDescription.value = lib.description || '';
    manageLibraryManifest.value = lib.manifestSpec || '';
    appendManageStat('文档', `${lib.docs} 篇 · ${lib.sections} 个小节`);
    appendManageStat('内容版本', lib.contentVersion || '尚未下载');
    const originLabel = lib.indexOrigin === 'prebuilt' ? '预构建索引' : (lib.indexOrigin === 'local' ? '本地索引' : '尚未建立');
    appendManageStat('本地索引', lib.indexError ? '索引异常' : originLabel, lib.indexError ? 'is-error' : '');
    appendManageStat('更新源', lib.manifestConfigured ? '已配置' : '未配置');
    if (lib.indexError) appendManageStat('索引错误', lib.indexError, 'is-error');
    showManageError('');
    showGdocsError('');
    refreshManageButtons();
  }

  function openManageDialog() {
    closeUpdateMenu();
    if (!state.libraries.length) {
      toast('还没有数据库，请先新建一个', 'err');
      return;
    }
    resetDeleteConfirm();
    renderManageSelect(state.library || state.libraries[0].id);
    syncManageFields();
    manageLibraryDialog.showModal();
  }

  function closeManageDialog() {
    if (manageAction) return;
    resetDeleteConfirm();
    if (manageLibraryDialog.open) manageLibraryDialog.close();
  }

  async function saveManageLibrary(e) {
    e.preventDefault();
    if (manageAction || state.updatingLibrary) return;
    const id = manageLibrarySelect.value;
    const lib = state.libraries.find((l) => l.id === id);
    if (!lib) return;
    const name = manageLibraryName.value.trim();
    const description = manageLibraryDescription.value.trim();
    const manifest = manageLibraryManifest.value.trim();
    if (!name) {
      showManageError('显示名称不能为空');
      manageLibraryName.focus();
      return;
    }
    resetDeleteConfirm();
    showManageError('');
    showGdocsError('');
    manageAction = 'save';
    refreshManageButtons();
    try {
      await api('/api/libraries/update?library=' + encodeURIComponent(id), {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name, description, manifest }),
      });
      await loadLibraries();
      const stillActive = id === state.library;
      if (stillActive) {
        if (location.hash.startsWith('#/doc/')) route();
        else renderHome();
      }
      if (state.libraries.some((l) => l.id === id)) {
        renderManageSelect(id);
        syncManageFields();
      }
      toast(`数据库「${name}」的设置已保存`, 'ok');
    } catch (err) {
      showManageError(err.message || '保存失败');
    } finally {
      manageAction = '';
      refreshManageButtons();
    }
  }

  async function reindexManageLibrary() {
    if (manageAction || state.updatingLibrary) return;
    const id = manageLibrarySelect.value;
    const lib = state.libraries.find((l) => l.id === id);
    if (!lib) return;
    resetDeleteConfirm();
    manageAction = 'reindex';
    showManageError('');
    showGdocsError('');
    refreshManageButtons();
    try {
      const data = await api('/api/reindex?library=' + encodeURIComponent(id), { method: 'POST' });
      await loadLibraries();
      if (id === state.library) {
        await Promise.all([loadStatus(), loadDocs()]);
        if (location.hash.startsWith('#/doc/')) route();
        else renderHome();
      }
      renderManageSelect(id);
      syncManageFields();
      const info = data.index || {};
      toast(`已重建「${lib.name}」的本地索引：${info.docs ?? 0} 篇文档 / ${info.sections ?? 0} 个小节`, 'ok');
    } catch (err) {
      showManageError(err.message || '重建索引失败');
    } finally {
      manageAction = '';
      refreshManageButtons();
    }
  }

  async function updateManageLibrary() {
    if (manageAction || state.updatingLibrary) return;
    const id = manageLibrarySelect.value;
    const lib = state.libraries.find((l) => l.id === id);
    if (!lib) return;
    if (!lib.manifestConfigured) {
      showManageError('请先填写更新源 manifest 并保存');
      return;
    }
    resetDeleteConfirm();
    manageAction = 'update';
    showManageError('');
    showGdocsError('');
    refreshManageButtons();
    try {
      const data = await api('/api/update?library=' + encodeURIComponent(id), { method: 'POST' });
      if (data.indexError) console.warn('[update] prebuilt index fallback:', data.indexError);
      if (data.updated) {
        const idxNote = data.index && data.index.source === 'prebuilt' ? '，已使用预构建索引' : '';
        await loadLibraries();
        if (id === state.library) {
          await Promise.all([loadStatus(), loadDocs()]);
          if (location.hash.startsWith('#/doc/')) route();
          else renderHome();
        }
        renderManageSelect(id);
        syncManageFields();
        toast(`「${lib.name}」已更新到 ${data.contentVersion}，共 ${data.files ?? '?'} 个文件${idxNote}`, 'ok');
      } else if (data.indexInstalled) {
        await loadLibraries();
        if (id === state.library) {
          await Promise.all([loadStatus(), loadDocs()]);
          if (location.hash.startsWith('#/doc/')) route();
          else renderHome();
        }
        renderManageSelect(id);
        syncManageFields();
        toast(`「${lib.name}」内容已是最新，已安装预构建索引`, 'ok');
      } else {
        toast(`「${lib.name}」已是最新版本（${data.contentVersion || '未知版本'}）`, 'ok');
      }
    } catch (err) {
      showManageError(err.message || '更新失败');
    } finally {
      manageAction = '';
      refreshManageButtons();
    }
  }

  async function importGoogleDoc() {
    if (manageAction || state.updatingLibrary) return;
    const id = manageLibrarySelect.value;
    const lib = state.libraries.find((l) => l.id === id);
    if (!lib) return;
    const url = (manageGdocsUrl?.value || '').trim();
    const category = (manageGdocsCategory?.value || '').trim();
    const title = (manageGdocsTitle?.value || '').trim();
    if (!url) {
      showGdocsError('请粘贴公开的 Google 文档分享链接');
      manageGdocsUrl?.focus();
      return;
    }
    resetDeleteConfirm();
    manageAction = 'gdocs';
    showManageError('');
    showGdocsError('');
    refreshManageButtons();
    try {
      const data = await api('/api/import/gdocs?library=' + encodeURIComponent(id), {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ url, category, title }),
      });
      const doc = data.doc || {};
      await loadLibraries();
      if (id === state.library) {
        await Promise.all([loadStatus(), loadDocs()]);
        if (location.hash.startsWith('#/doc/')) route();
        else renderHome();
      }
      if (state.libraries.some((l) => l.id === id)) {
        renderManageSelect(id);
        syncManageFields();
      }
      if (manageGdocsUrl) manageGdocsUrl.value = '';
      if (manageGdocsTitle) manageGdocsTitle.value = '';
      const verb = data.updated ? '已更新' : '已导入';
      toast(`${verb}「${doc.title || 'Google 文档'}」到「${lib.name}」`, 'ok');
    } catch (err) {
      showGdocsError(err.message || '抓取 Google 文档失败');
    } finally {
      manageAction = '';
      refreshManageButtons();
    }
  }

  async function deleteManageLibrary() {
    if (manageAction || state.updatingLibrary) return;
    const id = manageLibrarySelect.value;
    const lib = state.libraries.find((l) => l.id === id);
    if (!lib) return;
    if (state.libraries.length <= 1) {
      resetDeleteConfirm();
      showManageError('至少保留一个数据库，无法删除最后一个数据库');
      refreshManageButtons();
      return;
    }
    if (!manageConfirmDelete) {
      // Inline two-step confirmation works on desktop WebView2 and Android WebView
      // without relying on native window.confirm dialogs.
      manageConfirmDelete = true;
      if (manageConfirmTimer) clearTimeout(manageConfirmTimer);
      manageConfirmTimer = setTimeout(() => {
        if (manageAction) return;
        resetDeleteConfirm();
        showManageError('');
        refreshManageButtons();
      }, 6000);
      showManageError(`再次点击「确认删除（不可恢复）」将永久删除数据库「${lib.name}」以及本地的文档、索引与配置。`);
      refreshManageButtons();
      return;
    }
    resetDeleteConfirm();
    manageAction = 'remove';
    showManageError('');
    showGdocsError('');
    refreshManageButtons();
    const wasActive = id === state.library;
    try {
      const data = await api('/api/libraries/delete?library=' + encodeURIComponent(id), { method: 'POST' });
      const cleanupError = data.cleanupError || '';
      await loadLibraries();
      if (wasActive) {
        await Promise.all([loadStatus(), loadDocs()]);
        if (location.hash.startsWith('#/doc/')) location.hash = '#/';
        else renderHome();
      }
      if (!state.libraries.length) {
        if (manageLibraryDialog.open) manageLibraryDialog.close();
        toast(`已删除数据库「${lib.name}」`, 'ok');
        return;
      }
      renderManageSelect(state.libraries.some((l) => l.id === state.library) ? state.library : state.libraries[0].id);
      syncManageFields();
      if (cleanupError) {
        showManageError(`数据库已从列表移除，但清理本地目录失败：${cleanupError}`);
        toast(`已删除「${lib.name}」，本地目录需要手动清理`, 'err');
      } else {
        toast(`已删除数据库「${lib.name}」`, 'ok');
      }
    } catch (err) {
      showManageError(err.message || '删除失败');
    } finally {
      manageAction = '';
      refreshManageButtons();
    }
  }

  if (manageLibraryBtn) manageLibraryBtn.addEventListener('click', openManageDialog);
  if (manageLibraryForm) manageLibraryForm.addEventListener('submit', saveManageLibrary);
  if (manageLibraryReindex) manageLibraryReindex.addEventListener('click', reindexManageLibrary);
  if (manageLibraryUpdate) manageLibraryUpdate.addEventListener('click', updateManageLibrary);
  if (manageLibraryDelete) manageLibraryDelete.addEventListener('click', deleteManageLibrary);
  if (manageLibraryClose) manageLibraryClose.addEventListener('click', closeManageDialog);
  if (manageGdocsImport) manageGdocsImport.addEventListener('click', importGoogleDoc);
  if (manageGdocsUrl) manageGdocsUrl.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      importGoogleDoc();
    }
  });
  if (manageLibrarySelect) manageLibrarySelect.addEventListener('change', () => { resetDeleteConfirm(); showManageError(''); showGdocsError(''); syncManageFields(); });
  if (manageLibraryDialog) {
    manageLibraryDialog.addEventListener('click', (e) => { if (e.target === manageLibraryDialog) closeManageDialog(); });
    manageLibraryDialog.addEventListener('cancel', (e) => { if (manageAction) e.preventDefault(); });
  }

  async function loadLibraries() {
    try {
      const data = await api('/api/libraries');
      state.libraries = data.libraries || [];
    } catch (e) {
      state.libraries = [];
      toast('加载数据库列表失败：' + e.message, 'err');
    }
    if (!state.libraries.some((l) => l.id === state.library)) {
      state.library = state.libraries[0]?.id || '';
    }
    try { localStorage.setItem('localdocs-library', state.library); } catch (_) { /* ignore */ }
    renderLibrarySelect();
    renderUpdateMenu();
    if (manageLibraryDialog && manageLibraryDialog.open && !manageAction) {
      renderManageSelect(manageLibrarySelect.value);
      syncManageFields();
    }
  }

  function renderLibrarySelect() {
    if (!state.libraries.length) {
      librarySelect.innerHTML = '<option value="">无数据库</option>';
      librarySelect.disabled = true;
      updateSiteTitle();
      return;
    }
    librarySelect.disabled = false;
    librarySelect.innerHTML = state.libraries.map((l) =>
      `<option value="${esc(l.id)}">${esc(l.name)}（${l.docs} 篇）</option>`
    ).join('');
    librarySelect.value = state.library;
    updateSiteTitle();
  }

  function updateSiteTitle() {
    const lib = activeLibrary();
    const name = lib?.name || '支持文档';
    const subtitle = lib?.id || 'Support Docs';
    if (siteTitleCn) {
      siteTitleCn.textContent = name;
      siteTitleCn.title = name;
    }
    if (siteTitleLatin) {
      siteTitleLatin.textContent = subtitle;
      siteTitleLatin.title = subtitle;
    }
    if (mobileTitle) {
      mobileTitle.textContent = name;
      mobileTitle.title = name;
    }
  }

  function pageTitle(prefix) {
    const parts = [];
    if (prefix) parts.push(prefix);
    const libName = activeLibrary()?.name;
    if (libName && libName !== '支持文档') parts.push(libName);
    parts.push('支持文档');
    return parts.join(' · ');
  }

  function renderAutoUpdateUI() {
    if (!autoUpdateToggle) return;
    autoUpdateToggle.checked = !!state.autoUpdate;
    if (autoUpdateNote) {
      autoUpdateNote.textContent = state.autoUpdate
        ? '已开启 · 启动时及每 30 分钟自动检查已配置更新源的数据库'
        : '已关闭 · 每次更新都需要手动点击';
    }
  }

  function setAutoUpdate(enabled) {
    state.autoUpdate = !!enabled;
    try { localStorage.setItem('localdocs-auto-update', state.autoUpdate ? '1' : '0'); } catch (_) { /* ignore */ }
    renderAutoUpdateUI();
    if (state.autoUpdate) {
      runAutoUpdate();
      scheduleAutoUpdate();
    } else if (state.autoTimer) {
      clearInterval(state.autoTimer);
      state.autoTimer = null;
    }
  }

  function scheduleAutoUpdate() {
    if (state.autoTimer) {
      clearInterval(state.autoTimer);
      state.autoTimer = null;
    }
    if (!state.autoUpdate) return;
    state.autoTimer = setInterval(runAutoUpdate, 30 * 60 * 1000);
  }

  async function runAutoUpdate() {
    if (!state.autoUpdate || state.autoRunning) return;
    const targets = state.libraries.filter((l) => l.manifestConfigured);
    if (!targets.length) return;
    state.autoRunning = true;
    let anyUpdated = false;
    try {
      for (const lib of targets) {
        if (!state.autoUpdate) break;
        try {
          const data = await api('/api/update?library=' + encodeURIComponent(lib.id), { method: 'POST' });
          if (data.updated) {
            anyUpdated = true;
            toast(`「${lib.name}」已自动更新到 ${data.contentVersion}`, 'ok');
          }
        } catch (e) {
          console.warn('[auto-update] failed for', lib.id, e);
        }
      }
      if (anyUpdated) {
        await loadLibraries();
        await Promise.all([loadStatus(), loadDocs()]);
        if (location.hash.startsWith('#/doc/')) route();
        else renderHome();
      }
    } finally {
      state.autoRunning = false;
    }
  }

  function renderUpdateMenu() {
    renderAutoUpdateUI();
    if (!state.libraries.length) {
      updateList.innerHTML = '<div class="update-empty">没有配置数据库</div>';
      return;
    }
    updateList.innerHTML = state.libraries.map((l) => {
      const busy = state.updatingLibrary === l.id;
      const version = l.contentVersion || '未下载';
      const action = busy ? '检查中…' : (l.manifestConfigured ? '检查更新' : '未配置更新源');
      const unavailable = !l.manifestConfigured && !busy;
      return `<button class="update-item${busy ? ' busy' : ''}${unavailable ? ' unavailable' : ''}" type="button" role="menuitem" data-library="${esc(l.id)}"${busy || unavailable ? ' disabled' : ''}${unavailable ? ' title="点击数据库旁的 ⚙ 打开「管理数据库」配置更新源"' : ''}>
        <span class="update-item-main">
          <span class="update-item-name">${esc(l.name)}</span>
          <span class="update-item-meta">${esc(version)} · ${l.docs} 篇文档</span>
        </span>
        <span class="update-item-action">${esc(action)}</span>
      </button>`;
    }).join('');
  }

  function closeUpdateMenu() {
    if (!updateMenu.hidden) {
      updateMenu.hidden = true;
      updateBtn.setAttribute('aria-expanded', 'false');
    }
  }

  async function updateLibrary(libId) {
    if (state.updatingLibrary) return;
    const lib = state.libraries.find((l) => l.id === libId);
    if (!lib) return;
    closeUpdateMenu();
    state.updatingLibrary = libId;
    const isActive = libId === state.library;
    updateBtn.disabled = true;
    updateBtn.classList.add('loading');
    const label = updateBtn.querySelector('.btn-label');
    const original = label ? label.textContent : '';
    if (label) label.textContent = isActive ? '检查中…' : `更新 ${lib.name}…`;
    try {
      const data = await api('/api/update?' + 'library=' + encodeURIComponent(libId), { method: 'POST' });
      if (data.indexError) console.warn('[update] prebuilt index fallback:', data.indexError);
      if (data.updated) {
        const idxNote = data.index && data.index.source === 'prebuilt' ? '，已使用预构建索引' : '';
        toast(`「${lib.name}」已更新到 ${data.contentVersion}，共 ${data.files ?? '?'} 个文件${idxNote}`, 'ok');
        await loadLibraries();
        if (isActive) {
          await Promise.all([loadStatus(), loadDocs()]);
          if (!location.hash.startsWith('#/doc/')) renderHome();
          else route();
        }
      } else if (data.indexInstalled) {
        toast(`「${lib.name}」内容已是最新，已安装预构建索引`, 'ok');
        await loadLibraries();
        if (isActive) {
          await Promise.all([loadStatus(), loadDocs()]);
          if (!location.hash.startsWith('#/doc/')) renderHome();
          else route();
        }
      } else {
        toast(`「${lib.name}」已是最新版本（${data.contentVersion || '未知版本'}）`, 'ok');
      }
    } catch (e) {
      toast(`「${lib.name}」更新失败：${e.message}`, 'err');
    } finally {
      state.updatingLibrary = '';
      updateBtn.disabled = false;
      updateBtn.classList.remove('loading');
      if (label) label.textContent = original;
      renderUpdateMenu();
    }
  }

  /* ---------------- status + docs ---------------- */
  async function loadStatus() {
    const requestedLibrary = state.library;
    try {
      const st = await api(withLibrary('/api/status'));
      if (requestedLibrary !== state.library) return;
      state.status = st;
      const lib = activeLibrary();
      if (st.indexError) {
        statusPill.textContent = '索引异常';
        statusPill.title = `数据库：${lib ? lib.name : '未知'}；${st.indexError}。可在「管理数据库」中点击「重建本地索引」修复`;
        return;
      }
      const parts = [`已索引 ${st.docs} 篇`];
      if (st.contentVersion) parts.push(`内容版本 ${st.contentVersion}`);
      const originNote = st.indexOrigin === 'prebuilt' ? '预构建索引' : (st.indexOrigin === 'local' ? '本地索引' : '');
      if (originNote) parts.push(originNote);
      statusPill.textContent = parts.join(' · ');
      statusPill.title = `数据库：${lib ? lib.name : '未知'}；文档 ${st.docs} 篇，小节 ${st.sections} 个` + (originNote ? `；索引来源：${originNote}` : '') + (st.manifestConfigured ? '；已配置更新源' : '；未配置更新源');
    } catch (e) {
      if (requestedLibrary === state.library) statusPill.textContent = '状态获取失败';
    }
  }

  async function loadDocs() {
    const requestedLibrary = state.library;
    try {
      const data = await api(withLibrary('/api/docs'));
      if (requestedLibrary !== state.library) return;
      state.docs = data.docs || [];
    } catch (e) {
      if (requestedLibrary !== state.library) return;
      state.docs = [];
      toast('加载文档列表失败：' + e.message, 'err');
    }
    renderSidebar();
  }

  /* ---------------- TOC ---------------- */
  function renderToc(toc) {
    state.tocItems = (toc || []).filter((t) => t.heading);
    if (!state.tocItems.length) {
      rightSidebar.hidden = true;
      tocNav.innerHTML = '';
      return;
    }
    rightSidebar.hidden = false;
    tocNav.innerHTML = state.tocItems.map((t) =>
      `<a class="toc-link level-${t.level}" href="#" data-anchor="${esc(t.anchor)}">${esc(t.heading)}</a>`
    ).join('');
    updateTocActive();
  }

  function updateTocActive() {
    const links = [...tocNav.querySelectorAll('.toc-link')];
    if (!links.length) return;
    const offset = 90;
    let activeAnchor = links[0].dataset.anchor;
    for (const a of links) {
      const el = document.getElementById('sec-' + a.dataset.anchor);
      if (el && el.getBoundingClientRect().top <= offset) activeAnchor = a.dataset.anchor;
    }
    links.forEach((a) => a.classList.toggle('active', a.dataset.anchor === activeAnchor));
  }

  tocNav.addEventListener('click', (e) => {
    const link = e.target.closest('.toc-link');
    if (!link) return;
    e.preventDefault();
    scrollToAnchor(link.dataset.anchor);
  });

  function scrollToAnchor(anchor) {
    const target = document.getElementById('sec-' + anchor);
    if (!target) return;
    target.scrollIntoView({ block: 'start' });
    target.classList.remove('flash');
    void target.offsetWidth;
    target.classList.add('flash');
    setTimeout(() => target.classList.remove('flash'), 1900);
    if (history.replaceState && location.hash.startsWith('#/doc/')) {
      const base = location.hash.split('?')[0];
      history.replaceState(null, '', base + '?a=' + encodeURIComponent(anchor));
    }
    updateTocActive();
  }

  window.addEventListener('scroll', () => {
    if (state.tocRaf) return;
    state.tocRaf = requestAnimationFrame(() => {
      state.tocRaf = 0;
      updateTocActive();
    });
  }, { passive: true });

  /* ---------------- views ---------------- */
  function renderHome() {
    state.docSeq++;
    updateSiteTitle();
    document.title = pageTitle();
    state.currentPath = '';
    setActiveSidebar('');
    renderToc(null);
    const lib = activeLibrary();
    const { groups, cats } = sortedCategories(state.docs);
    let html = `
      <header class="home-header">
        <p class="eyebrow">SUPPORT DOCS${lib ? ' · ' + esc(lib.name) : ''}</p>
        <h1>${esc(lib ? lib.name : '支持文档')}</h1>
        <p>${esc((lib && lib.description) || '文档保存在本机，全文搜索在本地 SQLite FTS5 索引中完成，离线可用。')} 按 <kbd>Ctrl K</kbd> 随时搜索。</p>
      </header>`;
    if (!state.docs.length) {
      html += `<div class="search-empty">这个数据库还没有文档。点击右上角「检查更新」下载文档，或把 Markdown 文件放进 <code>libraries/${esc(state.library || '<id>')}/content/</code> 后，点击数据库旁的 ⚙ 打开「管理数据库」→「重建本地索引」。</div>`;
    }
    for (const cat of cats) {
      if (cat === '未分类' && cats.length === 1) { /* still render normally */ }
      html += `<section class="home-group"><h2 class="home-group-title">${esc(cat === '未分类' ? '文档' : cat)}</h2><div class="doc-grid">`;
      for (const d of groups.get(cat)) {
        html += `<a class="doc-card" href="${docHref(d.path)}">
          <h3>${esc(d.title)}</h3>
          <p>${esc(d.description || d.path)}</p>
        </a>`;
      }
      html += '</div></section>';
    }
    app.innerHTML = html;
    window.scrollTo(0, 0);
  }

  async function renderDoc(path, anchor) {
    const seq = ++state.docSeq;
    try {
      const doc = await api(withLibrary('/api/doc?path=' + encodeURIComponent(path)));
      if (seq !== state.docSeq) return;
      state.currentPath = path;
      updateSiteTitle();
      document.title = pageTitle(doc.title);
      setActiveSidebar(path);
      const metaBits = [];
      if (doc.category) metaBits.push(doc.category);
      if (doc.updated) metaBits.push('更新于 ' + doc.updated);
      metaBits.push(doc.path);
      app.innerHTML = `
        <header class="doc-header">
          <p class="eyebrow">${esc(doc.category || '文档')}</p>
          <h1>${esc(doc.title)}</h1>
          ${doc.description ? `<p class="doc-desc">${esc(doc.description)}</p>` : ''}
          <div class="doc-meta">${metaBits.map((s) => `<span>${esc(s)}</span>`).join('')}</div>
        </header>
        <article class="doc-body">${doc.html}</article>`;
      const article = app.querySelector('.doc-body');
      enhanceCodeBlocks(article);
      hydrateDocMedia(article, seq);
      renderToc(doc.toc);
      window.scrollTo(0, 0);
      if (anchor) {
        const target = document.getElementById('sec-' + anchor);
        if (target) {
          target.scrollIntoView({ block: 'start' });
          target.classList.add('flash');
          setTimeout(() => target.classList.remove('flash'), 1900);
        }
      }
      updateTocActive();
    } catch (e) {
      if (seq !== state.docSeq) return;
      app.innerHTML = `<div class="search-empty">打开文档失败：${esc(e.message)}<br><br><a href="#/">返回首页</a></div>`;
    }
  }

  function route() {
    const hash = location.hash || '#/';
    if (hash.startsWith('#/doc/')) {
      const rest = hash.slice('#/doc/'.length);
      const [encPath, query] = rest.split('?');
      let path;
      try {
        path = decodeURIComponent(encPath);
      } catch (_) {
        location.hash = '#/';
        return;
      }
      const anchor = new URLSearchParams(query || '').get('a') || '';
      renderDoc(path, anchor);
    } else {
      renderHome();
    }
  }

  /* ---------------- search ---------------- */
  function openSearch() {
    if (searchDialog.open) return;
    closeSidebar();
    searchDialog.showModal();
    searchInput.focus();
    searchInput.select();
    if (searchInput.value.trim()) {
      runSearch(searchInput.value.trim(), { reset: true });
    } else {
      renderSearchIdle();
    }
  }

  function closeSearch() {
    if (searchDialog.open) searchDialog.close();
  }

  function syncSearchClear() {
    searchClear.hidden = !searchInput.value;
  }

  function renderSearchIdle() {
    const lib = activeLibrary();
    const scope = lib ? `「${esc(lib.name)}」的 ${state.docs.length} 篇文档` : `${state.docs.length} 篇文档`;
    searchResults.innerHTML = `<div class="search-empty">输入关键词搜索 ${scope}<small>支持中文与英文；多个词用空格分隔</small></div>`;
    searchMeta.textContent = '';
    syncSearchClear();
  }

  function scheduleSearch() {
    syncSearchClear();
    clearTimeout(state.debounceTimer);
    state.debounceTimer = setTimeout(() => {
      const q = searchInput.value.trim();
      if (!q) {
        if (state.controller) state.controller.abort();
        state.results = [];
        state.total = 0;
        state.hasMore = false;
        renderSearchIdle();
        return;
      }
      runSearch(q, { reset: true });
    }, 280);
  }

  async function runSearch(q, { reset, append } = { reset: true }) {
    if (state.controller) state.controller.abort();
    const controller = new AbortController();
    state.controller = controller;
    const seq = ++state.seq;
    const offset = append ? state.results.length : 0;
    if (reset) {
      state.query = q;
      searchResults.innerHTML = `<div class="search-empty">正在搜索“${esc(q)}”…</div>`;
      searchMeta.textContent = '';
    }
    try {
      const data = await api(withLibrary(`/api/search?q=${encodeURIComponent(q)}&limit=${PAGE_LIMIT}&offset=${offset}`), { signal: controller.signal });
      if (seq !== state.seq) return;
      state.tokens = data.tokens || [];
      state.total = data.total || 0;
      state.hasMore = !!data.hasMore;
      if (append) {
        state.results = state.results.concat(data.results || []);
      } else {
        state.results = data.results || [];
        state.activeIndex = state.results.length ? 0 : -1;
      }
      renderSearchResults(q, data);
    } catch (e) {
      if (e.name === 'AbortError') return;
      if (seq !== state.seq) return;
      searchResults.innerHTML = `<div class="search-empty">搜索失败：${esc(e.message)}</div>`;
      searchMeta.textContent = '';
    }
  }

  function renderSearchResults(q, meta) {
    syncSearchClear();
    if (state.results.length === 0) {
      searchResults.innerHTML = `<div class="search-empty">没有找到“${esc(q)}”相关的文档<small>${meta.hint ? esc(meta.hint) : '试试更短的词，或检查是否拼写正确'}</small></div>`;
      searchMeta.textContent = '';
      return;
    }
    let html = '';
    state.results.forEach((r, idx) => {
      const active = idx === state.activeIndex ? ' active' : '';
      const catBit = r.category ? `<span class="result-path">${esc(r.category)}</span>` : '';
      const headingBit = r.heading ? `<span class="result-path">· ${esc(r.heading)}</span>` : '';
      html += `<div class="search-result${active}" role="option" aria-selected="${idx === state.activeIndex}" data-idx="${idx}">
        <div class="result-top">
          <span class="result-title">${esc(r.title)}</span>
          ${catBit}${headingBit}
        </div>
        <p class="result-snippet">${r.snippet || esc(r.description || '')}</p>`;
      if (r.subresults && r.subresults.length) {
        html += '<div class="result-sub">';
        for (const sub of r.subresults) {
          html += `<button type="button" class="result-sub-item" data-idx="${idx}" data-anchor="${esc(sub.anchor)}">
            <span class="result-sub-heading">${esc(sub.heading)}</span>${sub.snippet || ''}
          </button>`;
        }
        html += '</div>';
      }
      html += '</div>';
    });
    if (state.hasMore) {
      html += `<button type="button" class="load-more" id="load-more">加载更多结果（已显示 ${state.results.length} / ${state.total}）</button>`;
    }
    searchResults.innerHTML = html;
    const bits = [`${state.total} 篇文档`];
    if (meta.elapsedMs !== undefined) bits.push(`${meta.elapsedMs} ms`);
    if (meta.mode === 'or') bits.push('已放宽为任意词匹配');
    searchMeta.textContent = bits.join(' · ');
    const activeEl = searchResults.querySelector('.search-result.active');
    if (activeEl) activeEl.scrollIntoView({ block: 'nearest' });
  }

  function moveActive(delta) {
    if (!state.results.length) return;
    const n = state.results.length;
    state.activeIndex = (state.activeIndex + delta + n) % n;
    searchResults.querySelectorAll('.search-result').forEach((el, idx) => {
      const on = idx === state.activeIndex;
      el.classList.toggle('active', on);
      el.setAttribute('aria-selected', on ? 'true' : 'false');
    });
    const activeEl = searchResults.querySelector('.search-result.active');
    if (activeEl) activeEl.scrollIntoView({ block: 'nearest' });
  }

  function openResult(idx, anchorOverride) {
    const r = state.results[idx];
    if (!r) return;
    const anchor = anchorOverride !== undefined ? anchorOverride : (r.anchor || '');
    const targetHash = docHref(r.path, anchor);
    closeSearch();
    if (location.hash === targetHash) {
      renderDoc(r.path, anchor);
    } else {
      location.hash = targetHash;
    }
  }

  /* ---------------- events ---------------- */
  document.getElementById('search-open').addEventListener('click', openSearch);

  searchInput.addEventListener('input', scheduleSearch);
  searchClear.addEventListener('click', () => {
    searchInput.value = '';
    if (state.controller) state.controller.abort();
    state.results = [];
    state.total = 0;
    state.hasMore = false;
    renderSearchIdle();
    searchInput.focus();
  });

  searchInput.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      moveActive(1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      moveActive(-1);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (state.activeIndex >= 0) {
        openResult(state.activeIndex);
      } else if (searchInput.value.trim()) {
        clearTimeout(state.debounceTimer);
        runSearch(searchInput.value.trim(), { reset: true });
      }
    }
  });

  searchResults.addEventListener('click', (e) => {
    const more = e.target.closest('#load-more');
    if (more) {
      const q = searchInput.value.trim();
      if (q) runSearch(q, { reset: false, append: true });
      return;
    }
    const sub = e.target.closest('.result-sub-item');
    if (sub) {
      openResult(Number(sub.dataset.idx), sub.dataset.anchor || '');
      return;
    }
    const item = e.target.closest('.search-result');
    if (item) openResult(Number(item.dataset.idx));
  });

  searchResults.addEventListener('mousemove', (e) => {
    const item = e.target.closest('.search-result');
    if (!item) return;
    const idx = Number(item.dataset.idx);
    if (idx !== state.activeIndex) {
      state.activeIndex = idx;
      searchResults.querySelectorAll('.search-result').forEach((el, i) => {
        el.classList.toggle('active', i === idx);
        el.setAttribute('aria-selected', i === idx ? 'true' : 'false');
      });
    }
  });

  searchDialog.addEventListener('click', (e) => {
    if (e.target === searchDialog) closeSearch(); // click on backdrop
  });

  searchDialog.addEventListener('close', () => {
    clearTimeout(state.debounceTimer);
    if (state.controller) state.controller.abort();
  });

  document.addEventListener('keydown', (e) => {
    if (newLibraryDialog && newLibraryDialog.open) return;
    if (manageLibraryDialog && manageLibraryDialog.open) return;
    const key = e.key.toLowerCase();
    if ((e.ctrlKey || e.metaKey) && key === 'k') {
      e.preventDefault();
      if (searchDialog.open) closeSearch(); else openSearch();
      return;
    }
    if (searchDialog.open) return;
    if (e.key === 'Escape' && document.body.classList.contains('sidebar-open')) {
      closeSidebar();
      return;
    }
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName || '') || document.activeElement?.isContentEditable;
    if (!typing && (e.key === '/' || (key === 'k' && !e.ctrlKey && !e.metaKey && !e.altKey))) {
      e.preventDefault();
      openSearch();
    }
  });

  updateBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    const open = updateMenu.hidden;
    if (open) renderUpdateMenu();
    updateMenu.hidden = !open;
    updateBtn.setAttribute('aria-expanded', String(open));
  });
  updateList.addEventListener('click', (e) => {
    const item = e.target.closest('.update-item');
    if (!item || item.disabled) return;
    updateLibrary(item.dataset.library);
  });
  if (autoUpdateToggle) {
    autoUpdateToggle.addEventListener('change', () => setAutoUpdate(autoUpdateToggle.checked));
  }
  document.addEventListener('click', (e) => {
    if (!e.target.closest('.update-wrap')) closeUpdateMenu();
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !updateMenu.hidden) {
      closeUpdateMenu();
      updateBtn.focus();
    }
  });

  librarySelect.addEventListener('change', async () => {
    if (!librarySelect.value || librarySelect.value === state.library) return;
    state.library = librarySelect.value;
    try { localStorage.setItem('localdocs-library', state.library); } catch (_) { /* ignore */ }
    updateSiteTitle();
    closeUpdateMenu();
    await Promise.all([loadStatus(), loadDocs()]);
    renderUpdateMenu();
    const lib = activeLibrary();
    if (lib) toast(`已切换到数据库「${lib.name}」`);
    if (location.hash && location.hash !== '#/') location.hash = '#/';
    else renderHome();
  });

  window.addEventListener('hashchange', route);

  /* ---------------- boot ---------------- */
  (async () => {
    await loadLibraries();
    await Promise.all([loadStatus(), loadDocs()]);
    route();
    // 默认不自动检查/更新。只有用户手动打开“自动更新”开关后才启动。
    renderAutoUpdateUI();
    if (state.autoUpdate) {
      runAutoUpdate();
      scheduleAutoUpdate();
    }
  })();
})();