//! The tools of the server.

pub mod installer;
pub mod lint;
pub mod purify;
pub mod transpile;

use std::future::Future;
use std::pin::Pin;

use pmcp::server::typed_tool::TypedToolWithOutput;
use pmcp::types::ToolAnnotations;
use pmcp::{Error, RequestHandlerExtra, ServerBuilder};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::Serialize;

/// The stack of the thread that runs one call. The parsers go one call deeper for each level of a
/// nested text, and a full stack would end the whole server. The system gives memory only to the
/// part that is used.
const STACK_BYTES: usize = 512 * 1024 * 1024;

/// The arguments of a tool, which all bring the text of one file.
pub trait Input: DeserializeOwned + JsonSchema + Send + Sync + 'static {
    /// The longest text that the tool takes, in bytes.
    const MAX_BYTES: usize = 1024 * 1024;

    /// The text of the file.
    fn text(&self) -> &str;
}

/// Why a tool could not do its work, in words for the caller.
pub type Refusal = String;

/// Every tool that `tools/list` shows. One that is not here cannot be called.
pub(crate) fn add_to(builder: ServerBuilder) -> ServerBuilder {
    let builder = add(builder, "lint", lint::DESCRIPTION, |input| {
        Ok(lint::lint(&input))
    });
    let builder = add(builder, "purify", purify::DESCRIPTION, |input| {
        purify::purify(&input)
    });
    let builder = add(builder, "transpile", transpile::DESCRIPTION, |input| {
        transpile::transpile(&input)
    });
    add(
        builder,
        "installer_check",
        installer::DESCRIPTION,
        |input| Ok(installer::check(&input)),
    )
}

type Answer<T> = Pin<Box<dyn Future<Output = pmcp::Result<T>> + Send>>;

fn add<I, O>(
    builder: ServerBuilder,
    name: &'static str,
    description: &str,
    work: fn(I) -> Result<O, Refusal>,
) -> ServerBuilder
where
    I: Input,
    O: Serialize + JsonSchema + Send + Sync + 'static,
{
    let handler = move |input: I, _: RequestHandlerExtra| -> Answer<O> {
        Box::pin(async move {
            answer(name, move || {
                check_length(input.text(), I::MAX_BYTES)?;
                work(input)
            })
            .await
        })
    };
    // None of them changes anything, and the same input gives the same answer.
    let annotations = ToolAnnotations::new()
        .with_read_only(true)
        .with_destructive(false)
        .with_idempotent(true)
        .with_open_world(false);
    let tool = TypedToolWithOutput::new(name, handler)
        .with_description(description)
        .with_annotations(annotations);
    builder.tool(name, tool)
}

fn check_length(text: &str, most: usize) -> Result<(), Refusal> {
    let length = text.len();
    if length > most {
        let problem = format!("the text has {length} bytes, and {most} is the most");
        return Err(problem);
    }
    Ok(())
}

/// Run `work` on a thread of its own. A panic of `work` ends this call only.
async fn answer<O: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> Result<O, Refusal> + Send + 'static,
) -> pmcp::Result<O> {
    let (done, result) = tokio::sync::oneshot::channel();
    // The receiver is gone if the client has cancelled the call.
    let run = move || drop(done.send(work()));
    std::thread::Builder::new()
        .name(name.to_string())
        .stack_size(STACK_BYTES)
        .spawn(run)?;
    match result.await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(refusal)) => Err(Error::tool_rejected(refusal, None)),
        Err(_) => {
            let message = format!("`{name}` failed on this input. This is a defect of bashrs");
            Err(Error::tool_rejected(message, None))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_1418_a_text_that_is_too_long_is_refused() {
        assert_eq!(check_length("four", 4), Ok(()));
        let refusal = check_length("fiver", 4).expect_err("too long");
        assert_eq!(refusal, "the text has 5 bytes, and 4 is the most");
    }

    #[tokio::test]
    async fn test_1418_a_refusal_and_a_panic_are_answers() {
        assert_eq!(answer("t", || Ok(1)).await.expect("an answer"), 1);
        let refused = answer::<()>("t", || Err("no".to_string())).await;
        assert!(matches!(refused, Err(Error::ToolRejected { message, .. }) if message == "no"));
        let failed = answer::<()>("t", || panic!("the panic of this test")).await;
        let expected = "`t` failed on this input. This is a defect of bashrs";
        assert!(matches!(failed, Err(Error::ToolRejected { message, .. }) if message == expected));
    }
}
