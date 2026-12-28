// Injected at document start. WKWebView has no web-notification UI of its own,
// so route the standard Notification API to the native app, which shows real
// macOS notifications and reports clicks back.
(() => {
  if (window.__webpod) return;
  const post = (m) => { try { window.webkit.messageHandlers.webpod.postMessage(JSON.stringify(m)); } catch (e) {} };
  const live = new Map();
  let seq = 0;

  class PodNotification extends EventTarget {
    constructor(title, options = {}) {
      super();
      this.title = String(title);
      this.body = options.body ? String(options.body) : '';
      this.tag = options.tag || '';
      this.data = options.data === undefined ? null : options.data;
      this.icon = options.icon || '';
      this.silent = !!options.silent;
      this.onclick = this.onclose = this.onshow = this.onerror = null;
      this.__id = ++seq;
      live.set(this.__id, this);
      post({ t: 'notify', id: this.__id, title: this.title, body: this.body });
      setTimeout(() => this.__fire('show'), 0);
    }
    __fire(type) {
      const event = new Event(type);
      const handler = this['on' + type];
      if (typeof handler === 'function') handler.call(this, event);
      this.dispatchEvent(event);
    }
    close() {
      if (live.delete(this.__id)) this.__fire('close');
    }
    static get permission() { return 'granted'; }
    static requestPermission(callback) {
      if (typeof callback === 'function') callback('granted');
      return Promise.resolve('granted');
    }
    static get maxActions() { return 0; }
  }
  window.Notification = PodNotification;

  // Pages that notify through their service worker registration.
  if (window.ServiceWorkerRegistration) {
    ServiceWorkerRegistration.prototype.showNotification = function (title, options) {
      new PodNotification(title, options);
      return Promise.resolve();
    };
  }
  if (navigator.permissions && navigator.permissions.query) {
    const query = navigator.permissions.query.bind(navigator.permissions);
    navigator.permissions.query = (d) =>
      d && d.name === 'notifications' ? Promise.resolve({ state: 'granted', onchange: null }) : query(d);
  }

  window.__webpod = {
    click(id) {
      const n = live.get(id);
      if (n) { window.focus(); n.__fire('click'); }
    },
    // Every icon the page declares, with its pixel size where known, plus its web
    // app manifest (which usually lists the high-resolution ones). The app picks.
    icons() {
      const out = [];
      const sizeOf = (l) => Math.max(0, ...String((l.sizes && l.sizes.value) || '').split(/\s+/).map((s) => parseInt(s, 10) || 0));
      const add = (href, size) => { try { out.push({ url: new URL(href, document.baseURI).href, size }); } catch (e) {} };
      for (const l of document.querySelectorAll('link[rel~="apple-touch-icon"],link[rel~="apple-touch-icon-precomposed"]')) add(l.href, sizeOf(l) || 180);
      for (const l of document.querySelectorAll('link[rel~="icon"]')) add(l.href, sizeOf(l) || (/\.svg(\?|$)/i.test(l.href) ? 512 : 32));
      // Conventional locations many sites serve without declaring them.
      add('/apple-touch-icon.png', 179);
      add('/favicon.ico', 16);
      const manifest = document.querySelector('link[rel="manifest"]');
      return JSON.stringify({ icons: out, manifest: manifest ? manifest.href : null });
    },
  };
})();
