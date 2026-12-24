# bashrs-oracle

Sorts the errors of shell scripts into categories, for
[bashrs](https://github.com/paiml/bashrs), and suggests a fix for each category.

## Usage

`ErrorClassifier` looks for known words in the message and needs no training:

```rust
use bashrs_oracle::{ErrorCategory, ErrorClassifier};

let classifier = ErrorClassifier::new();
let category = classifier.classify_by_keywords("sh: 1: foo: command not found");
assert_eq!(category, ErrorCategory::CommandNotFound);
println!("{}", category.fix_suggestion());
```

`Oracle::load_or_train` gives a random forest from
[aprender](https://crates.io/crates/aprender) that also looks at the exit
status and the command. It is trained on examples that this crate generates,
and runs on the CPU.

## Categories

They are about syntax, commands, files, variables, processes, and pipes with
redirects. The enum `ErrorCategory` lists all 22, and has `Unknown` for the rest.

## License

MIT
