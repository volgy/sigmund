// Local analysis uses a separate Wasm instance, so file reads and FFTs never block input.
import init, { analyze } from "./sigmund.js";
let ready;
let files = [];
let server = "";
self.onmessage = async ({ data }) => {
    if (typeof data === "string") { server = data; return; }
    if (Array.isArray(data)) { files = data; return; }
    try {
        if (server) {
            const response = await fetch(server + "/api/v1/analysis", {
                method: "POST", body: data, signal: AbortSignal.timeout(30000),
                headers: { "Content-Type": "application/octet-stream" }
            });
            if (!response.ok) throw new Error("Server returned " + response.status);
            const bytes = await response.arrayBuffer();
            self.postMessage(bytes, [bytes]);
        } else {
            ready ??= init();
            await ready;
            const bytes = analyze(data, files);
            self.postMessage(bytes.buffer, [bytes.buffer]);
        }
    } catch (e) { self.postMessage(String(e)); }
};
