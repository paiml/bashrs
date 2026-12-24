# Try Purify in a Browser

`bashrs showcase` is a page that purifies a script as you type. The page of the latest release is at <https://paiml.github.io/bashrs/showcase/>. It shows the changed lines, the reason for each change, the warnings, and the line and feature when `purify` refuses a script.

```bash
bashrs showcase --serve          # at http://127.0.0.1:8080/, until Ctrl-C
bashrs showcase --serve --port 0 # on a free port, which it prints
bashrs showcase site/purify      # writes the four files of the page to a folder
```

`--serve` answers this computer only. Browsers do not run the page from a file, so put a written folder on a web server.

What to know about the page:

- It is the same `purify` as the command line, compiled to WebAssembly. A script you type stays in the browser.
- A browser cannot run shell scripts. For the examples, the page shows the recorded result of `bashrs corpus purify`: what `bash` printed for the original and `sh` for the purified script. For a script you type there is no such record.
- It takes scripts up to 64 KB. The command line has no such limit.
- `bashrs showcase` replaces files only in a folder that an earlier `bashrs showcase` wrote. Otherwise it stops and changes nothing.
