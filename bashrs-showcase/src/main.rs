//! Writes `index.html` to stdout, for `make showcase-bundle`.

fn main() {
    print!("{}", bashrs_showcase::page::index_html());
}
