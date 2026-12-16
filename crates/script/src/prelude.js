// The `pilot` API that model-written scripts see. Loaded before every script.
//
// Everything goes through one host function, __host_call(op, json) -> json, which the
// Rust side gates: every action is checked by the safety policy before it runs.
// Calls are synchronous: they block until the action is done.
"use strict";
(() => {
  const hostCall = globalThis.__host_call;
  delete globalThis.__host_call;

  const call = (op, args) => JSON.parse(hostCall(op, JSON.stringify(args ?? {})));

  // A selector is a string (text match) or an object:
  // { text, role, id, value, exact, visible, nth }
  const toQuery = (sel) => (typeof sel === "string" ? { text: sel } : { ...sel });

  const describe = (q) => JSON.stringify(q);

  class Element {
    constructor(app, query, info) {
      this.app = app;
      this.query = query;
      Object.assign(this, info);
      Object.freeze(this.query);
    }

    act(op, extra) {
      return call("act", { app: this.app.spec, query: this.query, op, ...extra });
    }

    /** AXPress: buttons, checkboxes, menu items, links. No cursor movement. */
    press() { return this.act("press"); }
    /** Press if the element supports it; otherwise a real click at its center. */
    click() { return this.act("click"); }
    /** Replace the text of a field (no key events are sent). */
    setValue(text) { return this.act("set", { attr: "AXValue", value: String(text) }); }
    /** Focus the element. A text field's contents become selected. */
    focus() { return this.act("set", { attr: "AXFocused", value: true }); }
    /** Select a row or list item. */
    select() { return this.act("set", { attr: "AXSelected", value: true }); }
    /** Move a scroll bar or slider to a position from 0 to 1 (scroll bars). */
    setPosition(fraction) { return this.act("set", { attr: "AXValue", value: Number(fraction) }); }
    /** Any AX action by name, e.g. "AXShowMenu". */
    perform(action) { return this.act("action", { name: action }); }
    /**
     * Focus, then type with background key events. Replaces the field's text, or with
     * { append: true } adds to the end. Use this when an app ignores setValue().
     */
    type(text, { append = false } = {}) {
      this.focus();
      this.act("select_text", { value: append ? "end" : "all" });
      return this.app.type(text);
    }
    /** Fresh values (label, value, bounds...) for this element. */
    refresh() { return this.app.find(this.query); }
  }

  class App {
    constructor(info) {
      Object.assign(this, info);
      this.spec = info.bundle_id ?? String(info.pid);
    }

    /** All matching elements in the app's focused window. */
    findAll(sel) {
      const query = toQuery(sel);
      const hits = call("find", { app: this.spec, query });
      return hits.map((info, i) => new Element(this, { ...query, nth: query.nth ?? i }, info));
    }

    /** Exactly one matching element; throws on none or several (unless `nth` is given). */
    find(sel) {
      const query = toQuery(sel);
      const hits = call("find", { app: this.spec, query });
      if (query.nth !== undefined) {
        if (!hits[query.nth]) throw new Error(`no match #${query.nth} for ${describe(query)}`);
        return new Element(this, query, hits[query.nth]);
      }
      if (hits.length === 0) throw new Error(`nothing matches ${describe(query)}`);
      if (hits.length > 1) {
        const list = hits.slice(0, 5).map((h) => `${h.role} ${h.label ?? h.value ?? h.identifier ?? ""}`);
        throw new Error(`${hits.length} elements match ${describe(query)}: ${list.join("; ")}. Narrow it or pass nth.`);
      }
      return new Element(this, { ...query, nth: 0 }, hits[0]);
    }

    exists(sel) {
      return call("find", { app: this.spec, query: toQuery(sel) }).length > 0;
    }

    /** Wait until something matches; returns it. Throws after timeoutMs (default 3000). */
    waitFor(sel, { timeoutMs = 3000 } = {}) {
      const query = toQuery(sel);
      const info = call("wait", { app: this.spec, query, timeout_ms: timeoutMs });
      return new Element(this, { ...query, nth: 0 }, info);
    }

    /** Type into the app's focused element with background key events. */
    type(text) { return call("type", { app: this.spec, text: String(text) }); }

    /** Compact element list of the focused window, as the model sees it. */
    tree() { return call("find", { app: this.spec, query: {} }); }
  }

  const pilot = {
    /** An app by bundle ID, name or pid. */
    app(spec) { return new App(call("app", { spec: String(spec) })); },
    apps() { return call("apps"); },
    log(...parts) {
      call("log", { message: parts.map((p) => (typeof p === "string" ? p : JSON.stringify(p))).join(" ") });
    },
    sleep(ms) { call("sleep", { ms }); },
    /** Hand one step to the screenshot-based computer-use loop. Returns its summary. */
    computerUse(goal) { return call("computer_use", { goal: String(goal) }); },
  };

  globalThis.pilot = Object.freeze(pilot);
  globalThis.console = Object.freeze({ log: pilot.log, info: pilot.log, warn: pilot.log, error: pilot.log });
})();
