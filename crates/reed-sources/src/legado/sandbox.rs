//! Only a pure expression and one optional literal GET. No module loader,
// WebView, timers, filesystem or IPC. A fresh runtime is discarded after use.
use crate::{parse, CancellationToken, Result, SourceError, SourceSession, MAX_PAGE_BYTES};
use rquickjs::{context::intrinsic, function::Constructor, Context, Function, Object, Runtime};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

const BAD: SourceError = SourceError::Rule;
const LIMIT: Duration = Duration::from_millis(500);
static SCRIPTS: Semaphore = Semaphore::const_new(2);

pub(super) fn compile(expr: &str) -> Result<()> {
    execute(expr, None, None, &CancellationToken::new()).map(|_| ())
}

fn evaluate(
    expr: &str,
    input: &str,
    session: Option<SourceSession>,
    cancel: &CancellationToken,
) -> Result<String> {
    execute(expr, Some(input), session, cancel)
}

fn execute(
    expr: &str,
    input: Option<&str>,
    session: Option<SourceSession>,
    cancel: &CancellationToken,
) -> Result<String> {
    parse::check(cancel)?;
    if input.is_some_and(|s| s.len() > MAX_PAGE_BYTES) {
        return Err(SourceError::TooLarge);
    }
    super::validate_transform(expr)?;
    let request = super::script::literal(expr)?.map(str::to_owned);
    let start = Instant::now();
    let waiting = Rc::new(Cell::new(Duration::ZERO));
    let rt = Runtime::new().map_err(|_| BAD)?;
    rt.set_memory_limit(16 * 1024 * 1024);
    rt.set_max_stack_size(256 * 1024);
    let stop = cancel.clone();
    let network_time = waiting.clone();
    rt.set_interrupt_handler(Some(Box::new(move || {
        start.elapsed().saturating_sub(network_time.get()) >= LIMIT || stop.is_cancelled()
    })));
    // QuickJS needs the async function prototypes while parsing JS syntax,
    // even though no job queue is executed and Promise is hidden below.
    let ctx = Context::custom::<(
        intrinsic::Eval,
        intrinsic::RegExpCompiler,
        intrinsic::RegExp,
        intrinsic::Json,
        intrinsic::MapSet,
        intrinsic::Promise,
    )>(&rt)
    .map_err(|_| BAD)?;
    let failure = Rc::new(RefCell::new(None));
    let result = ctx.with(|ctx| -> rquickjs::Result<String> {
        let globals = ctx.globals();
        // Compile as a function body before installing the network bridge.
        // Keep the closing delimiter off a trailing // comment.
        let constructor: Constructor = globals.get("Function")?;
        let body = format!("'use strict'; return String((\n{expr}\n));");
        let run: Function = constructor.construct(("result",body))?;
        let Some(input) = input else { return Ok(String::new()); };
        ctx.eval::<(),_>(r#"
            for (const fn of [function(){},function*(){},async function(){},async function*(){}]) {
                Object.defineProperty(Object.getPrototypeOf(fn), 'constructor',
                    {value:undefined, writable:false, configurable:false});
            }
            for (const k of ['Function','eval','BigInt','Promise','Atomics','SharedArrayBuffer','WebAssembly']) {
                delete globalThis[k];
            }
        "#)?;
        if let Some(allowed) = request {
            let attempted = Cell::new(false);
            let errors = failure.clone();
            let token = cancel.clone();
            let elapsed = waiting.clone();
            let get = Function::new(ctx.clone(), move |url: String| -> rquickjs::Result<String> {
                let fetch = || -> Result<String> {
                    if attempted.replace(true) || allowed != url { return Err(BAD); }
                    parse::check(&token)?;
                    let session = session.as_ref().ok_or(BAD)?;
                    let now = Instant::now();
                    let response = tokio::runtime::Handle::current().block_on(session.page(&allowed, &token));
                    elapsed.set(now.elapsed());
                    Ok(response?.1.text()?.into_owned())
                };
                fetch().map_err(|e| {
                    *errors.borrow_mut() = Some(e);
                    rquickjs::Error::new_from_js_message("url","response","Request unavailable")
                })
            })?;
            let java = Object::new(ctx.clone())?;
            java.set("ajax",get)?;
            globals.set("java", java)?;
            ctx.eval::<(),_>("Object.freeze(java);void 0;")?;
        }
        run.call((input,))
    });
    parse::check(cancel)?;
    if let Some(error) = failure.borrow_mut().take() {
        return Err(error);
    }
    if start.elapsed().saturating_sub(waiting.get()) >= LIMIT {
        return Err(SourceError::Timeout);
    }
    let result = result.map_err(|_| BAD)?;
    if result.len() > MAX_PAGE_BYTES {
        return Err(SourceError::TooLarge);
    }
    Ok(result)
}

pub(crate) async fn transform(
    session: &SourceSession,
    input: String,
    expr: &str,
    cancel: &CancellationToken,
) -> Result<String> {
    let expr = expr.to_owned();
    let session = session.public_script_session()?;
    parse::with_slots(&SCRIPTS, cancel, move |token| {
        evaluate(&expr, &input, Some(session), token)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_transforms_and_deadline() {
        let token = CancellationToken::new();
        for code in [
            "result.trim()",
            "result.trim() // comment",
            "result.replace(/ /g,'')",
            "JSON.parse(JSON.stringify(result)).trim()",
        ] {
            assert_eq!(
                evaluate(code, " test ", None, &token).unwrap(),
                "test",
                "{code}"
            );
        }
        assert_eq!(
            evaluate(
                "[typeof require,typeof process,typeof fetch,typeof window,typeof java,typeof eval,typeof Function,typeof Date,typeof Proxy,typeof Uint8Array,typeof Atomics,typeof (function(){}).constructor].join(',')",
                "",None,&token
            ).unwrap(), ["undefined";12].join(",")
        );
        assert_eq!(
            evaluate("(()=>{while(true){} })()", "", None, &token),
            Err(SourceError::Timeout)
        );
        assert!(evaluate("'x'.repeat(32000000)", "", None, &token).is_err());
        assert!(evaluate("'x'.repeat(2100000)", "", None, &token).is_err());
        token.cancel();
        assert_eq!(
            evaluate("result", "", None, &token),
            Err(SourceError::Cancelled)
        );
    }

    #[test]
    fn cancellation_interrupts_running_code() {
        let token = CancellationToken::new();
        let stop = token.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            stop.cancel();
        });
        assert_eq!(
            evaluate("(()=>{for(;;){}})()", "", None, &token),
            Err(SourceError::Cancelled)
        );
        t.join().unwrap();
    }
}
