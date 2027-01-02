// Put around every Mangayomi source written in JavaScript: the classes that
// such sources expect. Pages are read with cheerio, inside the same engine.
// The app fills in the marks: the id and the description, and the code.
(function () {
  const __SOURCE_ID = __ID__;
  const __INFO = __SOURCE__;
  const __cheerio = globalThis.__cheerio;
  const __defaults = {};
  const __changed = {};

  const __say = level => (...args) => globalThis.__console(__SOURCE_ID, level, args);
  const console = {
    log: __say('log'), warn: __say('warn'), error: __say('error'),
    info: __say('info'), debug: __say('debug'),
  };

  Object.assign(String.prototype, {
    substringAfter(mark) {
      const at = this.indexOf(mark);
      return at < 0 ? String(this) : this.substring(at + mark.length);
    },
    substringAfterLast(mark) { return this.split(mark).pop(); },
    substringBefore(mark) {
      const at = this.indexOf(mark);
      return at < 0 ? String(this) : this.substring(0, at);
    },
    substringBeforeLast(mark) {
      const at = this.lastIndexOf(mark);
      return at < 0 ? String(this) : this.substring(0, at);
    },
  });

  // A small XPath: paths of names, with conditions that sources use.
  function __parts(text, mark) {
    const parts = [];
    let depth = 0, quote = '', from = 0;
    for (let i = 0; i < text.length; i++) {
      const ch = text[i];
      if (quote) { if (ch === quote) quote = ''; continue; }
      if (ch === '"' || ch === "'") quote = ch;
      else if (ch === '[' || ch === '(') depth++;
      else if (ch === ']' || ch === ')') depth--;
      else if (!depth && text.startsWith(mark, i)) {
        parts.push(text.slice(from, i));
        i += mark.length - 1;
        from = i + 1;
      }
    }
    parts.push(text.slice(from));
    return parts;
  }

  // What is between the first bracket and the one that closes it.
  function __inBrackets(text) {
    let depth = 0, quote = '';
    for (let i = 0; i < text.length; i++) {
      const ch = text[i];
      if (quote) { if (ch === quote) quote = ''; continue; }
      if (ch === '"' || ch === "'") quote = ch;
      else if (ch === '[') depth++;
      else if (ch === ']' && --depth === 0) return text.slice(1, i);
    }
    return text.slice(1);
  }

  const __isTag = node => node && (node.type === 'tag' || node.type === 'script' || node.type === 'style');
  const __textOf = node => node.type === 'text' ? node.data
    : (node.children || []).map(__textOf).join('');

  function __value(text, node) {
    text = text.trim();
    const quoted = /^(["'])(.*)\1$/s.exec(text);
    if (quoted) return quoted[2];
    if (text[0] === '@') return (node.attribs || {})[text.slice(1)];
    if (text === 'text()' || text === '.' || text === 'string()') return __textOf(node);
    if (/^-?\d+(\.\d+)?$/.test(text)) return Number(text);
    const call = /^normalize-space\((.*)\)$/s.exec(text);
    if (call) return String(__value(call[1] || '.', node) ?? '').replace(/\s+/g, ' ').trim();
    const child = (node.children || []).find(other => __isTag(other) && other.name === text);
    return child && __textOf(child);
  }

  function __fits(rule, node, place, count) {
    rule = rule.trim();
    for (const [mark, all] of [[' or ', false], [' and ', true]]) {
      const parts = __parts(rule, mark);
      if (parts.length > 1) {
        return all ? parts.every(part => __fits(part, node, place, count))
          : parts.some(part => __fits(part, node, place, count));
      }
    }
    const not = /^not\((.*)\)$/s.exec(rule);
    if (not) return !__fits(not[1], node, place, count);
    if (/^\d+$/.test(rule)) return place === Number(rule);
    if (rule === 'last()') return place === count;
    const call = /^(contains|starts-with)\((.*)\)$/s.exec(rule);
    if (call) {
      const [where, what] = __parts(call[2], ',').map(part => String(__value(part, node) ?? ''));
      return call[1] === 'contains' ? where.includes(what) : where.startsWith(what);
    }
    for (const mark of ['!=', '<=', '>=', '=', '<', '>']) {
      const parts = __parts(rule, mark);
      if (parts.length !== 2) continue;
      const [left, right] = parts.map(part => part.trim() === 'position()' ? place : __value(part, node));
      if (left === undefined) return false;
      switch (mark) {
        case '=': return String(left) === String(right);
        case '!=': return String(left) !== String(right);
        case '<': return left < right;
        case '>': return left > right;
        case '<=': return left <= right;
        default: return left >= right;
      }
    }
    const value = __value(rule, node);
    return value !== undefined && value !== '';
  }

  const __inside = node => (node.children || []).flatMap(child => [child, ...__inside(child)]);

  function __xpath(root, text) {
    let found = [];
    for (const path of __parts(text, '|')) {
      let nodes = [root], deep = false;
      for (let step of __parts(path.trim().replace(/^\./, ''), '/')) {
        step = step.trim();
        if (!step) { deep = true; continue; }
        const [, axis = '', name, rules] = /^(?:([a-z-]+)::)?([^[]*)((?:\[.*\])*)$/s.exec(step);
        const next = [];
        for (const node of nodes) {
          const places = deep ? [node, ...__inside(node)] : [node];
          for (const place of places) {
            if (name[0] === '@' || axis === 'attribute') {
              const value = (place.attribs || {})[name.replace('@', '')];
              if (value !== undefined) next.push({ type: 'text', data: value });
              continue;
            }
            const siblings = place.parent ? place.parent.children : [];
            let some = name === '.' ? [place] : name === '..' || axis === 'parent' ? [place.parent]
              : axis === 'following-sibling' ? siblings.slice(siblings.indexOf(place) + 1)
              : axis === 'preceding-sibling' ? siblings.slice(0, siblings.indexOf(place)).reverse()
              : axis === 'descendant' ? __inside(place) : place.children || [];
            some = some.filter(other => other && (name === 'text()' ? other.type === 'text'
              : name === 'node()' || name[0] === '.' ? true
              : __isTag(other) && (name === '*' || other.name === name.toLowerCase())));
            let rest = rules;
            while (rest) {
              const rule = __inBrackets(rest);
              rest = rest.slice(rule.length + 2);
              const count = some.length;
              some = some.filter((other, index) => __fits(rule, other, index + 1, count));
            }
            next.push(...some);
          }
        }
        nodes = [...new Set(next)];
        deep = false;
      }
      found.push(...nodes);
    }
    return found.map(node => __textOf(node).trim());
  }

  class Element {
    constructor($, node) { this.$ = $; this.node = node; }
    __all(list) { return list.toArray().filter(__isTag).map(node => new Element(this.$, node)); }
    __one(list) { return new Element(this.$, list.toArray().find(__isTag)); }
    get __me() { return this.$ && this.node ? this.$(this.node) : null; }
    get text() { return this.node ? __textOf(this.node).trim() : ''; }
    get outerHtml() { return this.node ? this.$.html(this.node) : ''; }
    get innerHtml() { return this.node ? this.__me.html() ?? '' : ''; }
    get className() { return this.attr('class'); }
    get localName() { return this.node?.name ?? ''; }
    get namespaceUri() { return this.node ? 'http://www.w3.org/1999/xhtml' : ''; }
    __first(rule) { return rule.exec(this.outerHtml)?.[1] ?? ''; }
    get getSrc() { return this.__first(/src="([^"]+)"/); }
    get getImg() { return this.__first(/img="([^"]+)"/); }
    get getHref() { return this.__first(/href="([^"]+)"/); }
    get getDataSrc() { return this.__first(/data-src="([^"]+)"/); }
    get previousElementSibling() { return this.node ? this.__one(this.__me.prev()) : this; }
    get nextElementSibling() { return this.node ? this.__one(this.__me.next()) : this; }
    get children() { return this.node ? this.__all(this.__me.children()) : []; }
    getElementsByTagName(name) { return this.select(name); }
    getElementsByClassName(names) {
      return this.select(String(names).trim().split(/\s+/).map(name => '.' + name).join(''));
    }
    xpath(path) {
      try { return this.node ? __xpath(this.node, String(path)) : []; } catch (_) { return []; }
    }
    xpathFirst(path) { return this.xpath(path)[0] ?? ''; }
    attr(name) { return this.node?.attribs?.[name] ?? ''; }
    hasAttr(name) { return this.node?.attribs?.[name] !== undefined; }
    // A selector that makes no sense finds nothing, as in the mobile app.
    select(selector) {
      try { return this.node ? this.__all(this.__me.find(String(selector))) : []; } catch (_) { return []; }
    }
    selectFirst(selector) { return this.select(selector)[0] ?? new Element(this.$, null); }
  }

  class Document extends Element {
    constructor(html) {
      const $ = __cheerio.load(String(html ?? ''));
      super($, $.root()[0]);
      this.html = html;
    }
    get body() { return this.__one(this.$('body')); }
    get head() { return this.__one(this.$('head')); }
    get documentElement() { return this.__one(this.$('html')); }
    get parent() { return new Element(this.$, null); }
    get outerHtml() { return this.$.html(); }
    getElementById(id) {
      return this.__one(this.$('*').filter((_, node) => node.attribs?.id === String(id)));
    }
  }

  const __browser = 'Mozilla/5.0 (Linux; Android 14; Mobile) AppleWebKit/537.36 '
    + '(KHTML, like Gecko) Chrome/124.0 Mobile Safari/537.36';

  class Client {
    constructor(options) { this.reqcopyWith = options; }
    async __send(method, url, headers, body) {
      const all = {};
      for (const [name, value] of Object.entries(headers ?? {})) all[name] = String(value);
      if (!Object.keys(all).some(name => name.toLowerCase() === 'user-agent')) all['User-Agent'] = __browser;
      if (body != null && typeof body !== 'string') {
        body = JSON.stringify(body);
        if (!Object.keys(all).some(name => name.toLowerCase() === 'content-type')) {
          all['Content-Type'] = 'application/json';
        }
      }
      const page = await globalThis.__fetch(__SOURCE_ID, String(url), {
        method, headers: all, body,
        followRedirects: this.reqcopyWith?.followRedirects !== false,
      });
      return {
        body: page.body, headers: page.headers, statusCode: page.status,
        reasonPhrase: page.statusText, isRedirect: page.status >= 300 && page.status < 400,
        persistentConnection: true, request: { url: page.url, method },
      };
    }
    head(url, headers) { return this.__send('HEAD', url, headers); }
    get(url, headers) { return this.__send('GET', url, headers); }
    post(url, headers, body) { return this.__send('POST', url, headers, body); }
    put(url, headers, body) { return this.__send('PUT', url, headers, body); }
    delete(url, headers, body) { return this.__send('DELETE', url, headers, body); }
    patch(url, headers, body) { return this.__send('PATCH', url, headers, body); }
  }

  const __setting = key => [__changed, globalThis.__settings[__SOURCE_ID] ?? {}, __defaults]
    .find(values => Object.hasOwn(values, key))?.[key];

  class SharedPreferences {
    get(key, otherwise) { return __setting(String(key)) ?? otherwise; }
    getString(key, otherwise) { return String(__setting(String(key)) ?? otherwise ?? ''); }
    setString(key, value) { __changed[String(key)] = value ?? ''; return true; }
  }

  const __lacks = name => { throw new Error('missing method: ' + name); };
  class MProvider {
    get source() { return { ...__INFO }; }
    get supportsLatest() { return __lacks('supportsLatest'); }
    getHeaders() { return __lacks('getHeaders'); }
    async getPopular() { return __lacks('getPopular'); }
    async getLatestUpdates() { return __lacks('getLatestUpdates'); }
    async search() { return __lacks('search'); }
    async getDetail() { return __lacks('getDetail'); }
    async getPageList() { return __lacks('getPageList'); }
    async getVideoList() { return __lacks('getVideoList'); }
    async getHtmlContent() { return __lacks('getHtmlContent'); }
    async cleanHtmlContent() { return __lacks('cleanHtmlContent'); }
    getFilterList() { return __lacks('getFilterList'); }
    getSourcePreferences() { return __lacks('getSourcePreferences'); }
  }

  const unpackJs = globalThis.unpackJs;

  const __extension = (function () {
    __CODE__
    ;return new DefaultExtension();
  })();

  try {
    for (const item of __extension.getSourcePreferences() ?? []) {
      if (item?.key == null) continue;
      const list = item.listPreference;
      const value = list ? list.entryValues?.[list.valueIndex ?? 0]
        : item.multiSelectListPreference ? item.multiSelectListPreference.values ?? []
        : (item.editTextPreference ?? item.switchPreferenceCompat ?? item.checkBoxPreference)?.value;
      if (value !== undefined) __defaults[item.key] = value;
    }
  } catch (_) { /* a source without settings */ }

  const __all = {};
  for (const name of ['getPopular', 'getLatestUpdates', 'search', 'getDetail', 'getPageList',
    'getVideoList', 'getHtmlContent', 'cleanHtmlContent', 'getFilterList', 'getSourcePreferences']) {
    __all[name] = (...args) => __extension[name](...args);
  }
  globalThis.__providers[__SOURCE_ID] = __all;
})();
