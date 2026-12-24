//! Every control of the page, in each browser (GH-1361).

use bashrs_showcase_e2e::{purify, showcase, Tab};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const READY: &str = "!document.getElementById('loading')";

/// Put a script in the box as a paste does, and give the time the page took in ms.
async fn paste(tab: &Tab, script: &str) -> f64 {
    let paste = format!(
        "(() => {{ const box = document.getElementById('script'); box.value = {}; \
         const start = performance.now(); try {{ box.dispatchEvent(new Event('input', {{bubbles: true}})); }} \
         catch (e) {{}} return performance.now() - start; }})()",
        json!(script)
    );
    tab.eval(&paste).await.as_f64().unwrap()
}

async fn status(tab: &Tab) -> String {
    let class = tab
        .eval("document.getElementById('status').className")
        .await;
    class.as_str().unwrap().to_owned()
}

/// The page shows what the command line does with `script`.
async fn agrees(tab: &Tab, script: &str) {
    let shown = tab.text("#purified").await;
    match purify(script) {
        Ok(code) => assert_eq!(shown, code, "{script}"),
        Err(message) => {
            assert_eq!(status(tab).await, "refused", "{script}");
            assert_eq!(shown, "");
            let refusal = tab.text("#status").await;
            let reason = refusal.trim_start_matches("Refused. ");
            assert!(message.contains(reason), "{message}\n{reason}");
        }
    }
}

async fn every_control(mut tab: Tab) {
    let (_server, url) = showcase();
    let started = Instant::now();
    tab.goto(&url).await;
    tab.wait_for(READY).await;
    let load = started.elapsed();
    assert!(load < Duration::from_secs(5), "loaded in {load:?}");
    // Errors that nothing catches, from here on
    let hook = "(() => { window.failures = []; window.onerror = m => { failures.push(String(m)); }; return true; })()";
    tab.eval(hook).await;

    // The list: every example, with its recorded run
    let ids = tab
        .eval("[...document.querySelectorAll('#examples option')].map(o => o.value)")
        .await;
    let ids = ids.as_array().unwrap().clone();
    assert!(ids.len() > 5, "{ids:?}");
    let mut seen = std::collections::BTreeSet::new();
    for id in &ids {
        let choose = format!(
            "(() => {{ const list = document.getElementById('examples'); list.value = {id}; \
             list.dispatchEvent(new Event('change', {{bubbles: true}})); return list.value; }})()"
        );
        assert_eq!(tab.eval(&choose).await, *id);
        let script = tab.eval("document.getElementById('script').value").await;
        let script = script.as_str().unwrap();
        agrees(&tab, script).await;
        let kind = status(&tab).await;
        let recorded = tab.eval("!!document.getElementById('recorded')").await;
        assert_eq!(recorded, json!(kind == "purified"), "{id}");
        assert_eq!(
            tab.eval(
                "document.querySelectorAll('#changes > li').length === \
            document.querySelectorAll('#changes .reasons > li:first-child').length"
            )
            .await,
            json!(true)
        );
        seen.insert(kind);
    }
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        ["purified", "refused"]
    );

    // The list with the keyboard, as a person uses it
    tab.eval("(() => { document.getElementById('examples').selectedIndex = 0; return true; })()")
        .await;
    let before = tab.eval("document.getElementById('script').value").await;
    tab.keys(
        "#examples",
        &tab.text("#examples option:nth-child(2)").await,
    )
    .await;
    let after = tab.eval("document.getElementById('script').value").await;
    assert_ne!(before, after, "the keyboard does not choose an example");

    // The box: real key presses
    paste(&tab, "").await;
    assert_eq!(status(&tab).await, "empty");
    tab.keys("#script", "echo $HOME <b>").await;
    assert_eq!(status(&tab).await, "refused");
    paste(&tab, "").await;
    tab.keys("#script", "[[ $x == a* ]] && echo $x").await;
    assert_eq!(status(&tab).await, "purified");
    agrees(&tab, "[[ $x == a* ]] && echo $x").await;
    assert_ne!(tab.text("#warnings").await, "");

    // Copy
    tab.click("[data-testid=copy]").await;
    tab.wait_for("document.getElementById('copied').textContent !== ''")
        .await;
    let copied = tab.text("#copied").await;
    assert!(
        copied == "Copied" || copied.contains("Select the script"),
        "{copied}"
    );
    let refuse =
        "(() => { navigator.clipboard.writeText = () => Promise.reject('no'); return true; })()";
    tab.eval(refuse).await;
    paste(&tab, "echo $x").await;
    assert_eq!(tab.text("#copied").await, "");
    tab.click("[data-testid=copy]").await;
    tab.wait_for("document.getElementById('copied').textContent.includes('Select the script')")
        .await;
    let accept = "(() => { navigator.clipboard.writeText = t => { window.taken = t; return Promise.resolve(); }; return true; })()";
    tab.eval(accept).await;
    tab.click("[data-testid=copy]").await;
    tab.wait_for("document.getElementById('copied').textContent === 'Copied'")
        .await;
    assert_eq!(
        tab.eval("window.taken").await,
        json!(purify("echo $x").unwrap())
    );

    let http = "(() => { Object.defineProperty(window, 'isSecureContext', {value: false}); return true; })()";
    tab.eval(http).await;
    tab.click("[data-testid=copy]").await;
    tab.wait_for("document.getElementById('copied').textContent.includes('Select the script')")
        .await;

    // Speed: 1 KB in under 100 ms
    let script = "[[ $name == a* ]] && echo \"$name\" ${name#a}\n".repeat(25);
    assert!(script.len() > 1024);
    paste(&tab, &script).await;
    let ms = paste(&tab, &script).await;
    assert_eq!(status(&tab).await, "purified");
    assert!(ms < 100.0, "{ms} ms for 1 KB");
    // The module is loaded once, so this gives the running one
    let ask = "(import('./bashrs_showcase.js').then(m => m.default()) \
               .then(m => { window.used = m.memory.buffer.byteLength; }), true)";
    tab.eval(ask).await;
    tab.wait_for("window.used > 0").await;
    let used = tab.eval("window.used / 1e6").await.as_f64().unwrap();
    assert!(used < 10.0, "{used} MB");
    println!("loaded in {load:?}, 1 KB in {ms:.1} ms, {used:.1} MB of memory");

    // Input that is wrong, odd or large is refused or purified, and the page goes on
    let odd = [
        "echo 'a",
        "echo \"a",
        "echo `a",
        "if",
        "fi",
        "$(",
        "${",
        "((",
        "<<EOF",
        "a <<",
        "\u{0}",
        "\u{feff}echo a",
        "echo é 日本 🦀",
        "\r\n",
        "<script>window.failures.push('ran')</script>",
        "echo '<img src=x onerror=failures.push(1)>'",
    ];
    for script in odd {
        paste(&tab, script).await;
        let kind = status(&tab).await;
        let text = tab.text("#status").await;
        assert!(!text.contains("That is a bug"), "stopped on {script:?}");
        assert!(
            matches!(kind.as_str(), "purified" | "refused" | "empty"),
            "{script:?}: {kind}"
        );
        assert_eq!(
            tab.eval("document.querySelectorAll('#result script, #result img').length")
                .await,
            json!(0)
        );
    }
    paste(&tab, &"echo a\n".repeat(20_000)).await;
    assert!(tab.text("#status").await.contains("64 KB"));
    for (open, close) in [
        ("$(", ")"),
        ("(", ")"),
        ("{ ", "; }"),
        ("$((", "))"),
        ("\"$(", ")\""),
        ("if a; then ", "; fi"),
    ] {
        let deep = format!("{}echo a{}", open.repeat(3000), close.repeat(3000));
        paste(&tab, &deep).await;
        let text = tab.text("#status").await;
        assert!(!text.contains("That is a bug"), "stopped on deep {open:?}");
    }
    paste(&tab, "echo $x").await;
    agrees(&tab, "echo $x").await;

    // On a phone nothing sticks out to the right
    tab.narrow().await;
    tab.wait_for("innerWidth < 600").await;
    let wide = tab
        .eval("document.documentElement.scrollWidth - innerWidth")
        .await;
    assert!(wide.as_f64().unwrap() <= 0.0, "{wide} pixels too wide");

    // Nothing failed unseen, and nothing came from another host
    assert_eq!(tab.eval("window.failures").await, json!([]));
    let hosts = tab
        .eval(
            "[...new Set(performance.getEntriesByType('resource').map(r => new URL(r.name).host))]",
        )
        .await;
    let own = tab.eval("location.host").await;
    assert_eq!(hosts, Value::Array(vec![own]));
    tab.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_1361_every_control_in_chrome() {
    every_control(Tab::chrome().await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_1361_every_control_in_firefox() {
    every_control(Tab::firefox().await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_1361_every_control_in_webkit() {
    every_control(Tab::webkit().await).await;
}

/// Without the module the page says so, and still shows its first example.
#[tokio::test(flavor = "multi_thread")]
async fn test_1361_page_says_when_the_module_does_not_load() {
    let (_server, url) = showcase();
    let mut tab = Tab::chrome().await;
    tab.block("*.wasm").await;
    tab.goto(&url).await;
    tab.wait_for(
        "document.getElementById('loading')?.textContent.includes('could not start') === true",
    )
    .await;
    assert_ne!(tab.text("#purified").await, "");
    assert_eq!(
        tab.eval("document.getElementById('script').disabled").await,
        json!(true)
    );
    tab.close().await;
}
