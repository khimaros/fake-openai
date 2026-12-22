// gemini's interactions api, served under --gemini: the one route its speech and its
// transcription both go through, which is not an openai shape at all.
//
// a request that asks for audio back (`response_format.type == "audio"`) is SPEECH and is
// answered with the same positional ramp /v1/audio/speech serves; any other is answered with
// text, the configured transcript, which is what a request carrying audio to be transcribed
// wants. the shapes are the ones in google's docs (ai.google.dev/gemini-api/docs/speech-generation
// and /audio), as read on 2026-10-12.

use serde_json::{json, Value};

use crate::handlers::audio::{PCM_FRAME, PCM_FRAME_LEN, STT_TRANSCRIPT};
use crate::handlers::{b64, Handler};
use crate::response::{HttpResponse, ParsedRequest};
use crate::state::Shared;

pub const INTERACTIONS_PATH: &str = "/v1beta/interactions";
// how a real request authenticates, and so what a client that forgot it is refused for.
const KEY_HEADER: &str = "x-goog-api-key";
// the rate the ramp is declared at when the request names none: gemini's own default.
const DEFAULT_SAMPLE_RATE: u32 = 24000;
// the speakers gemini's speech models have. a request naming another is refused.
#[rustfmt::skip]
const VOICES: [&str; 30] = [
    "Zephyr", "Puck", "Charon", "Kore", "Fenrir", "Leda", "Orus", "Aoede", "Callirrhoe",
    "Autonoe", "Enceladus", "Iapetus", "Umbriel", "Algieba", "Despina", "Erinome", "Algenib",
    "Rasalgethi", "Laomedeia", "Achernar", "Alnilam", "Schedar", "Gacrux", "Pulcherrima",
    "Achird", "Zubenelgenubi", "Vindemiatrix", "Sadachbia", "Sadaltager", "Sulafat",
];
const SAMPLE_BYTES: u16 = 2;
const CHANNELS: u16 = 1;
const PCM_FORMAT: u16 = 1;
const WAV_HEADER_LEN: u32 = 44;

pub struct Interactions;

impl Handler for Interactions {
    fn matches(&self, method: &str, path: &str) -> bool {
        method == "POST" && path == INTERACTIONS_PATH
    }

    fn routes(&self) -> &'static [&'static str] {
        &["POST /v1beta/interactions"]
    }

    fn enabled(&self, state: &Shared) -> bool {
        state.gemini_enabled()
    }

    fn handle(&self, state: &Shared, req: &ParsedRequest) -> HttpResponse {
        let keyed = req.headers.as_object().is_some_and(|headers| {
            headers
                .keys()
                .any(|name| name.eq_ignore_ascii_case(KEY_HEADER))
        });
        if !keyed {
            return refusal(
                401,
                "UNAUTHENTICATED",
                "API key not valid: no x-goog-api-key header",
            );
        }
        if req.body.get("model").and_then(Value::as_str).is_none() {
            return refusal(400, "INVALID_ARGUMENT", "model is required");
        }
        let wants_audio = req
            .body
            .pointer("/response_format/type")
            .and_then(Value::as_str)
            == Some("audio");
        match wants_audio {
            true => speech(state, &req.body),
            false => transcript(state),
        }
    }
}

// google's error envelope.
fn refusal(code: u16, status: &str, message: &str) -> HttpResponse {
    let body = json!({"error": {"code": code, "message": message, "status": status}});
    HttpResponse::json(code, &body)
}

// every text a request's input carries, in order: what a speech request says.
fn said(body: &Value) -> String {
    let mut texts = Vec::new();
    collect_text(body.get("input").unwrap_or(&Value::Null), &mut texts);
    texts.join(" ")
}

fn collect_text(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| collect_text(item, out)),
        Value::Object(map) => {
            if let Some(Value::String(text)) = map.get("text") {
                out.push(text.clone());
            }
            if let Some(content) = map.get("content") {
                collect_text(content, out);
            }
        }
        _ => {}
    }
}

// streamed, headerless pcm in `step.delta` events; unary, one wav in the last step.
fn speech(state: &Shared, body: &Value) -> HttpResponse {
    // a speaker is one of google's own and is named exactly: anything else is refused before
    // any audio, which is how a client that made a name up finds out.
    let voice = body
        .pointer("/generation_config/speech_config/0/voice")
        .and_then(Value::as_str);
    if let Some(voice) = voice.filter(|v| !VOICES.contains(v)) {
        let why = format!("voice {voice} is not supported");
        return refusal(400, "INVALID_ARGUMENT", &why);
    }
    let input = said(body);
    let pcm: &[u8] = state.speech_for(&input).unwrap_or(&PCM_FRAME);
    if body.get("stream").and_then(Value::as_bool) != Some(true) {
        let rate = body
            .pointer("/response_format/sample_rate")
            .and_then(Value::as_u64)
            .map_or(DEFAULT_SAMPLE_RATE, |r| r as u32);
        let content =
            json!({"type": "audio", "data": b64(&wav(rate, pcm)), "mime_type": "audio/wav"});
        return HttpResponse::json(200, &answered(content));
    }
    let mut out = String::from("data: {\"event_type\":\"interaction.start\"}\n\n");
    for frame in pcm.chunks(PCM_FRAME_LEN) {
        let delta = json!({"event_type": "step.delta",
                           "delta": {"type": "audio", "data": b64(frame)}});
        out.push_str(&format!("data: {delta}\n\n"));
    }
    out.push_str("data: {\"event_type\":\"interaction.complete\"}\n\n");
    HttpResponse::sse(200, out.into_bytes())
}

fn transcript(state: &Shared) -> HttpResponse {
    let b = state.behavior.lock().unwrap();
    let text = match b.empty_transcript {
        true => "",
        false => b.transcript.as_deref().unwrap_or(STT_TRANSCRIPT),
    };
    HttpResponse::json(200, &answered(json!({"type": "text", "text": text})))
}

// an interaction that ended with one piece of model output.
fn answered(content: Value) -> Value {
    json!({
        "id": "fake-interaction",
        "status": "completed",
        "steps": [{"type": "model_output", "content": [content]}],
    })
}

fn wav(rate: u32, pcm: &[u8]) -> Vec<u8> {
    let align = SAMPLE_BYTES * CHANNELS;
    let mut out = Vec::with_capacity(WAV_HEADER_LEN as usize + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(WAV_HEADER_LEN - 8 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&PCM_FORMAT.to_le_bytes());
    out.extend_from_slice(&CHANNELS.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * align as u32).to_le_bytes());
    out.extend_from_slice(&align.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_BYTES * 8).to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(pcm);
    out
}
