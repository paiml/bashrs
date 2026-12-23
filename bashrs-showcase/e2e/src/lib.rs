//! Drives the page of `bashrs showcase` in Chrome (jugar-probar), Firefox (geckodriver) and
//! WebKit (WebKitWebDriver).

use chromiumoxide::cdp::browser_protocol::{
    emulation::SetDeviceMetricsOverrideParams, network::SetBlockedUrLsParams,
};
use jugar_probar::{Browser, BrowserConfig, Page};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A child process that ends with the test.
pub struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn bashrs() -> String {
    std::env::var("BASHRS").expect("BASHRS is the path of the bashrs program")
}

/// `bashrs showcase --serve` on a free port, and the address it prints.
pub fn showcase() -> (Running, String) {
    let mut child = Command::new(bashrs())
        .args(["showcase", "--serve", "--port", "0"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let url = line
        .split(' ')
        .find(|word| word.starts_with("http://"))
        .unwrap();
    let url = url.to_owned();
    (Running(child), url)
}

/// What `bashrs purify` writes for a script, or its error text.
pub fn purify(script: &str) -> Result<String, String> {
    let file = std::env::temp_dir().join(format!("showcase-e2e-{}.sh", std::process::id()));
    std::fs::write(&file, script).unwrap();
    let output = Command::new(bashrs())
        .arg("purify")
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_file(&file).unwrap();
    if output.status.success() {
        Ok(String::from_utf8(output.stdout).unwrap())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

pub enum Tab {
    Chrome {
        _browser: Browser,
        page: Page,
    },
    /// By its WebDriver program
    Driven {
        _driver: Running,
        port: u16,
        session: String,
    },
}

impl Tab {
    pub async fn chrome() -> Self {
        let path = std::env::var("CHROME").unwrap_or("/usr/bin/google-chrome".to_owned());
        // jugar-probar 1.0.4 has this setting the wrong way round
        let config = BrowserConfig::default()
            .with_chromium_path(path)
            .with_headless(false);
        let browser = Browser::launch(config).await.unwrap();
        let page = browser.new_page().await.unwrap();
        Self::Chrome {
            _browser: browser,
            page,
        }
    }

    pub async fn firefox() -> Self {
        let options = json!({"moz:firefoxOptions": {"args": ["-headless"]}});
        Self::driven("geckodriver", options).await
    }

    /// `WEBKIT_DRIVER` can name another program, such as `webkit/driver.sh`.
    pub async fn webkit() -> Self {
        let driver = std::env::var("WEBKIT_DRIVER").unwrap_or("WebKitWebDriver".to_owned());
        let browser = "/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/MiniBrowser";
        let options = json!({"binary": browser, "args": ["--automation"]});
        Self::driven(&driver, json!({"webkitgtk:browserOptions": options})).await
    }

    async fn driven(program: &str, options: Value) -> Self {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let driver = Command::new(program)
            .arg(format!("--port={port}"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("{program}: {e}"));
        let driver = Running(driver);
        let started = Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "{program} does not start"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let wanted = json!({"capabilities": {"alwaysMatch": options}});
        let made = webdriver(port, "POST", "/session", &wanted);
        let session = made["sessionId"]
            .as_str()
            .unwrap_or_else(|| panic!("{made}"))
            .to_owned();
        Self::Driven {
            _driver: driver,
            port,
            session,
        }
    }

    pub async fn goto(&mut self, url: &str) {
        match self {
            Self::Chrome { page, .. } => page.goto(url).await.unwrap(),
            Self::Driven { port, session, .. } => {
                webdriver(
                    *port,
                    "POST",
                    &format!("/session/{session}/url"),
                    &json!({"url": url}),
                );
            }
        }
    }

    /// The value of a JavaScript expression.
    pub async fn eval(&self, expression: &str) -> Value {
        match self {
            Self::Chrome { page, .. } => {
                let result = page.evaluate(expression).await.unwrap();
                result.into_value().unwrap_or(Value::Null)
            }
            Self::Driven { port, session, .. } => {
                let script = json!({"script": format!("return ({expression})"), "args": []});
                webdriver(
                    *port,
                    "POST",
                    &format!("/session/{session}/execute/sync"),
                    &script,
                )
            }
        }
    }

    pub async fn text(&self, selector: &str) -> String {
        let text = format!(
            "document.querySelector({})?.textContent ?? ''",
            json!(selector)
        );
        self.eval(&text).await.as_str().unwrap().to_owned()
    }

    pub async fn wait_for(&self, expression: &str) {
        let started = Instant::now();
        while self.eval(expression).await != json!(true) {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "never true: {expression}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// A click where a person would click.
    pub async fn click(&self, selector: &str) {
        match self {
            Self::Chrome { page, .. } => page.click(selector).await.unwrap(),
            Self::Driven { port, session, .. } => {
                let element = element(*port, session, selector);
                webdriver(*port, "POST", &format!("{element}/click"), &json!({}));
            }
        }
    }

    /// Keys pressed one after the other in the focused control.
    pub async fn keys(&self, selector: &str, text: &str) {
        match self {
            Self::Chrome { page, .. } => {
                let page = page.cdp_page().await.unwrap();
                let found = page.find_element(selector).await.unwrap();
                found.focus().await.unwrap().type_str(text).await.unwrap();
            }
            Self::Driven { port, session, .. } => {
                let element = element(*port, session, selector);
                webdriver(
                    *port,
                    "POST",
                    &format!("{element}/value"),
                    &json!({"text": text}),
                );
            }
        }
    }

    /// A window as wide as a phone, or as narrow as the browser allows.
    pub async fn narrow(&self) {
        match self {
            Self::Chrome { page, .. } => {
                let page = page.cdp_page().await.unwrap();
                let phone = SetDeviceMetricsOverrideParams::new(375, 700, 1.0, true);
                page.execute(phone).await.unwrap();
            }
            Self::Driven { port, session, .. } => {
                let size = json!({"width": 375, "height": 700});
                webdriver(
                    *port,
                    "POST",
                    &format!("/session/{session}/window/rect"),
                    &size,
                );
            }
        }
    }

    /// Only in Chrome: requests for matching addresses fail, as without a network.
    pub async fn block(&self, pattern: &str) {
        let Self::Chrome { page, .. } = self else {
            panic!("only Chrome can block requests");
        };
        let page = page.cdp_page().await.unwrap();
        page.execute(SetBlockedUrLsParams::new(vec![pattern.to_owned()]))
            .await
            .unwrap();
    }

    pub async fn close(self) {
        match self {
            Self::Chrome {
                _browser: browser, ..
            } => browser.close().await.unwrap(),
            Self::Driven { port, session, .. } => {
                webdriver(port, "DELETE", &format!("/session/{session}"), &json!({}));
            }
        }
    }
}

fn element(port: u16, session: &str, selector: &str) -> String {
    let query = json!({"using": "css selector", "value": selector});
    let found = webdriver(port, "POST", &format!("/session/{session}/element"), &query);
    let id = found.as_object().and_then(|o| o.values().next()?.as_str());
    let id = id.unwrap_or_else(|| panic!("no {selector}: {found}"));
    format!("/session/{session}/element/{id}")
}

/// One WebDriver command.
fn webdriver(port: u16, method: &str, path: &str, body: &Value) -> Value {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = body.to_string();
    let length = body.len();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let mut answer: Value = serde_json::from_str(body).unwrap();
    assert!(
        head.starts_with("HTTP/1.1 200"),
        "{method} {path}: {answer}"
    );
    answer["value"].take()
}
