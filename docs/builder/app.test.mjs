// Browser-free checks for the config builder page.
//
// app.js is loaded in a bare `window` (no DOM), so these tests exercise the same
// functions the page calls, without a backend or a browser.
import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";

const dir = new URL(".", import.meta.url);
const read = (name) => fs.readFileSync(new URL(name, dir), "utf8");

// A minimal DOM: enough for app.js's render() to run with no browser and no
// backend. Elements record their rendered text/HTML and their listeners.
function element(id) {
  return {
    id,
    innerHTML: "",
    textContent: "",
    value: id === "input-path" ? "document.docx" : "",
    listeners: {},
    addEventListener(type, handler) { this.listeners[type] = handler; },
    getAttribute() { return null; },
    querySelectorAll() { return []; }
  };
}
const elements = new Map();
const document = {
  listeners: {},
  addEventListener(type, handler) { this.listeners[type] = handler; },
  getElementById(id) {
    if (!elements.has(id)) elements.set(id, element(id));
    return elements.get(id);
  },
  querySelectorAll() { return []; }
};

const window = {};
vm.runInNewContext(read("catalogue.js"), { window });
vm.runInNewContext(read("app.js"), { window, document });
const Builder = window.Builder;
const catalogue = window.SUPERDOCUMENTS_CATALOGUE;

assert.ok(Builder, "app.js exposes Builder");
assert.ok(catalogue, "catalogue.js defines the catalogue");

// Every option in the catalogue is rendered by the form.
const markup = Builder.formMarkup(Builder.defaults());
for (const spec of catalogue.options) {
  assert.match(markup, new RegExp(`data-option="${spec.name}"`), `${spec.name} is rendered`);
}

// Defaults produce the bare command.
assert.equal(Builder.cliCommand("document.docx", Builder.defaults()), "superdocuments convert document.docx");

// Non-default choices and switches appear as flags.
const values = Builder.defaults();
values.output = "docling-json";
values.pretty = "true";
values.ocr_max_pages = "5";
const cli = Builder.cliCommand("report.docx", values);
assert.match(cli, /--output docling-json/);
assert.match(cli, /--pretty/);
assert.match(cli, /--ocr-max-pages 5/);
assert.doesNotMatch(cli, /--ocr /);
assert.doesNotMatch(cli, /--ocr-languages/);

// The Rust snippet uses typed literals, not strings.
const rust = Builder.rustSnippet(values);
assert.match(rust, /output: Output::DoclingJson,/);
assert.match(rust, /pretty: true,/);
assert.match(rust, /ocr_max_pages: 5,/);
assert.match(rust, /\.\.ConvertOptions::default\(\)/);

// No serve contract is invented before item 370.
assert.match(Builder.serveRequest(Builder.defaults()), /item 370/);

// Every starting point names real options.
for (const point of catalogue.starting_points) {
  for (const name of Object.keys(point.options)) {
    assert.ok(catalogue.options.some((spec) => spec.name === name), `${point.class}: ${name} exists`);
  }
}
assert.equal((Builder.startingPointMarkup().match(/data-starting-point=/g) || []).length, catalogue.starting_points.length);

// The page is browser-only: no network calls, no backend.
const app = read("app.js");
for (const forbidden of ["fetch(", "XMLHttpRequest", "WebSocket", "navigator.sendBeacon"]) {
  assert.ok(!app.includes(forbidden), `app.js does not use ${forbidden}`);
}
const html = read("index.html");
assert.match(html, /<script src="catalogue\.js">/);
assert.match(html, /<script src="app\.js">/);
assert.doesNotMatch(html, /<form[^>]+action=/);

// The real render() path runs against the stub DOM: every option is in the
// form and the outputs are filled, with no server involved.
document.listeners.DOMContentLoaded();
const form = document.getElementById("options-form").innerHTML;
for (const spec of catalogue.options) {
  assert.match(form, new RegExp(`data-option="${spec.name}"`), `${spec.name} rendered by render()`);
}
assert.equal(document.getElementById("cli-output").textContent, "superdocuments convert document.docx");
assert.match(document.getElementById("rust-output").textContent, /ConvertOptions/);
assert.match(document.getElementById("serve-output").textContent, /item 370/);

console.log(`builder checks passed: ${catalogue.options.length} options, ${catalogue.starting_points.length} starting points`);
