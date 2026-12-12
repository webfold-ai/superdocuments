# Superdocuments config builder

A browser-only page that writes the `superdocuments convert` command, the
equivalent Rust snippet and (once item 370 defines the API) the serve request
for the same options.

- `index.html`, `app.js`, `style.css` - the page. No framework, no network, no
  backend; it works from `file://`.
- `catalogue.js` - the option catalogue, generated from the typed
  `ConvertOptions` struct in `src/convert_options.rs`. Do not edit it by hand.
- `app.test.mjs` - the page's checks, run with `node app.test.mjs` (no install).

## Regenerating the catalogue

The catalogue is derived from the options struct; the drift test in
`tests/config_builder.rs` fails when this file is stale. From a build of the
crate:

```sh
cargo run --bin superdocuments -- options --json > /tmp/catalogue.json
printf 'window.SUPERDOCUMENTS_CATALOGUE = %s;\n' "$(cat /tmp/catalogue.json)" > docs/builder/catalogue.js
```

## Serving

`docs/build.sh` writes the static site to `docs/dist`; `docs/wrangler.toml`
carries the Cloudflare Pages settings. The page itself never calls a server.
