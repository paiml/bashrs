# Publish the MCP server

Nothing here is automatic. `rash-mcp` 8.3.0 is not yet on crates.io, and the MCP registry has no entry `io.github.paiml/rash`.

## 1. crates.io

`rash-mcp` has the version of the workspace and needs the `bashrs` of the same version, so publish `bashrs` first:

```bash
cargo publish -p rash-mcp --locked
```

## 2. The MCP registry

`rash-mcp/server.json` describes the server. The test `test_1418_the_registry_file_fits_the_crate` holds its version, name and command to those of the crate.

The registry checks that the README of the published crate has the line `mcp-name: io.github.paiml/rash` as visible text, because crates.io removes HTML comments ([package types](https://github.com/modelcontextprotocol/registry/blob/main/docs/modelcontextprotocol-io/package-types.mdx)). Then, with [mcp-publisher](https://github.com/modelcontextprotocol/registry):

```bash
mcp-publisher login github
```

```bash
cd rash-mcp && mcp-publisher publish
```

## 3. Check

```bash
curl -s "https://registry.modelcontextprotocol.io/v0/servers?search=io.github.paiml/rash" | jq
```
