// LLP 1162 D1, D2: the answer records the order its fetches resume in.
const delivered: string[] = [];
let tail: Promise<void> = Promise.resolve();

function serial<T>(fn: () => Promise<T>): Promise<T> {
  const next = tail.then(fn, fn);
  tail = next.then(
    () => undefined,
    () => undefined
  );
  return next;
}

async function read(origin: string, path: string, method: string): Promise<string> {
  const response = await fetch(`${origin}/${path}`, method === "POST" ? {
    method,
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ query: "query Row($id: ID!) { row(id: $id) { id } }", variables: { id: path } }),
  } : { method });
  const text = await response.text();
  delivered.push(path);
  return text;
}

const sharedScope = new AbortController();
async function statusOnly(origin: string) {
  return (await fetch(origin + "/body", { signal: sharedScope.signal })).status;
}

(globalThis as any).exact = {
  abi: 1,
  appId: "test.network",
  grants: "net.fetch http:\nfs.read app:/data\nfs.write app:/data\n",
  async answer(source: string, args: unknown[], _store: unknown, storage: any) {
    const origin = String(args[0]);
    if (source === "readBody") {
      const response = await fetch(origin + "/body");
      const reader = response.body!.getReader();
      await fetch(origin + "/head-" + response.status);
      const first = await reader.read();
      await fetch(origin + "/first-" + first.value![0]);
      const tail = Array.from(first.value!.subarray(1));
      for (;;) {
        const chunk = await reader.read();
        if (chunk.done) break;
        tail.push(...chunk.value);
      }
      return { text: tail.join(","), order: "" };
    }
    if (source === "wholeBody") {
      const text = await (await fetch(origin + "/large")).text();
      return { text: String(text.length), order: text.slice(262139, 262142) };
    }
    if (source === "pausedBody") {
      const response = await fetch(origin + "/large");
      const other = await fetch(origin + "/probe");
      if (await other.text() !== "ready") throw new Error("another request was held by the reader");
      const reader = response.body!.getReader();
      let size = 0;
      for (;;) {
        const chunk = await reader.read();
        if (chunk.done) break;
        for (let i = 0; i < chunk.value.length; i++) {
          if (chunk.value[i] !== ((size + i) % 251)) throw new Error("a resumed byte differed");
        }
        size += chunk.value.length;
      }
      return { text: String(size), order: "" };
    }
    if (source === "abandonBody") {
      const status = await statusOnly(origin);
      // Cross collection and turn boundaries while the request signal stays live.
      for (let turn = 0; turn < 4; turn++) {
        const garbage = Array.from({ length: 16384 }, (_, i) => ({ i }));
        await (globalThis as any).scheduler.yield();
        if (garbage.length !== 16384) throw new Error("incomplete turn");
      }
      return { text: String(status), order: String(sharedScope.signal.aborted) };
    }
    if (source === "cancelBody") {
      const controller = new AbortController();
      const response = await fetch(origin + "/body", { signal: controller.signal });
      if (args[1] === "abort-idle") {
        const reader = response.body!.getReader();
        const closed = reader.closed.then(() => { throw new Error("aborted reader closed normally"); }, error => error);
        await fetch(origin + "/abort");
        controller.abort(new Error("stopped between reads"));
        if (await closed !== controller.signal.reason) throw new Error("idle reader lost the abort reason");
      } else if (args[1] !== "cancel") {
        const reader = args[1] === "abort" ? response.body!.getReader() : null;
        if (reader) await reader.read();
        const pending = (reader ? reader.read() : response.text()).then(() => { throw new Error("cancelled read resolved"); }, error => error);
        await fetch(origin + "/abort");
        controller.abort(new Error("stopped"));
        if ((await pending) !== controller.signal.reason) throw new Error("lost abort reason");
      } else {
        await response.body!.cancel();
      }
      return { text: String(response.status), order: "" };
    }
    if (source === "batch") {
      const values = await Promise.all(Array.from({ length: Number(args[1]) }, (_, i) =>
        read(origin, String(i), String(args[2]))));
      return { text: values.join("/"), order: delivered.join("/") };
    }
    if (source === "one") {
      const text = args[3] === false ? "idle" : await read(origin, String(args[1]), String(args[2]));
      return { text, order: delivered.join("/") };
    }
    if (source === "independent") {
      // args[1] is "<maxResponseBytes>-<n>": a lane-1 request held at the server.
      const maxResponseBytes = Number(String(args[1]).split("-")[0]);
      const response = await fetch(origin + "/wait", { exactIndependentHttp: { maxResponseBytes } });
      return { text: String(response.status), order: "" };
    }
    if (source === "serial") {
      const label = String(args[0]);
      const mode = String(args[1]);
      return serial(async () => {
        if (mode === "storage") {
          await storage.fs.readdir(storage.fs.directories.data);
        } else {
          await (globalThis as any).scheduler.yield();
        }
        return { text: label, order: `${mode}:${label}` };
      });
    }
    throw { kind: "UnknownSource", message: source };
  },
};
