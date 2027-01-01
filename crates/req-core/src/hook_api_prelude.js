// The script API of hooks. Runs once in every fresh context, before the user's script; gives back what `retry()`
// returns. `host` holds the Rust functions, `answer` the response (undefined before the request is sent).
(host, answer) => {
  // Numbers are written as text; anything else is most likely a mistake, such as a variable that does not exist.
  const text = (value, what) => {
    if (typeof value === "string") return value;
    if (typeof value === "number" || typeof value === "boolean" || typeof value === "bigint") return String(value);
    throw new TypeError(`${what} must be text, not ${value === null ? "null" : typeof value}`);
  };
  // `let`, `const` and assignments of a script cannot replace the API by accident.
  const define = (name, value) => Object.defineProperty(globalThis, name, { value: deepFreeze(value), enumerable: true });
  const deepFreeze = (value) => {
    if (value === null || (typeof value !== "object" && typeof value !== "function") || Object.isFrozen(value)) return value;
    Object.freeze(value);
    for (const { value: inner, get, set } of Object.values(Object.getOwnPropertyDescriptors(value))) [inner, get, set].forEach(deepFreeze);
    return value;
  };
  const parsed = (body) => (body === null ? null : JSON.parse(body));

  const responseOf = (raw) => deepFreeze({
    status: raw.status,
    timeMs: raw.timeMs,
    headers: { get: (name) => raw.header(text(name, "the header name")) ?? null },
    text: () => raw.body(),
    json: () => parsed(raw.body()),
  });

  define("request", {
    get method() { return host.method(); },
    set method(value) { host.setMethod(text(value, "the method")); },
    get url() { return host.url(); },
    set url(value) { host.setUrl(text(value, "the URL")); },
    query: {
      get: (name) => host.query(text(name, "the parameter name")) ?? null,
      set: (name, value) => host.setQuery(text(name, "the parameter name"), text(value, `the parameter ${name}`)),
      delete: (name) => host.deleteQuery(text(name, "the parameter name")),
    },
    headers: {
      get: (name) => host.header(text(name, "the header name")) ?? null,
      set: (name, value) => host.setHeader(text(name, "the header name"), text(value, `the header ${name}`)),
      delete: (name) => host.deleteHeader(text(name, "the header name")),
    },
    body: {
      text: () => host.body() ?? null,
      setText: (value) => host.setBody(text(value, "the body")),
      json: () => parsed(host.body() ?? null),
      setJson: (value) => host.setBody(text(JSON.stringify(value), "the body")),
    },
  });

  define("vars", {
    get: (name) => host.value(text(name, "the variable name")) ?? null,
    set: (name, value) => host.setValue(text(name, "the variable name"), text(value, `the variable ${name}`)),
    refresh: async (name) => host.refresh(text(name, "the variable name")),
  });

  define("send", async (path, options) => {
    const vars = Object.entries(options?.vars ?? {}).map(([name, value]) => [name, text(value, `the variable ${name}`)]);
    return responseOf(host.send(text(path, "the path of the request"), vars));
  });

  const again = Object.freeze({});
  if (answer !== undefined) {
    define("response", responseOf(answer));
    define("retry", () => again);
  }

  const encodingOf = (options) => text(options?.encoding ?? "hex", "encoding");
  const hmac = (hash) => (key, data, options) => host.hmac(hash, text(key, "the key"), text(options?.keyEncoding ?? "text", "keyEncoding"), text(data, "the data"), encodingOf(options));
  const digest = (hash) => (data, options) => host.digest(hash, text(data, "the data"), encodingOf(options));
  define("crypto", {
    hmacSha256: hmac("sha256"),
    hmacSha1: hmac("sha1"),
    sha256: digest("sha256"),
    md5: digest("md5"),
    randomUuid: () => host.randomUuid(),
  });

  const ofText = (convert) => (value) => convert(text(value, "the value"));
  define("encoding", {
    base64Encode: ofText(host.base64Encode),
    base64Decode: ofText(host.base64Decode),
    urlEncode: ofText(host.urlEncode),
    urlDecode: ofText(host.urlDecode),
    hexEncode: ofText(host.hexEncode),
  });

  define("time", { now: () => host.now(), iso: () => host.iso() });

  const shown = (value) => {
    if (typeof value !== "object" || value === null || value instanceof Error) return String(value);
    try {
      return JSON.stringify(value) ?? String(value);
    } catch {
      return String(value);
    }
  };
  define("console", { log: (...values) => host.print(values.map(shown).join(" ")) });

  // Text must never become code: no `eval`, no `Function`, also not through the `constructor` of any function.
  for (const sample of [function () {}, async function () {}, function* () {}, async function* () {}]) {
    delete Object.getPrototypeOf(sample).constructor;
  }
  // Clocks beyond `time`, and ways to block the thread or to watch the memory of the engine.
  for (const name of ["eval", "Function", "performance", "SharedArrayBuffer", "Atomics", "WeakRef", "FinalizationRegistry"]) {
    delete globalThis[name];
  }
  return again;
}
