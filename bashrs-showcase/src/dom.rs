//! Connects the controls of the page. Everything they show comes from [`crate::page`].

use crate::page;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Document, Element, HtmlSelectElement, HtmlTextAreaElement};

fn document() -> Result<Document, JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    window.document().ok_or_else(|| "no document".into())
}

fn control(selector: &str) -> Result<Element, JsValue> {
    let found = document()?.query_selector(selector)?;
    found.ok_or_else(|| format!("the page has no {selector}").into())
}

fn script_box() -> Result<HtmlTextAreaElement, JsValue> {
    Ok(control(page::SCRIPT)?.dyn_into()?)
}

/// Show the result for the text in the box.
fn show() -> Result<(), JsValue> {
    let result = control(page::RESULT)?;
    // Stays on the page only if `purify` stops the module
    result.set_inner_html(&page::stopped_html());
    result.set_inner_html(&page::result_html(&script_box()?.value()));
    Ok(())
}

fn choose_example() -> Result<(), JsValue> {
    let list: HtmlSelectElement = control(page::EXAMPLES)?.dyn_into()?;
    if let Some(example) = page::example(&list.value()) {
        script_box()?.set_value(&example.script);
    }
    show()
}

fn copy() -> Result<(), JsValue> {
    let code = page::purified_code(&script_box()?.value());
    let window = web_sys::window().ok_or("no window")?;
    let label = control(page::COPIED)?;
    if !window.is_secure_context() {
        // Only pages over https or from this computer have a clipboard
        label.set_text_content(Some(page::copied(false)));
        return Ok(());
    }
    let written = JsFuture::from(window.navigator().clipboard().write_text(&code));
    wasm_bindgen_futures::spawn_local(async move {
        // A browser may refuse, for example without permission
        label.set_text_content(Some(page::copied(written.await.is_ok())));
    });
    Ok(())
}

fn listen(
    target: &Element,
    event: &str,
    action: impl Fn(web_sys::Event) -> Result<(), JsValue> + 'static,
) -> Result<(), JsValue> {
    let action = Closure::<dyn Fn(web_sys::Event) -> Result<(), JsValue>>::new(action);
    target.add_event_listener_with_callback(event, action.as_ref().unchecked_ref())?;
    // The page needs it for as long as it is open
    action.forget();
    Ok(())
}

/// Called once by `boot.js`.
#[wasm_bindgen]
pub fn start() -> Result<(), JsValue> {
    listen(&control(page::SCRIPT)?, "input", |_| show())?;
    listen(&control(page::EXAMPLES)?, "change", |_| choose_example())?;
    // The button is drawn again with each result, so its parent listens
    listen(&control(page::RESULT)?, "click", |event| {
        let target = event.target().and_then(|t| t.dyn_into::<Element>().ok());
        match target {
            Some(button) if button.matches(page::COPY)? => copy(),
            _ => Ok(()),
        }
    })?;
    script_box()?.set_disabled(false);
    control(page::EXAMPLES)?.remove_attribute("disabled")?;
    show()
}
