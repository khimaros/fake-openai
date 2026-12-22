// dispatch a parsed request: admin first (never captured), then capture every
// other request and route it to the first matching handler.

use std::thread;
use std::time::Duration;

use serde_json::json;

use crate::admin::{self, ADMIN_PREFIX};
use crate::capture;
use crate::handlers::{
    audio::{AudioSpeech, AudioTranscriptions, AudioVoices, VoiceRegistry},
    chat::ChatCompletions,
    gemini::Interactions,
    images::ImagesGenerations,
    llama::{Completion, Embedding, Props, Tokenize},
    models::Models,
    Handler,
};
use crate::response::{HttpResponse, ParsedRequest};
use crate::state::Shared;

const UPSTREAM_PREFIX: &str = "/upstream/";

pub struct Router {
    handlers: Vec<Box<dyn Handler + Send + Sync>>,
}

// "/upstream/<model>/v1/chat/completions" -> "/v1/chat/completions". None when
// the path is not an upstream route.
fn strip_upstream_prefix(path: &str) -> Option<String> {
    let rest = path.strip_prefix(UPSTREAM_PREFIX)?;
    let (_model, tail) = rest.split_once("/v1/")?;
    Some(format!("/v1/{tail}"))
}

// "/upstream/<model>/completion" -> "/completion". llama.cpp's native endpoints
// sit BELOW the openai ones on the real server, with no /v1 in front of them, so
// they need a second rewrite rather than a looser first one.
fn strip_native_prefix(path: &str) -> Option<String> {
    let rest = path.strip_prefix(UPSTREAM_PREFIX)?;
    let (_model, tail) = rest.split_once('/')?;
    if tail.starts_with("v1/") {
        return None;
    }
    Some(format!("/{tail}"))
}

impl Router {
    pub fn new() -> Router {
        // order matters: specific paths before the /v1/models matcher.
        Router {
            handlers: vec![
                Box::new(ChatCompletions),
                Box::new(AudioSpeech),
                Box::new(AudioTranscriptions),
                Box::new(AudioVoices),
                Box::new(VoiceRegistry),
                Box::new(Interactions),
                Box::new(ImagesGenerations),
                Box::new(Models),
                Box::new(Props),
                Box::new(Tokenize),
                Box::new(Completion),
                Box::new(Embedding),
            ],
        }
    }

    pub fn route(&self, state: &Shared, req: &ParsedRequest) -> HttpResponse {
        let path = req.path.split('?').next().unwrap_or(&req.path).to_string();
        if path.starts_with(ADMIN_PREFIX) {
            return admin::handle(state, req, &path);
        }
        // RECORDED WHEN IT ARRIVES, NOT WHEN IT IS ANSWERED. the capture is a record of what the
        // client ASKED, and the request did arrive now -- `connect_delay_ms` models how slowly this
        // server answers, which is a fact about the response and has no business backdating the
        // question.
        //
        // IT ALSO STOPPED THE LEDGER BEING A RACE. recording after the sleep made every request
        // invisible to /__admin/captures for the whole delay, so a harness that acts and then counts
        // captures was racing an artificial timer. measured in hmux's audio bench at a 5000ms delay:
        // it read `0 of 6` blocks synthesized for a turn this server had already been asked to
        // synthesize four times, and the same check passed or failed run to run on identical client
        // code depending on how long the scenario happened to wait afterwards.
        capture::record(state, req);
        // connection-level latency: pay it before any response bytes, so a client
        // sees a slow first byte. admin (above) is exempt.
        let connect_delay = state.behavior.lock().unwrap().connect_delay_ms;
        if connect_delay > 0 {
            thread::sleep(Duration::from_millis(connect_delay));
        }
        // llama-swap fronts each model at /upstream/<model>/v1/..., which clients
        // fall back to when the plain path fails. strip the prefix and serve it
        // with the same handlers, so both routes reach one implementation. with
        // the extension off the whole namespace 404s, so a caller can prove its
        // client works against a plain openai server.
        let path = if path.starts_with(UPSTREAM_PREFIX) {
            match state.llamaswap_enabled() {
                true => strip_upstream_prefix(&path)
                    .or_else(|| strip_native_prefix(&path))
                    .unwrap_or(path),
                false => return self.not_found(state, &req.method, &path),
            }
        } else {
            path
        };
        for handler in &self.handlers {
            if handler.enabled(state) && handler.matches(&req.method, &path) {
                return handler.handle(state, req);
            }
        }
        self.not_found(state, &req.method, &path)
    }

    // a 404 that advertises the served endpoints, so an unknown path is a
    // discovery aid rather than a dead end. a family gated off is not listed:
    // advertising /props while --llamacpp is off would advertise a lie.
    fn not_found(&self, state: &Shared, method: &str, path: &str) -> HttpResponse {
        let mut endpoints: Vec<&str> = self
            .handlers
            .iter()
            .filter(|h| h.enabled(state))
            .flat_map(|h| h.routes())
            .copied()
            .collect();
        endpoints.extend_from_slice(admin::ROUTES);
        HttpResponse::json(
            404,
            &json!({"error": format!("not found: {method} {path}"), "endpoints": endpoints}),
        )
    }
}
