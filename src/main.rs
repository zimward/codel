use anyhow::Result as AnyhowResult;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionOptions, CompletionParams, CompletionResponse, CompletionTextEdit,
    DidChangeTextDocumentParams, DidOpenTextDocumentParams, HoverProviderCapability,
    InitializeParams, InitializeResult, InitializedParams, InsertTextMode, MessageType, Position,
    Range, ServerCapabilities, TextDocumentPositionParams, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextEdit, Url,
};
use tower_lsp::{Client, LanguageServer, LspService, Server};

use crate::completion::fim_prompt;

mod completion;

fn default_tokens() -> Vec<String> {
    vec![
        ".".to_string(),
        ":".to_string(),
        " ".to_string(),
        "=".to_string(),
        "(".to_string(),
        "\"".to_string(),
        "{".to_string(),
        "[".to_string(),
        ",".to_string(),
        "#".to_string(),
        "&".to_string(),
        ">".to_string(),
        "-".to_string(),
        "\n".to_string(),
    ]
}

// llama.cpp default
fn default_api() -> String {
    "http://localhost:8080".to_string()
}

// the LLM will use the kv cache quite a lot since
// most of the time we are just doing completions with simmilar prompts
// negating most of the processing time
const fn default_lines() -> usize {
    30
}

// for now we just do single line completions anyways
// so this is plenty
const fn default_max_tokens() -> u32 {
    30
}

fn qwen() -> String {
    "qwen2.5-3b".to_string()
}

#[derive(Deserialize, Debug)]
struct Config {
    #[serde(default = "default_tokens")]
    tokens: Vec<String>,
    #[serde(default = "default_api")]
    api: String,
    #[serde(default)]
    api_token: Option<String>,
    #[serde(default = "qwen")]
    model: String,
    #[serde(default = "default_lines")]
    max_lines_context: usize,
    #[serde(default = "default_max_tokens")]
    max_tokens: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            tokens: default_tokens(),
            api: default_api(),
            api_token: None,
            model: qwen(),
            max_lines_context: default_lines(),
            max_tokens: default_max_tokens(),
        }
    }
}

#[derive(Debug)]
struct Backend {
    client: Client,
    documents: Arc<RwLock<HashMap<Url, String>>>,
    config: Arc<RwLock<Config>>,
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        let options: Config =
            serde_json::from_value(params.initialization_options.unwrap_or_default())
                .unwrap_or_default();
        *self.config.write().await = options;
        let tokens = self.config.read().await.tokens.clone();
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(tokens),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        })
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri;
        let text = params.text_document.text;
        self.documents.write().await.insert(uri, text);
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let changes = params.content_changes;
        if let Some(change) = changes.first() {
            let text = change.text.clone();
            self.documents.write().await.insert(uri.clone(), text);
        }
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "server initialized!")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        const MAX_LEN: usize = 30;
        let text_document_position = &params.text_document_position;

        let content = params.context.as_ref().map_or_else(String::new, |ctx| {
            ctx.trigger_character.clone().unwrap_or_default()
        });

        let config = self.config.read().await;
        let (prefix, suffix) = extract_context_from_cache(
            self.documents.clone(),
            text_document_position,
            content.as_str(),
            config.max_lines_context,
        )
        .await;

        if prefix.is_empty() {
            return Ok(None);
        }
        let completion = fim_prompt(
            text_document_position.text_document.uri.as_str(),
            &prefix,
            &suffix,
            &config.api,
            config.api_token.as_deref(),
            &config.model,
            config.max_tokens,
        )
        .await
        .ok();
        drop(config);

        let Some(completion) = completion else {
            return Ok(None);
        };
        let index = completion.find('\n').unwrap_or(completion.len());
        let offset = usize::from(index != completion.len());

        // if the completion is just whitespace or is very short, if so return the next line too
        let index = if completion[..index].trim().is_empty() || index < 5 {
            //+1 to include the newline
            completion[completion.len().min(index + 1)..]
                .find('\n')
                .unwrap_or(completion.len())
        } else {
            index
        };

        let insert_text = completion[..(index + offset)].to_string();

        let label = if insert_text.len() < MAX_LEN {
            insert_text.clone()
        } else {
            insert_text[..MAX_LEN].to_string()
        };

        let mut item = {
            //if index is 0 the edit becomes a pure insert
            let index = check_end(&insert_text, &suffix);
            CompletionItem {
                label,
                detail: Some(insert_text.clone()),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                    new_text: insert_text,
                    range: Range {
                        start: Position {
                            line: text_document_position.position.line,
                            character: text_document_position.position.character,
                        },
                        end: Position {
                            #[allow(clippy::cast_possible_truncation)]
                            line: text_document_position.position.line,
                            character: text_document_position.position.character + index,
                        },
                    },
                })),
                insert_text_mode: Some(InsertTextMode::ADJUST_INDENTATION),
                preselect: Some(true),
                kind: Some(tower_lsp::lsp_types::CompletionItemKind::TEXT),
                ..Default::default()
            }
        };
        item.preselect = Some(true);
        Ok(Some(CompletionResponse::Array(vec![item])))
    }
}

//trivial implementation to see if the end of the line should be cleared or not
// later syntax aware post processing should be added
#[allow(clippy::cast_possible_truncation)]
fn check_end(completion: &str, suffix: &str) -> u32 {
    let index = suffix.find('\n').unwrap_or(suffix.len());
    if completion.ends_with(&suffix[..index]) {
        index as u32
    } else {
        0
    }
}

// this function extracts the prefix and suffix from the document based on the trigger character.
async fn extract_context_from_cache(
    documents: Arc<RwLock<HashMap<Url, String>>>,
    text_document_position: &TextDocumentPositionParams,
    trigger_char: &str,
    max_context_len: usize,
) -> (String, String) {
    let position = text_document_position.position;
    let line = position.line as usize;
    let column = position.character as usize;

    let uri = &text_document_position.text_document.uri;

    let line_content = {
        let docs = documents.read().await;
        docs.get(uri).cloned()
    };

    let content = line_content.unwrap_or_default();

    let lines: Vec<&str> = content.lines().collect();
    if let Some(line_text) = lines.get(line) {
        let prefix_end = column;
        let prefix_start = if trigger_char.is_empty() {
            0
        } else {
            column.saturating_sub(trigger_char.len())
        };

        if prefix_start < prefix_end && prefix_start < line_text.len() {
            let prefix_start = &line_text[..prefix_end.min(line_text.len())];
            let file_line_prefix =
                concat_lines(&lines[line.saturating_sub(max_context_len / 2)..line]);
            let prefix = file_line_prefix + prefix_start;

            let max_suff = if line >= max_context_len / 2 {
                max_context_len / 2
            } else {
                max_context_len - line
            };

            let suffix_start = &line_text[prefix_end..line_text.len()];
            let file_line_suffix =
                &concat_lines(&lines[lines.len().min(line + 1)..lines.len().min(line + max_suff)]);
            let suffix = suffix_start.to_string() + file_line_suffix;
            return (prefix, suffix);
        }
    }

    (String::new(), String::new())
}

//concatinates lines of the passed string array and adds a newline after each
fn concat_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    for line in lines {
        out += line;
        out += "\n";
    }
    out
}

#[tokio::main]
async fn main() -> AnyhowResult<()> {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let documents: Arc<RwLock<HashMap<Url, String>>> = Arc::new(RwLock::new(HashMap::new()));
    let config: Arc<RwLock<Config>> = Arc::new(RwLock::new(Config::default()));

    let (service, socket) = LspService::new(|client| Backend {
        client,
        documents: documents.clone(),
        config: config.clone(),
    });
    Server::new(stdin, stdout, socket).serve(service).await;

    Ok(())
}
