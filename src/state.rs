// shared server state. one mutex per concern, mirroring the single lock the
// python mock used. cloned into each request thread as an Arc.

use std::collections::{BTreeSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::behavior::{Behavior, DEFAULT_CHAT_TEMPLATE};
use crate::config::{normalize_model, Config};
use crate::llama::{push_embedding_specs, push_score_specs, EmbeddingSpec, ScoreSpec, POOLINGS};
use crate::responses::{push_specs, ResponseSpec};

pub type Shared = Arc<State>;

pub struct State {
    pub captures: Mutex<Vec<Value>>,
    pub responses: Mutex<VecDeque<ResponseSpec>>,
    // the fallback used when the queue is empty; None means the built-in stream.
    pub default_response: Mutex<Option<ResponseSpec>>,
    /// the scoring fallback when the queue is empty; None keeps "all the mass on
    /// the first label". needed because a client may score the SAME question more
    /// than once -- a ladder walk for a widened `n_probs` -- and a caller that
    /// wants every one of those reads answered the same way cannot say so with a
    /// queue of one.
    pub default_probs: Mutex<Option<ScoreSpec>>,
    pub behavior: Mutex<Behavior>,
    /// The queue behind llama.cpp's `/completion`: one scored distribution per
    /// request. SEPARATE from `responses` because a decision run issues many
    /// scoring calls for each generated turn, and one queue carrying both would
    /// make neither sequence readable.
    pub probs: Mutex<VecDeque<ScoreSpec>>,
    /// The queue behind llama.cpp's embedding routes: one hidden state per
    /// request, for a client that applies a decision head itself. a third queue
    /// for the reason `probs` is a second: these are a different kind of read.
    pub embeddings: Mutex<VecDeque<EmbeddingSpec>>,
    /// the embedding fallback when that queue is empty; None derives every
    /// position from its token id. a client verifies a head with several reads
    /// before it serves one, which a queue of one cannot answer.
    pub default_embedding: Mutex<Option<EmbeddingSpec>>,
    pub stalled_once: Mutex<bool>,
    /// every chat prompt seen, for what a prefix cache would make of the next (see cache.rs).
    pub prompts: Mutex<Vec<crate::cache::Prompt>>,
    pub models: Mutex<Vec<Value>>,
    /// Names enrolled through `POST /v1/voices`. THE REGISTRY REMEMBERS, because
    /// the one failure a re-run hits is that the name it picked last time is
    /// still taken -- a stateless registry answers 201 forever and hides it.
    /// Ordered so the listing is deterministic.
    pub voices: Mutex<BTreeSet<String>>,
    pub log_file: Mutex<Option<File>>,
    pub log_stdout: bool,
    /// Raw s16le pcm served by `/v1/audio/speech` when `--speech-file` was given; None keeps the
    /// built-in positional ramp. Read once at boot so a request costs no io.
    pub speech_pcm: Option<Vec<u8>>,
    /// `(lowercased match, pcm)` from `--speech-for`, in the order given. Also read at boot.
    pub speech_variants: Vec<(String, Vec<u8>)>,
}

/// The samples of a wav, or the bytes as-is when they are already raw pcm.
///
/// Only the minimum of RIFF is parsed: find `data`, take what follows. A fixture is produced by a
/// tts endpoint or espeak, both of which write canonical 16-bit mono, and guessing at anything
/// more elaborate would fail silently as noise rather than loudly as an error.
fn raw_pcm(bytes: Vec<u8>) -> Vec<u8> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" {
        return bytes;
    }
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
            as usize;
        if id == b"data" {
            let end = (at + 8 + len).min(bytes.len());
            return bytes[at + 8..end].to_vec();
        }
        at += 8 + len + (len & 1);
    }
    bytes
}

fn read_speech(p: &std::path::Path) -> Vec<u8> {
    let bytes =
        std::fs::read(p).unwrap_or_else(|e| panic!("read speech file {}: {e}", p.display()));
    raw_pcm(bytes)
}

impl State {
    pub fn from_config(c: &Config) -> State {
        let log_file = c.log_file.as_ref().map(|p| {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
                .unwrap_or_else(|e| panic!("open log file {}: {e}", p.display()))
        });
        State {
            captures: Mutex::new(Vec::new()),
            responses: Mutex::new(VecDeque::new()),
            probs: Mutex::new(VecDeque::new()),
            embeddings: Mutex::new(VecDeque::new()),
            default_embedding: Mutex::new(None),
            default_response: Mutex::new(c.default_response.as_ref().map(ResponseSpec::from_value)),
            default_probs: Mutex::new(c.default_probs.as_ref().map(|v| {
                ScoreSpec::from_value(v).unwrap_or_else(|e| panic!("--default-probs: {e}"))
            })),
            behavior: Mutex::new(c.behavior.clone()),
            stalled_once: Mutex::new(false),
            prompts: Mutex::new(Vec::new()),
            models: Mutex::new(c.models.clone()),
            voices: Mutex::new(BTreeSet::new()),
            log_file: Mutex::new(log_file),
            log_stdout: c.log_stdout,
            speech_pcm: c.speech_file.as_deref().map(read_speech),
            speech_variants: c
                .speech_for
                .iter()
                .map(|(m, p)| (m.clone(), read_speech(p)))
                .collect(),
        }
    }

    /// The pcm for one speech request: the first `--speech-for` fixture whose match appears in the
    /// text to be spoken, else `--speech-file`, else the built-in ramp (returned as None).
    pub fn speech_for(&self, input: &str) -> Option<&[u8]> {
        let input = input.to_lowercase();
        self.speech_variants
            .iter()
            .find(|(m, _)| input.contains(m.as_str()))
            .map(|(_, pcm)| pcm.as_slice())
            .or(self.speech_pcm.as_deref())
    }

    // the configured fallback, cloned for use without holding the lock; None
    // means the built-in stream.
    pub fn default_response(&self) -> Option<ResponseSpec> {
        self.default_response.lock().unwrap().clone()
    }

    pub fn default_response_value(&self) -> Value {
        json!({"default": self.default_response.lock().unwrap().as_ref().map(|s| s.to_value())})
    }

    pub fn set_default_response(&self, body: &Value) {
        *self.default_response.lock().unwrap() = Some(ResponseSpec::from_value(body));
    }

    pub fn clear_default_response(&self) {
        *self.default_response.lock().unwrap() = None;
    }

    pub fn reset(&self) {
        self.captures.lock().unwrap().clear();
        self.voices.lock().unwrap().clear();
        self.probs.lock().unwrap().clear();
        self.embeddings.lock().unwrap().clear();
        *self.stalled_once.lock().unwrap() = false;
        self.prompts.lock().unwrap().clear();
    }

    /// Enrol a voice, refusing a name already taken unless `force`. True when it
    /// was stored.
    pub fn enrol_voice(&self, name: &str, force: bool) -> bool {
        let mut voices = self.voices.lock().unwrap();
        if voices.contains(name) && !force {
            return false;
        }
        voices.insert(name.to_string());
        true
    }

    pub fn voice_names(&self) -> Vec<String> {
        self.voices.lock().unwrap().iter().cloned().collect()
    }

    pub fn captures_snapshot(&self) -> Vec<Value> {
        self.captures.lock().unwrap().clone()
    }

    pub fn capture_count(&self) -> usize {
        self.captures.lock().unwrap().len()
    }

    pub fn pending(&self) -> usize {
        self.responses.lock().unwrap().len()
    }

    pub fn responses_snapshot(&self) -> Vec<Value> {
        self.responses
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.to_value())
            .collect()
    }

    pub fn responses_append(&self, body: &Value) -> usize {
        let mut q = self.responses.lock().unwrap();
        push_specs(&mut q, body);
        q.len()
    }

    pub fn responses_replace(&self, body: &Value) -> usize {
        let mut q = self.responses.lock().unwrap();
        q.clear();
        push_specs(&mut q, body);
        q.len()
    }

    pub fn responses_clear(&self) {
        self.responses.lock().unwrap().clear();
    }

    pub fn default_probs(&self) -> Option<ScoreSpec> {
        self.default_probs.lock().unwrap().clone()
    }

    pub fn set_default_probs(&self, body: &Value) -> Result<(), String> {
        let spec = ScoreSpec::from_value(body)?;
        *self.default_probs.lock().unwrap() = Some(spec);
        Ok(())
    }

    pub fn clear_default_probs(&self) {
        *self.default_probs.lock().unwrap() = None;
    }

    pub fn probs_pop(&self) -> Option<ScoreSpec> {
        self.probs.lock().unwrap().pop_front()
    }

    pub fn probs_pending(&self) -> usize {
        self.probs.lock().unwrap().len()
    }

    pub fn default_probs_value(&self) -> Value {
        json!({"default": self.default_probs.lock().unwrap().as_ref().map(|s| s.to_value())})
    }

    pub fn probs_snapshot(&self) -> Vec<Value> {
        self.probs
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.to_value())
            .collect()
    }

    pub fn probs_append(&self, body: &Value) -> Result<usize, String> {
        let mut q = self.probs.lock().unwrap();
        push_score_specs(&mut q, body)
    }

    pub fn probs_replace(&self, body: &Value) -> Result<usize, String> {
        let mut q = self.probs.lock().unwrap();
        q.clear();
        push_score_specs(&mut q, body)
    }

    pub fn probs_clear(&self) {
        self.probs.lock().unwrap().clear();
    }

    pub fn embeddings_pop(&self) -> Option<EmbeddingSpec> {
        self.embeddings.lock().unwrap().pop_front()
    }

    pub fn embeddings_pending(&self) -> usize {
        self.embeddings.lock().unwrap().len()
    }

    pub fn embeddings_snapshot(&self) -> Vec<Value> {
        self.embeddings
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.to_value())
            .collect()
    }

    pub fn embeddings_append(&self, body: &Value) -> Result<usize, String> {
        push_embedding_specs(&mut self.embeddings.lock().unwrap(), body)
    }

    // parsed before the queue is emptied, so a refused replacement leaves the
    // queue it would have replaced.
    pub fn embeddings_replace(&self, body: &Value) -> Result<usize, String> {
        let mut fresh = VecDeque::new();
        let n = push_embedding_specs(&mut fresh, body)?;
        *self.embeddings.lock().unwrap() = fresh;
        Ok(n)
    }

    pub fn embeddings_clear(&self) {
        self.embeddings.lock().unwrap().clear();
    }

    pub fn default_embedding(&self) -> Option<EmbeddingSpec> {
        self.default_embedding.lock().unwrap().clone()
    }

    pub fn default_embedding_value(&self) -> Value {
        json!({"default": self.default_embedding.lock().unwrap().as_ref().map(|s| s.to_value())})
    }

    pub fn set_default_embedding(&self, body: &Value) -> Result<(), String> {
        *self.default_embedding.lock().unwrap() = Some(EmbeddingSpec::from_value(body)?);
        Ok(())
    }

    pub fn clear_default_embedding(&self) {
        *self.default_embedding.lock().unwrap() = None;
    }

    pub fn pooling(&self) -> Option<String> {
        self.behavior.lock().unwrap().pooling.clone()
    }

    pub fn behavior_value(&self) -> Value {
        let b = self.behavior.lock().unwrap();
        json!({
            "stall_first_with_tools": b.stall_first_with_tools,
            "stall_seconds": b.stall_seconds,
            "heartbeat_sentinel": b.heartbeat_sentinel,
            "consume_only_with_tools": b.consume_only_with_tools,
            "connect_delay_ms": b.connect_delay_ms,
            "validate_chat": b.validate_chat,
            "reject_silent_audio": b.reject_silent_audio,
            "require_voice_consent": b.require_voice_consent,
            "context_window": b.context_window,
            "chars_per_token": b.chars_per_token,
            "llamaswap": b.llamaswap,
            "llamacpp": b.llamacpp,
            "gemini": b.gemini,
            "chat_template": b.chat_template.clone().map(Value::from).unwrap_or(Value::Null),
            "pooling": b.pooling,
            "empty_transcript": b.empty_transcript,
            "speech_frame_delay_ms": b.speech_frame_delay_ms,
            "transcript": b.transcript,
        })
    }

    pub fn behavior_merge(&self, body: &Value) {
        let mut b = self.behavior.lock().unwrap();
        if let Some(v) = body.get("stall_first_with_tools").and_then(|x| x.as_bool()) {
            b.stall_first_with_tools = v;
        }
        if let Some(v) = body.get("stall_seconds").and_then(|x| x.as_u64()) {
            b.stall_seconds = v;
        }
        if let Some(v) = body.get("heartbeat_sentinel").and_then(|x| x.as_str()) {
            b.heartbeat_sentinel = v.to_string();
        }
        if let Some(v) = body
            .get("consume_only_with_tools")
            .and_then(|x| x.as_bool())
        {
            b.consume_only_with_tools = v;
        }
        if let Some(v) = body.get("connect_delay_ms").and_then(|x| x.as_u64()) {
            b.connect_delay_ms = v;
        }
        if let Some(v) = body.get("reject_silent_audio").and_then(|x| x.as_bool()) {
            b.reject_silent_audio = v;
        }
        if let Some(v) = body.get("require_voice_consent").and_then(|x| x.as_bool()) {
            b.require_voice_consent = v;
        }
        if let Some(v) = body.get("validate_chat").and_then(|x| x.as_bool()) {
            b.validate_chat = v;
        }
        // an explicit null clears the window (back to unbounded); a number sets it.
        if let Some(v) = body.get("context_window") {
            b.context_window = if v.is_null() { None } else { v.as_u64() };
        }
        if let Some(v) = body.get("chars_per_token").and_then(|x| x.as_u64()) {
            b.chars_per_token = v;
        }
        if let Some(v) = body.get("empty_transcript").and_then(|x| x.as_bool()) {
            b.empty_transcript = v;
        }
        if let Some(v) = body.get("llamaswap").and_then(|x| x.as_bool()) {
            b.llamaswap = v;
        }
        if let Some(v) = body.get("llamacpp").and_then(|x| x.as_bool()) {
            b.llamacpp = v;
        }
        if let Some(v) = body.get("gemini").and_then(|x| x.as_bool()) {
            b.gemini = v;
        }
        // an explicit null restores the built-in template; a string replaces it.
        if let Some(v) = body.get("chat_template") {
            b.chat_template = if v.is_null() {
                None
            } else {
                v.as_str().map(str::to_string)
            };
        }
        // an explicit null closes the embedding routes; a pooling this server
        // does not model is ignored rather than served as some other one.
        if let Some(v) = body.get("pooling") {
            match v.as_str() {
                Some(p) if POOLINGS.contains(&p) => b.pooling = Some(p.to_string()),
                None if v.is_null() => b.pooling = None,
                _ => {}
            }
        }
        if let Some(v) = body.get("speech_frame_delay_ms").and_then(|x| x.as_u64()) {
            b.speech_frame_delay_ms = v;
        }
        // an explicit null restores the built-in fixed transcript; a string sets it.
        if let Some(v) = body.get("transcript") {
            b.transcript = if v.is_null() {
                None
            } else {
                v.as_str().map(str::to_string)
            };
        }
    }

    pub fn llamaswap_enabled(&self) -> bool {
        self.behavior.lock().unwrap().llamaswap
    }

    pub fn gemini_enabled(&self) -> bool {
        self.behavior.lock().unwrap().gemini
    }

    pub fn llamacpp_enabled(&self) -> bool {
        self.behavior.lock().unwrap().llamacpp
    }

    pub fn chat_template(&self) -> String {
        self.behavior
            .lock()
            .unwrap()
            .chat_template
            .clone()
            .unwrap_or_else(|| DEFAULT_CHAT_TEMPLATE.to_string())
    }

    pub fn models_snapshot(&self) -> Vec<Value> {
        self.models.lock().unwrap().clone()
    }

    // accept ["a","b"], [{"id":"a", ...}], or {"models":[...]}; ignore anything
    // else. entries are normalized to full model objects so a caller can mirror
    // a real server's metadata verbatim.
    pub fn set_models(&self, body: &Value) {
        let list = match body {
            Value::Array(a) => a,
            _ => match body.get("models").and_then(|m| m.as_array()) {
                Some(a) => a,
                None => return,
            },
        };
        *self.models.lock().unwrap() = list.iter().filter_map(normalize_model).collect();
    }
}
