//! A grammar sampler that is told a token its grammar can't take throws a C++ exception
//! (`Unexpected empty grammar stack after accepting piece`). Crossing into Rust that aborts the
//! whole process ("Rust cannot catch foreign exceptions"), which happened in a Glimmer eval
//! after 15 of 30 cases. The worker takes tokens through `try_accept`, which catches it; this
//! checks, on a real tokenizer, that the exception comes back as an error.
//!
//! Needs a GGUF (only its vocabulary is read):
//!   DN_TEST_GGUF=/path/to/any.gguf cargo test -p dn-inference --features llamacpp \
//!     --test sampler_exception -- --ignored
#![cfg(feature = "llamacpp")]

use dn_core::chat::ToolSpec;
use dn_inference::prompt::{tool_call_schema, wrap_tool_grammar};
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::sampling::LlamaSampler;
use serde_json::json;

#[test]
#[ignore = "needs DN_TEST_GGUF"]
fn a_token_the_tool_grammar_rejects_is_an_error_not_an_abort() {
    let path = std::env::var("DN_TEST_GGUF").expect("set DN_TEST_GGUF to a GGUF");
    let backend = LlamaBackend::init().expect("backend");
    let model = LlamaModel::load_from_file(
        &backend,
        path,
        &LlamaModelParams::default().with_vocab_only(true),
    )
    .expect("model");
    let specs = vec![ToolSpec {
        name: "guide".into(),
        description: String::new(),
        input_schema: json!({"type":"object","properties":{"name":{"type":"string"}},
            "required":["name"],"additionalProperties":false}),
    }];
    let raw =
        llama_cpp_2::json_schema_to_grammar(&tool_call_schema(&specs).to_string()).expect("g");
    let g = wrap_tool_grammar(&raw);
    let mut s =
        LlamaSampler::grammar_lazy(&model, &g, "root", ["<tool_call>"], &[]).expect("sampler");
    // Prose before the trigger is not held to the grammar.
    let vocab = model.vocab();
    for t in vocab.tokenize(b"Sure, here it is: ", false, false) {
        s.try_accept(t).expect("prose is free");
    }
    // The trigger, then text the grammar can't start with.
    let mut failed = None;
    for t in vocab.tokenize(b"<tool_call>zzz not json", false, false) {
        if let Err(e) = s.try_accept(t) {
            failed = Some(e.to_string());
            break;
        }
    }
    assert!(failed.is_some(), "the grammar took text it should reject");
}
