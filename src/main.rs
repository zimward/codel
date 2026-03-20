use anyhow::Result as AnyhowResult;
use clap::Parser;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionOptions, CompletionParams, CompletionResponse,
    DidChangeTextDocumentParams, DidOpenTextDocumentParams, HoverProviderCapability,
    InitializeParams, InitializeResult, InitializedParams, MessageType, ServerCapabilities,
    TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind, Url,
};
use tower_lsp::{Client, LanguageServer, LspService, Server};

use crate::completion::fim_prompt;

mod completion;

#[derive(Parser, Debug)]
struct Args {
    #[arg(short, long, value_delimiter = ',')]
    tokens: Vec<String>,
}

#[derive(Debug)]
struct Backend {
    client: Client,
    tokens: Vec<String>,
    documents: Arc<RwLock<HashMap<Url, String>>>,
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec![
                        // trigger on all chars that might show a completed token
                        ".".to_string(),
                        ":".to_string(),
                        " ".to_string(),
                        "=".to_string(),
                        "(".to_string(),
                        "\"".to_string(),
                        "{".to_string(),
                        "[".to_string(),
                        ",".to_string(),
                    ]),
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
        const MAX_LEN: usize = 15;
        let text_document_position = &params.text_document_position;

        let content = params.context.as_ref().map_or_else(String::new, |ctx| {
            ctx.trigger_character.clone().unwrap_or_default()
        });

        let (prefix, suffix) = extract_prefix_from_cache(
            self.documents.clone(),
            text_document_position,
            content.as_str(),
        )
        .await;

        if prefix.is_empty() {
            return Ok(None);
        }
        //generate completion
        let completion = fim_prompt(
            text_document_position.text_document.uri.as_str(),
            &prefix,
            &suffix,
            "http://localhost:8080",
            None,
            "qwen2.5-3b",
        )
        .await
        .ok();
        let Some(completion) = completion else {
            return Ok(None);
        };
        let index = completion.find('\n').unwrap_or(completion.len());
        eprintln!("completion: {}", &completion[..index]);
        let label = if completion.len() < MAX_LEN {
            completion.clone()
        } else {
            completion[..MAX_LEN].to_string()
        };
        let insert_text = Some(completion[..index].to_string());
        let mut item = CompletionItem {
            label,
            detail: insert_text.clone(),
            insert_text,
            preselect: Some(true),
            kind: Some(tower_lsp::lsp_types::CompletionItemKind::TEXT),
            ..Default::default()
        };
        item.preselect = Some(true);
        Ok(Some(CompletionResponse::Array(vec![item])))
    }
}

// this function extracts the prefix and suffix from the document based on the trigger character.
async fn extract_prefix_from_cache(
    documents: Arc<RwLock<HashMap<Url, String>>>,
    text_document_position: &TextDocumentPositionParams,
    trigger_char: &str,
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
            let file_line_prefix = concat_lines(&lines[line.saturating_sub(8)..line]);
            let prefix = file_line_prefix + prefix_start;

            let suffix_start = &line_text[prefix_end..line_text.len()];
            let file_line_suffix =
                &concat_lines(&lines[lines.len().min(line + 1)..lines.len().min(line + 9)]);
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
    let args = Args::parse();

    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let documents: Arc<RwLock<HashMap<Url, String>>> = Arc::new(RwLock::new(HashMap::new()));

    let (service, socket) = LspService::new(|client| Backend {
        client,
        tokens: args.tokens,
        documents: documents.clone(),
    });
    Server::new(stdin, stdout, socket).serve(service).await;

    Ok(())
}
