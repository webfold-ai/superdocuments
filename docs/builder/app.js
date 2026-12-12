/* The config builder: no backend, no network, no build step. */
(function (root) {
  "use strict";

  var CATALOGUE = root.SUPERDOCUMENTS_CATALOGUE || null;

  function fields() {
    return CATALOGUE ? CATALOGUE.options : [];
  }

  function field(name) {
    return fields().filter(function (spec) { return spec.name === name; })[0] || null;
  }

  function defaults() {
    var values = {};
    fields().forEach(function (spec) { values[spec.name] = spec.default; });
    return values;
  }

  function isDefault(spec, value) {
    return String(value) === String(spec.default);
  }

  /* The CLI flag fragment for one option, or null when it is the default. */
  function cliFragment(spec, value) {
    if (isDefault(spec, value)) return null;
    if (spec.kind === "bool") return value === "true" ? "--" + spec.flag : null;
    return "--" + spec.flag + " " + quote(value);
  }

  function quote(value) {
    return /^[A-Za-z0-9_./+-]+$/.test(value) ? value : JSON.stringify(value);
  }

  function cliCommand(input, values) {
    var parts = ["superdocuments convert", quote(input || "<input>")];
    fields().forEach(function (spec) {
      var fragment = cliFragment(spec, values[spec.name]);
      if (fragment) parts.push(fragment);
    });
    return parts.join(" ");
  }

  function rustLiteral(spec, value) {
    if (spec.kind === "choice") {
      var choice = (spec.choices || []).filter(function (item) { return item.value === value; })[0];
      return choice ? choice.rust : JSON.stringify(value);
    }
    if (spec.kind === "bool" || spec.kind === "number") return String(value);
    return spec.rust_template.replace("{}", value);
  }

  function rustSnippet(values) {
    var lines = [
      "use superdocuments::convert_options::{ConvertOptions, Output};",
      "",
      "let options = ConvertOptions {"
    ];
    fields().forEach(function (spec) {
      if (isDefault(spec, values[spec.name])) return;
      lines.push("    " + spec.name + ": " + rustLiteral(spec, values[spec.name]) + ",");
    });
    lines.push("    ..ConvertOptions::default()");
    lines.push("};");
    lines.push("let converted = convert_path_with(&options, Path::new(\"document.docx\"))?;");
    return lines.join("\n");
  }

  function serveRequest(values) {
    if (!CATALOGUE || !CATALOGUE.serve_api) {
      return "Not available yet: item 370 defines the serve API.\nNo request is shown rather than inventing a contract.";
    }
    return JSON.stringify(values, null, 2);
  }

  function fieldMarkup(spec, value) {
    var id = "opt-" + spec.name;
    var control;
    if (spec.kind === "bool") {
      control = '<input id="' + id + '" type="checkbox" data-option="' + spec.name + '"' +
        (value === "true" ? " checked" : "") + ">";
    } else if (spec.kind === "choice") {
      control = '<select id="' + id + '" data-option="' + spec.name + '">' +
        spec.choices.map(function (choice) {
          return '<option value="' + choice.value + '"' +
            (choice.value === value ? " selected" : "") + ">" + choice.value + "</option>";
        }).join("") + "</select>";
    } else {
      var type = spec.kind === "number" ? "number" : "text";
      control = '<input id="' + id + '" type="' + type + '" data-option="' + spec.name +
        '" value="' + String(value).replace(/"/g, "&quot;") + '">';
    }
    return '<label class="field">' +
      '<span class="field-name">--' + spec.flag + "</span>" +
      control +
      '<span class="field-doc">' + spec.doc + " (default: " + spec.default + ")</span>" +
      "</label>";
  }

  function formMarkup(values) {
    return fields().map(function (spec) {
      return fieldMarkup(spec, values[spec.name]);
    }).join("");
  }

  function startingPointMarkup() {
    if (!CATALOGUE) return "";
    return CATALOGUE.starting_points.map(function (point, index) {
      return '<button type="button" class="starting-point" data-starting-point="' + index + '">' +
        "<strong>" + point.class + "</strong>" +
        "<span>" + point.why + "</span>" +
        '<code>' + point.fixture + "</code>" +
        (point.requires.length ? '<em>needs ' + point.requires.join(", ") + "</em>" : "") +
        "</button>";
    }).join("");
  }

  function render() {
    if (typeof document === "undefined" || !CATALOGUE) return;
    var values = defaults();
    var form = document.getElementById("options-form");
    var starts = document.getElementById("starting-point-list");
    var input = document.getElementById("input-path");

    function outputs() {
      document.getElementById("cli-output").textContent = cliCommand(input.value, values);
      document.getElementById("rust-output").textContent = rustSnippet(values);
      document.getElementById("serve-output").textContent = serveRequest(values);
    }

    function drawForm() {
      form.innerHTML = formMarkup(values);
    }

    form.addEventListener("input", function (event) {
      var name = event.target.getAttribute("data-option");
      if (!name) return;
      var spec = field(name);
      values[name] = event.target.type === "checkbox"
        ? (event.target.checked ? "true" : "false")
        : event.target.value;
      if (spec) outputs();
    });
    input.addEventListener("input", outputs);

    starts.innerHTML = startingPointMarkup();
    starts.addEventListener("click", function (event) {
      var button = event.target.closest("[data-starting-point]");
      if (!button) return;
      var point = CATALOGUE.starting_points[Number(button.getAttribute("data-starting-point"))];
      Object.keys(point.options).forEach(function (name) { values[name] = String(point.options[name]); });
      drawForm();
      outputs();
    });

    document.querySelectorAll("[data-copy]").forEach(function (button) {
      button.addEventListener("click", function () {
        var target = document.getElementById(button.getAttribute("data-copy") + "-output");
        if (navigator.clipboard && target) navigator.clipboard.writeText(target.textContent);
      });
    });

    drawForm();
    outputs();
  }

  root.Builder = {
    fields: fields,
    defaults: defaults,
    cliCommand: cliCommand,
    rustSnippet: rustSnippet,
    serveRequest: serveRequest,
    formMarkup: formMarkup,
    startingPointMarkup: startingPointMarkup,
    render: render
  };

  if (typeof document !== "undefined" && document.addEventListener) {
    document.addEventListener("DOMContentLoaded", render);
  }
})(typeof window === "undefined" ? this : window);
